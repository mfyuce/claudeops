#!/usr/bin/env python3
"""C8a dilimi `tbd`: `py/claudeops/tbd_questions.py`nin beklenen çıktıları GERÇEK Python'dan.

Girdiler burada yazılır: elle kenar durumları (boş/None metin; üç kalıbın sınırları: ayırıcı `.`/`)`, ardından boşluk,
`**` ön koşulu, `## #N ` boşluğu; girintili devam satırı, `##` bölüm sonu, CRLF; Unicode rakamlar ve baştaki sıfırlar;
tam sayı basamak sınırı 4300/4301; her kapanış sözcüğü ve `\\b` sınırları; başka satırda anılış: `Q`/`TBD #`/`#N`,
`madde`/`item` büyük-küçük harf ve `İ`/`ı`; `PER_PROJECT_OPEN` sınırı 4/5/6, en büyük numara önce ve eşit numarada dosya
sırası, parola maskeleme ve 2000/6000 kırpmaları), `test_steward_tbd_file_questions` sahneleri, tohumlu rastgele
belgeler ve GERÇEK soru deposuyla (`save_questions`/`load_questions`, yalıtılmış durum dizini) turdan tura taşınan
`sync` zincirleri. `sync`te `_now`, `_new_id` (`<önek>_<n>`) ve `_unique_question_key` (`key_<sid>_<n>`) sayaçla
değiştirilir, `save_questions`a verilen liste kaydedilir; iki okuma arasında depoya yazılmaz.

Çıktı `fixtures/c8a/tbd_questions.<işlev>.jsonl.gz` (satır biçimi `harness::Case`; Python istisnası `{"__error__": sınıf,
"msg": ileti}`); `Item.number` `str()` ile yazılır (i64 dışı olabilir). Taşınmayan (üretici kullanmaz): Unicode 13
sonrasında eklenen rakam/harfler (Rust tabloları daha yeni). Ağ ve `~/.claude` yok (`env.isolate`).
Kullanım: `python3 -I parity/c8a_tbd.py`.
"""
import collections, dataclasses, gzip, json, os, random, re, sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
from claudeops import steward as sw, tbd_questions as tq  # noqa: E402

PREFIX = "tbd_questions."
NOW = 1_800_000_000.0
OWN = ["consts", "_blocks", "_mentions", "open_items", "is_tbd_file", "engine_view", "sync"]
LIMIT = {"_blocks": 3000, "_mentions": 800, "open_items": 5000, "is_tbd_file": 600, "engine_view": 1500, "sync": 3000}
OUT, SEEN, STATS = {}, set(), collections.Counter()


def enc(v):
    if dataclasses.is_dataclass(v):
        return {k: enc(x) for k, x in dataclasses.asdict(v).items()}
    if isinstance(v, dict):
        return {k: enc(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [enc(x) for x in v]
    return v


def add(name, args, fn, now=NOW):
    """`args`: Python parametre adlarıyla kayıt; `fn()` gerçek çağrı. Python istisnası da vektördür (Rust `Err`)."""
    assert name in OWN, name
    before = json.loads(json.dumps(enc(args), allow_nan=False))
    try:
        ret = fn()
    except Exception as e:  # noqa: BLE001
        ret = {"__error__": type(e).__name__, "msg": str(e)[:300]}
    line = json.dumps({"args": before, "ret": enc(ret), "now": now}, ensure_ascii=False, separators=(",", ":"),
                      allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)
    return ret


def err(r):
    return isinstance(r, dict) and "__error__" in r


# ── sabitler ──
pats = [rx for rx, _ in tq._STARTS] + [tq._CLOSED_RE, tq._ASKS_RE]
add("consts", {}, lambda: {
    "SOURCE_PREFIX": tq.SOURCE_PREFIX, "PER_PROJECT_OPEN": tq.PER_PROJECT_OPEN, "CLOSED_ANSWER": tq.CLOSED_ANSWER,
    "STARTS": [[rx.pattern, fmt] for rx, fmt in tq._STARTS], "CLOSED_RE": tq._CLOSED_RE.pattern,
    "ASKS_RE": tq._ASKS_RE.pattern, "flags": sorted({rx.flags for rx in pats})})


# ── sarmalar: çağrı + vektör + dal sayımı ──
def blk(lines):
    r = add("_blocks", {"lines": lines}, lambda: list(tq._blocks(lines)))
    for ref, i, j in r:
        STATS["blk:" + ("tbd" if ref.startswith("TBD#") else "madde" if ref.startswith("madde") else "q")] += 1
        STATS["blk:long"] += j > i + 1
    STATS["blk:none"] += not r


def men(ref):
    def f():
        rx = tq._mentions(ref)
        return [rx.pattern, bool(rx.flags & re.I)]
    add("_mentions", {"ref": ref}, f)


def classify(text):
    """Dal sayımı için `open_items`in eleme nedenleri (Python'un kendi desenleriyle; vektör değil)."""
    lines = (text or "").split("\n")
    bl = list(tq._blocks(lines))
    refs = [b[0] for b in bl]
    for ref, i, j in bl:
        men(ref)
        body = "\n".join(lines[i:j]).strip()
        if refs.count(ref) > 1:
            STATS["why:dup"] += 1
            continue
        if tq._CLOSED_RE.search(body):
            STATS["why:closed"] += 1
            continue
        if not tq._ASKS_RE.search(body):
            STATS["why:no_ask"] += 1
            continue
        rx = tq._mentions(ref)
        hits = [ln for k, ln in enumerate(lines) if not i <= k < j and rx.search(ln) and tq._CLOSED_RE.search(ln)]
        if hits:
            kind = "tbd" if ref.startswith("TBD#") else "madde" if ref.startswith("madde") else "q"
            STATS["why:elsewhere:" + kind] += 1
            if kind == "madde" and not any(re.search(r"\b(?:madde|item) ", ln) for ln in hits):
                STATS["why:elsewhere_case"] += 1
            continue
        STATS["why:open"] += 1


def items(text):
    r = add("open_items", {"text": text},
            lambda: [[it.ref, it.text, it.detail, str(it.number)] for it in tq.open_items(text)])
    STATS["items:" + ("error" if err(r) else "some" if r else "none")] += 1
    blk((text or "").split("\n"))
    classify(text)
    return r


def Q(qid, project, text="t", status="open", source="s", created_at=NOW - 100.0, **kw):
    return sw.Question(id=qid, project=project, text=text, created_at=created_at, status=status, source=source, **kw)


def is_tbd(q):
    r = add("is_tbd_file", {"q": q}, lambda: tq.is_tbd_file(q))
    STATS["tbd:" + str(r)] += 1


def view(qs):
    r = add("engine_view", {"questions": qs}, lambda: tq.engine_view(qs))
    STATS["ev:drop"] += len(r) < len(qs)
    STATS["ev:keep"] += bool(r)


MINT = [0]
ORIG_SAVE = sw.save_questions


def put(qs, sid="default"):
    ORIG_SAVE(list(qs), sw.paths_for(sid))


def run_sync(projects, docs, sid="default", now=NOW):
    """GERÇEK `tq.sync` (yalıtılmış depo). Vektör: `questions` = sync'in gördüğü liste (iki okuma da aynı)."""
    paths = sw.paths_for(sid)
    loaded = sw.load_questions(paths)
    k0, saved = MINT[0], []

    def new_id(prefix):
        return f"{prefix}_{MINT[0]}"

    def ukey(s):
        k = MINT[0]
        MINT[0] += 1
        return f"key_{s}_{k}"

    def save(qs, p=None):
        saved.append(enc(list(qs)))
        return ORIG_SAVE(qs, p)

    orig = (sw._now, sw._new_id, sw._unique_question_key, sw.save_questions)
    sw._now, sw._new_id, sw._unique_question_key, sw.save_questions = (lambda: now), new_id, ukey, save
    try:
        args = {"projects": projects, "docs": docs, "questions": loaded, "sid": sid, "mint_from": k0}
        r = add("sync", args, lambda: {"added": tq.sync(projects, lambda n: docs.get(n), paths),
                                       "saved": saved[-1] if saved else None}, now)
    finally:
        sw._now, sw._new_id, sw._unique_question_key, sw.save_questions = orig
    # dal sayımı
    texts = collections.defaultdict(set)
    for n in set(projects):
        if docs.get(n):
            texts[docs[n]].add(n)
    if err(r):
        STATS["sync:error"] += 1
        return r
    if any(len(s) > 1 for s in texts.values()):
        STATS["sync:shared"] += 1
        mf = {q.project for q in loaded if tq.is_tbd_file(q)}
        if any(len(s) > 1 and min(s) not in mf and s & mf for s in texts.values()):
            STATS["sync:mine_first"] += 1
    if r["saved"] is None:
        STATS["sync:unchanged" if texts else "sync:nosave"] += 1
        return r
    STATS["sync:added"] += r["added"] > 0
    STATS["sync:closed"] += any(q["answer"] == tq.CLOSED_ANSWER and q["answered_at"] == now for q in r["saved"])
    per = collections.Counter(q["project"] for q in r["saved"] if q["status"] == "open"
                              and q["source"].startswith(tq.SOURCE_PREFIX))
    for t, names in texts.items():
        for n in names:
            try:
                many = len(tq.open_items(t)) > tq.PER_PROJECT_OPEN
            except ValueError:
                many = False
            if per[n] == tq.PER_PROJECT_OPEN and many:
                STATS["sync:cap"] += 1
    return r


# ── test_steward_tbd_file_questions belgeleri ──
KULTUR = """# TOBEDECIDED

## Raised
- Q19. **A5 R7:** Keep minus 1 / restore. Recommend: keep.
- Q25. **A5 robustness:** fix? Öneri: evet.
- Q16. DECIDED 2026-11-27: sheet written. Enter 100?
- Q37. **Final 1900004115 (öneri 149):** (a) olduğu gibi (b) düşür. Öneri: a.

## Bağlanamayan sahip cevapları (TBD maddesi bulunamadı)
- Sahip cevabı (2026-12-05, değnekçi) [q1] (soru: Q25. A5 dayanıklılık): evet
"""

# G10: içeriği sonradan aynılaşan ikinci projenin açık sorusu madde kapanınca kapanır
put([])
_D = "- Q1. **Biçim:** (a) (b). Öneri: a.\n"
run_sync(["a", "b"], {"a": _D, "b": "- Q0. not\n" + _D})
run_sync(["a", "b"], {"a": _D, "b": _D})
_D2 = _D.replace("- Q1. ", "- Q1. KAPANDI ") + "- Q2. **Yeni:** x? Öneri: a.\n"
run_sync(["a", "b"], {"a": _D2, "b": _D2})
put([])

BUWEB = """# To Be Decided

## Raised
22. **Late final:** (a) accept (b) reject. Recommend: a.
19. CEVAPLANDI 2026-12-03: yazildi. **Round.** (a) write?
23. **Bonus:** nothing to decide here.
"""
FAIZ = """# TOBEDECIDED (faiz)

## #3 Erişim notları
Sahipten bir şey istenmiyor.

## #5 Bot kontrolü
Cevaplandı (29 Kas). Öneri: (a).

## #46 12. bölüme 2024 çalışması (5 Ara)
Seçenekler: (a) eklenir; (b) eklenmez. Öneri: (a).
"""
APPROVED = ("1. ONERI ONAYLI (sahip 6 Ara), YAZIM BEKLIYOR: **Sheet cells.** (a) write (b) skip. Recommend: a.\n"
            "2. **Late final:** (a) accept (b) reject. Recommend: a.\n")
for t in (KULTUR, BUWEB, FAIZ, APPROVED, FAIZ + "\n## #47 not\nTBD#46 KAPANDI: eklendi.\n", "- Q1. only a question?\n",
          KULTUR + BUWEB + FAIZ, KULTUR.replace("\n", "\r\n"), KULTUR.replace("- Q37. **Final", "- Q37. DECIDED **Final")):
    items(t)

# ── elle kenar durumları: open_items / _blocks / _mentions ──
CLOSERS = ["~~x~~", "✅", "Soru yok", "soru yok", "SORU YOK", "CEVAPLANDI", "Cevaplandı", "cevaplandı", "CEVAPLAN",
           "Cevap: a", "Cevap (a)", "Cevap a", "xCevap: a", "_Cevap: a", "KAPANDI", "Kapandı", "kapandı", "KARAR",
           "KARARLI", "_KARAR", "KARAR_", "KARAR2", "DECIDED", "answered", "Answered", "unanswered", "answered_",
           "ANSWERED", "UNANSWERED", "CLOSED", "Sahip cevabı", "sahip cevabı", "ONAYLI", "onaylı", "Onaylı", "ONAYLANDI",
           "onaylandı", "Onaylandı", "YAZIM BEKLIYOR", "YAZIM BEKL", "approved", "Approved", "disapproved", "APPROVED",
           "Karar", "~ ~", "✔"]
for c in CLOSERS:
    items(f"- Q1. soru {c}. Öneri: a.\n")
    items(f"- Q2. soru? Öneri: a.\n- Q9. not Q2 {c}\n")
EDGE = [
    None, "", "\n", "\r\n", " ", "- Q1. Öneri", "- Q1) Öneri", "- Q1.Öneri", "- Q1 . Öneri", "-  Q1. Öneri",
    "- q1. Öneri", "* Q1. Öneri", " - Q1. Öneri", "- Q. Öneri", "- Q1a. Öneri", "- Q١٢. Öneri", "- Q１２) Öneri",
    "- Q007. Öneri\n- Q7. Öneri", "- Q1. x\n- Q1. Öneri", "- Q1. Öneri\n- Q1. Öneri", "- Q1. Öneri\n## #1 Öneri\n1. **Öneri**",
    "1. **a** Öneri", "1. a Öneri", "1.**a** Öneri", "1.  ** Öneri", "１２. **x** Öneri", "٣. **x** Öneri", "1) **x** Öneri",
    "12. Öneri\n  **devam**", "12. *x* Öneri *", "12. x\r**", "## #5 başlık\nÖneri\n### alt\n## sonraki", "## #5\nÖneri",
    "##  #5 Öneri", "### #5 Öneri", "## #5 Öneri\n## #6 Recommend\n", "## #٤٦ Öneri", "## #5 x\n\nÖneri\n\n",
    "- Q1. a\n  Öneri\n\tdevam\n\n  kopuk Recommend", "- Q1. a\n Öneri\r\n  x", "- Q1. a\n\u00a0Öneri", "- Q1. a\n\x0bÖneri",
    "- Q1. a\u3000b\x1cc  d\x85e Öneri", "- Q1. \u200bx Öneri", "##### #1 x", "- Q1. ÖNERİ", "- Q1. öneri", "- Q1. recommend",
    "- Q1. Recommended", "- Q1. Önerim", "- Q1. Öneri\n- Q1x. DECIDED", "- Q1. Öneri\nQ1 DECIDED", "- Q1. Öneri\nxQ1 DECIDED",
    "- Q1. Öneri\nQ10 DECIDED", "- Q1. Öneri\nQ1_ DECIDED", "- Q1. Öneri\nQ1. DECIDED", "- Q1. Öneri\nq1 DECIDED",
    "- Q01. Öneri\nQ1 DECIDED", "- Q1. Öneri\nQ01 DECIDED", "- Q١. Öneri\nQ١ DECIDED", "- Q١. Öneri\nQ1 DECIDED",
    "#46 KAPANDI\n## #46 Öneri", "TBD #46 KAPANDI\n## #46 Öneri", "TBD#46 KAPANDI\n## #46 Öneri",
    "x#46 KAPANDI\n## #46 Öneri", "#460 KAPANDI\n## #46 Öneri", "#46_ KAPANDI\n## #46 Öneri", "#46a KAPANDI\n## #46 Öneri",
    "#46. KAPANDI\n## #46 Öneri", "# 46 KAPANDI\n## #46 Öneri", "## #46 Öneri\n## #47 x\n#46 KAPANDI\n",
    "- Q46 KAPANDI\n## #46 Öneri", "## #46 Öneri\n#46 KAPANDI",
    "22. **x** Öneri\nmadde 22 KAPANDI", "22. **x** Öneri\nMadde 22 KAPANDI", "22. **x** Öneri\nMADDE 22 KAPANDI",
    "22. **x** Öneri\nitem 22 CLOSED", "22. **x** Öneri\nİtem 22 CLOSED", "22. **x** Öneri\nıtem 22 CLOSED",
    "22. **x** Öneri\nİTEM 22 CLOSED", "22. **x** Öneri\nmaddé 22 CLOSED", "22. **x** Öneri\nmadde  22 CLOSED",
    "22. **x** Öneri\nmadde 220 CLOSED", "22. **x** Öneri\nxmadde 22 CLOSED", "22. **x** Öneri\nmadde 22x CLOSED",
    "22. **x** Öneri\n_madde 22 CLOSED", "22. **x** Öneri\nmadde 22. CLOSED", "022. **x** Öneri\nmadde 22 CLOSED",
    "22. **x** Öneri\nmadde 22", "22. **x** Öneri\nKAPANDI", "- Q1. **a** password: hunter2 Öneri",
    "- Q1. " + "x" * 2500 + " Öneri", "## #9 Öneri\n" + ("satır y\n" * 900), "- Q" + "9" * 25 + ". Öneri\n- Q8. Öneri",
    "- Q" + "1" * 4300 + ". Öneri", "- Q" + "1" * 4301 + ". Öneri", "- Q" + "0" * 4301 + ". Öneri",
    "- Q" + "1" * 4301 + ". DECIDED Öneri", "- Q1. Öneri\n- Q" + "1" * 4301 + ". Öneri", "## #" + "٥" * 4301 + " Öneri",
    "#- ## - #x\n## #3 - # Öneri", "- Q1. ##-- Öneri", "\ufeff- Q1. Öneri", "- Q1. Öneri\u2028devam", "- Q1. a\u0085 Öneri",
]
for t in EDGE:
    items(t)
for ref in ["Q1", "Q١٢", "TBD#46", "TBD#٤٦", "madde 22", "madde ２２", "Q" + "1" * 30, "madde 0"]:
    men(ref)
for lines in [[], [""], ["- Q1. a", "  b", "\tc", "d"], ["## #1 a", "x", "## b", "## #2 c", "- Q3. d", "  e"],
              ["- Q1. a", "- Q2. b", " ", ""], ["1. **x**", "## #2 y", "  z"]]:
    blk(lines)

# ── is_tbd_file / engine_view ──
SOURCES = ["tbd-file:Q1", "tbd-file:", "tbd-file:madde 22", "TBD-FILE:Q1", " tbd-file:Q1", "tbd-file", "tbd-fileQ1",
           "s", "", "brain", "kw-2"]
STATUSES = ["open", "answered", "OPEN", "", "open "]
for s in SOURCES:
    for st in ("open", "answered"):
        is_tbd(Q("q1", "kw", source=s, status=st))
view([])
for s in SOURCES:
    for st in STATUSES:
        view([Q("q1", "kw", source=s, status=st), Q("q2", "kw", source="tbd-file:Q2")])

# ── rastgele belgeler ──
NUMS = ["1", "2", "7", "07", "12", "22", "37", "46", "100", "١٢", "１２", "0", "9" * 22]
WORDS = ["soru", "karar", "**kalın**", "(a) x (b) y", "password: s3cr3t", "İstanbul", "ıslak", "\u3000", "\x1c", "-",
         "#", "Q12", "#46", "madde 7", "item 22", "**", "~~", "x" * 60]
MADDE = ["madde", "Madde", "MADDE", "item", "İtem", "ıtem", "ITEM", "İTEM"]
INDENTS = ["  ", "\t", "   - alt "]   # 3.10: f-string ifadesinde ters bölü olamaz


def rnd_line(r):
    n = r.choice(NUMS)
    w = " ".join(r.choice(WORDS) for _ in range(r.randint(0, 4)))
    kind = r.random()
    if kind < 0.22:
        line = f"- Q{n}{r.choice(['.', ')', '.', '', ' .'])} {w}"
    elif kind < 0.36:
        line = f"{n}. {r.choice(['**' + w + '**', w])}"
    elif kind < 0.48:
        line = f"{r.choice(['## #', '## #', '##  #', '### #'])}{n}{r.choice([' ', ' ', ''])}{w}"
    elif kind < 0.62:
        line = f"{r.choice(INDENTS)}{w}"
    elif kind < 0.72:
        pre = r.choice(["", "", "x", "TBD ", "- "])
        ref = r.choice([f"Q{n}", f"#{n}", f"TBD#{n}", f"{r.choice(MADDE)} {n}"])
        line = f"{pre}{ref}{r.choice(['', '', '0', '_', 'a', '.'])} {r.choice(CLOSERS)}"
    elif kind < 0.8:
        line = r.choice(["", "", "# Başlık", "## Raised", "\r"])
    else:
        line = w
    if r.random() < 0.3:
        line += " " + r.choice(["Öneri: a.", "Recommend: b.", "öneri", "ÖNERİ"])
    if r.random() < 0.12:
        line += " " + r.choice(CLOSERS)
    if r.random() < 0.05:
        line += "\r"
    return line


def rnd_doc(r):
    return "\n".join(rnd_line(r) for _ in range(r.choice([0, 1, 2, 4, 6, 10, 16, 30])))


r = random.Random(4646)
for _ in range(4000):
    items(rnd_doc(r))

# ── sync: test_steward_tbd_file_questions sahneleri (gerçek depo) ──
put([Q(f"s{k}", "kw", text=t) for k, t in enumerate((
    "birinci ayrı konu hakkında karar ne olsun", "ikinci bambaşka mesele için onay verir misiniz",
    "üçüncü iş: sunucu taşınsın mı yoksa kalsın mı"))])
run_sync(["kw"], {"kw": KULTUR})
run_sync(["kw"], {"kw": KULTUR})
view(sw.load_questions())
put([])
run_sync(["kw2", "kw"], {"kw": KULTUR, "kw2": KULTUR})
put([])
run_sync(["kw"], {"kw": "".join(f"- Q{n}. soru {n}? Öneri: a.\n" for n in range(1, 12))})
put([])
run_sync(["kw"], {"kw": KULTUR})
run_sync(["kw"], {"kw": ""})
run_sync(["kw"], {"kw": None})
run_sync(["kw"], {"kw": KULTUR.replace("- Q37. **Final", "- Q37. DECIDED **Final")})
put([])
run_sync(["kw"], {"kw": KULTUR})
qs = sw.load_questions()
for q in qs:
    if "Q37" in q.text:
        q.status, q.answer, q.answered_at, q.answered_by = "answered", "a", NOW + 5, "owner_panel"
put(qs)
run_sync(["kw"], {"kw": KULTUR.replace("Öneri: a.", "Öneri: a. Sahip cevabı: a")}, now=NOW + 60)
run_sync(["kw"], {"kw": KULTUR}, now=NOW + 120)

# ── sync: elle kenarlar ──
put([])
run_sync([], {})
run_sync(["yok"], {})
run_sync(["a", "b"], {"a": "", "b": None})
run_sync(["a", "a"], {"a": KULTUR})
run_sync(["a"], {"a": "# boş\n"})
put([Q("q0", "b", source="tbd-file:Q99", status="answered")])
run_sync(["a", "b"], {"a": KULTUR, "b": KULTUR})              # b'de dosya sorusu var: paylaşılan dosya b'ye
put([Q("q0", "zz", source="tbd-file:Q99", status="answered")])
run_sync(["ç", "a", "Z", ""], {"ç": FAIZ, "a": FAIZ, "Z": BUWEB, "": KULTUR})
put([Q("q0", "", source="tbd-file:Q1")])
run_sync(["ç", "zz", "a"], {"ç": FAIZ, "zz": FAIZ, "a": FAIZ})
MANY = "".join(f"- Q{n}. soru {n}? Öneri: a.\n" for n in range(1, 13))
for n_open in (3, 4, 5, 6, 7):
    put([Q(f"q{k}", "kw", source=f"tbd-file:Q{k + 1}") for k in range(n_open)])
    run_sync(["kw"], {"kw": MANY})
put([Q("q0", "kw", source="tbd-file:Q1", status="answered"), Q("q1", "kw", source="tbd-file:Q2"),
     Q("q2", "kw", source="tbd-file:Q50"), Q("q3", "kw", source="tbd-file:"), Q("q4", "kw", source="s"),
     Q("q5", "kx", source="tbd-file:Q3"), Q("q6", "kw", source="tbd-file:Q4", status="OPEN")])
run_sync(["kw", "kx"], {"kw": MANY, "kx": MANY}, now=NOW + 7.5)
put([])
run_sync(["kw"], {"kw": "- Q7. a Öneri\n- Q07. b Öneri\n- Q٧. c Öneri\n7. **d** Öneri\n## #7 e Öneri\n"
                        "- Q" + "9" * 30 + ". f Öneri\n- Q١٠. g Öneri\n- Q9. h Öneri\n"})
put([])
run_sync(["kw"], {"kw": "- Q1. **a** password: hunter2 Öneri: parola=xyz\n  pwd root s3cr3t\n- Q2. " + "y" * 2100 +
                        " Öneri\n## #3 Öneri\n" + "z" * 7000 + "\n"})
put([])
run_sync(["a", "b"], {"a": KULTUR, "b": "- Q" + "1" * 4301 + ". Öneri"})   # a işlendi, b ValueError: kaydedilmez
run_sync(["a"], {"a": "- Q1. Öneri\n- Q" + "1" * 4301 + ". DECIDED Öneri"})
put([Q("q0", "kw", source="tbd-file:Q19")])
run_sync(["kw"], {"kw": KULTUR}, sid="iso")
put([Q("q0", "kw", source="tbd-file:Q19")], sid="iso")
run_sync(["kw"], {"kw": KULTUR}, sid="iso")


# ── sync zincirleri: GERÇEK depo turdan tura ──
def chain(seed, steps=8):
    cr = random.Random(seed)
    sid = cr.choice(["default", "default", "iso"])
    put([], sid)
    names = cr.sample(["a", "b", "ç", "kw", "kw2", "Z", ""], cr.choice([1, 2, 3]))
    docs = {n: rnd_doc(cr) if cr.random() < 0.6 else cr.choice([KULTUR, MANY, FAIZ, BUWEB]) for n in names}
    t = NOW
    for _ in range(steps):
        t += cr.choice([1.0, 30.0, 600.0])
        if cr.random() < 0.4 and len(names) > 1:
            a, b = cr.sample(names, 2)
            docs[a] = docs[b]
        for n in names:
            x = cr.random()
            if x < 0.15:
                docs[n] = cr.choice(["", None])
            elif x < 0.35:
                docs[n] = (docs.get(n) or "") + "\n" + rnd_line(cr)
            elif x < 0.5 and docs.get(n):
                ls = docs[n].split("\n")
                k = cr.randrange(len(ls))
                ls[k] = ls[k] + " " + cr.choice(CLOSERS)
                docs[n] = "\n".join(ls)
            elif x < 0.6:
                docs[n] = cr.choice([KULTUR, MANY, FAIZ, BUWEB, rnd_doc(cr)])
        qs = sw.load_questions(sw.paths_for(sid))
        for q in qs:
            if q.status == "open" and cr.random() < 0.2:
                q.status, q.answer, q.answered_at = "answered", "a", t
        if cr.random() < 0.2:
            qs.append(Q(f"x{cr.randrange(10 ** 6)}", cr.choice(names), source=cr.choice(["s", "tbd-file:Q1", "brain"])))
        put(qs, sid)
        projects = list(names) + ([cr.choice(names + ["yok"])] if cr.random() < 0.3 else [])
        cr.shuffle(projects)
        run_sync(projects, dict(docs), sid, t)


for seed in range(400):
    chain(seed)

need = ["blk:q", "blk:madde", "blk:tbd", "blk:long", "blk:none", "why:dup", "why:closed", "why:no_ask", "why:elsewhere:q",
        "why:elsewhere:tbd", "why:elsewhere:madde", "why:elsewhere_case", "why:open", "items:some", "items:none",
        "items:error", "tbd:True", "tbd:False", "ev:drop", "ev:keep", "sync:nosave", "sync:unchanged", "sync:added",
        "sync:closed", "sync:cap", "sync:shared", "sync:mine_first", "sync:error"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}")
assert set(OUT) == set(OWN), sorted(set(OWN) ^ set(OUT))

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for name in OWN:
    old = os.path.join(dst, PREFIX + name + ".jsonl.gz")
    if os.path.exists(old):
        os.remove(old)
for name, lines in sorted(OUT.items()):
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw, \
            gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in lines).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
