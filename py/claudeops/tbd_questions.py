"""Projenin kendi TOBEDECIDED.md'sinde bekleyen sahip sorularını değnekçi soru listesine taşır (5 Ara 2026, "kaybolan sorular").

Yalnız üç açık kalıp tanınır; kapalı ya da belirsiz görünen madde ALINMAZ:
  `- Q37. ...`            (kultur)
  `22. **...**`           (buweb)
  `## #46 ...` bölümü     (faizppr)
Soru `source="tbd-file:<ref>"` ile proje+madde başına BİR KEZ açılır; bildirimsizdir, açık soru sınırı ve benzerlik birleştirmesi
dışındadır, motor onu "bekleyen soru" saymaz (`engine_view`). Cevap mevcut yoldan projeye yazılır/iletilir.
"""
from __future__ import annotations

import re
from typing import Any, Callable, Iterable, List, NamedTuple

from . import steward as sw

SOURCE_PREFIX = sw.TBD_FILE_SOURCE
PER_PROJECT_OPEN = 5        # proje başına aynı anda en çok bu kadar dosya sorusu (en yeni maddeler); kalanı cevaplandıkça gelir
CLOSED_ANSWER = "(TOBEDECIDED.md'de kapandı)"

_STARTS = (
    (re.compile(r"^- (Q\d+)[.)] "), "{}"),
    (re.compile(r"^(\d+)\. (?=.*\*\*)"), "madde {}"),
    (re.compile(r"^## #(\d+) "), "TBD#{}"),
)
_CLOSED_RE = re.compile(r"~~|✅|[Ss]oru yok|SORU YOK|CEVAPLAN|[Cc]evaplandı|\bCevap(?: \(|:)|KAPANDI|Kapandı|\bKARAR\b(?!\s+(?:BEKL|GEREK(?!Ç)))|DECIDED|\b[Aa]nswered\b|ANSWERED|CLOSED|"
                        r"Sahip cevabı|ONAYLI|[Oo]naylı|ONAYLANDI|[Oo]naylandı|YAZIM BEKL|[Aa]pproved")
_ASKS_RE = re.compile(r"Öneri|Recommend")         # öneri yazılmamış madde belirsiz sayılır; sahip onayı işaretli madde (ÖNERİ ONAYLI, YAZIM BEKLİYOR) cevaplanmıştır


class Item(NamedTuple):
    ref: str
    text: str
    detail: str
    number: int


def _blocks(lines: List[str]):
    """(ref, ilk satır, son satır+1) üçlüleri. Liste maddesi girintili devam satırlarını, `##` bölümü sonraki `##`'ye kadarını kapsar."""
    for i, line in enumerate(lines):
        for rx, fmt in _STARTS:
            m = rx.match(line)
            if not m:
                continue
            j = i + 1
            if line.startswith("## "):
                while j < len(lines) and not lines[j].startswith("## "):
                    j += 1
            else:
                while j < len(lines) and lines[j].startswith((" ", "\t")):
                    j += 1
            yield fmt.format(m.group(1)), i, j
            break


def _mentions(ref: str) -> "re.Pattern[str]":
    num = re.sub(r"\D", "", ref)
    if ref.startswith("Q"):
        return re.compile(rf"\bQ{num}\b")
    if ref.startswith("TBD#"):
        return re.compile(rf"(?:TBD ?)?#{num}\b")
    return re.compile(rf"\b(?:madde|item) {num}\b", re.I)


def open_items(text: str) -> List[Item]:
    """Dosyadaki açık sahip soruları, dosya sırasıyla. Aynı ref iki kez geçiyorsa belirsiz sayılır ve alınmaz. SAF."""
    lines = (text or "").split("\n")
    blocks = list(_blocks(lines))
    refs = [b[0] for b in blocks]
    out = []
    for ref, i, j in blocks:
        body = "\n".join(lines[i:j]).strip()
        if refs.count(ref) > 1 or _CLOSED_RE.search(body) or not _ASKS_RE.search(body):
            continue
        rx = _mentions(ref)
        if any(rx.search(ln) and _CLOSED_RE.search(ln) for k, ln in enumerate(lines) if not i <= k < j):
            continue
        flat = " ".join(body.lstrip("#- ").split())
        out.append(Item(ref, f"[TOBEDECIDED {ref}] {flat}", body, int(re.sub(r"\D", "", ref))))
    return out


def is_tbd_file(q: Any) -> bool:
    return str(getattr(q, "source", "") or "").startswith(SOURCE_PREFIX)


def engine_view(questions: Iterable[Any]) -> list:
    """Motorun gördüğü liste: AÇIK dosya soruları çıkarılır (projeyi bekletmez, birleşmez, bildirilmez); cevaplananlar kalır (iletim)."""
    return [q for q in questions if not (q.status == "open" and is_tbd_file(q))]


def sync(projects: Iterable[str], read: Callable[[str], str], paths: Any = None) -> int:
    """Her projenin dosyasını oku: yeni açık maddeler için soru aç, dosyada kapanan maddenin açık sorusunu kapat. Okunamayan
    (boş metin) projeye dokunulmaz. Dönen: açılan soru sayısı."""
    docs, seen, shared = {}, set(), set()
    mine_first = {q.project for q in sw.load_questions(paths) if is_tbd_file(q)}
    for name in sorted(projects, key=lambda n: (n not in mine_first, n)):
        text = read(name)
        if not text:
            continue
        if text in seen and name not in docs:      # aynı dosyayı paylaşan iki proje (worktree): yeni soru bir kez; önceden açılmış sorusu yine kapanabilir
            shared.add(name)
        seen.add(text)
        docs[name] = text
    if not docs:
        return 0
    added = 0
    with sw.steward_lock(paths):
        questions = sw.load_questions(paths)
        changed = False
        now = sw._now()
        for name, text in sorted(docs.items()):
            items = {it.ref: it for it in open_items(text)}
            mine = [q for q in questions if q.project == name and is_tbd_file(q)]
            known = {q.source[len(SOURCE_PREFIX):] for q in mine}
            n_open = 0
            for q in mine:
                if q.status != "open":
                    continue
                if q.source[len(SOURCE_PREFIX):] in items:
                    n_open += 1
                    continue
                q.status, q.answer, q.answered_by = "answered", CLOSED_ANSWER, "motor"
                q.answered_at = q.delivered_at = now      # iletilecek bir şey yok
                changed = True
            fresh = [] if name in shared else sorted((it for ref, it in items.items() if ref not in known), key=lambda it: -it.number)
            for it in fresh[:max(0, PER_PROJECT_OPEN - n_open)]:
                questions.append(sw.Question(
                    id=sw._new_id("q"), project=name, source=SOURCE_PREFIX + it.ref, created_at=now, notified_at=now,
                    text=sw._mask_credentials(it.text)[:sw._MAX_QUESTION_CHARS],
                    detail=sw._mask_credentials(it.detail)[:sw._MAX_DETAIL_CHARS], key=sw._unique_question_key(sw._pp(paths).sid)))
                added += 1
                changed = True
        if changed:
            sw.save_questions(questions, paths)
    return added
