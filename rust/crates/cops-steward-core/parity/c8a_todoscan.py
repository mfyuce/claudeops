#!/usr/bin/env python3
"""C8a dilimi `todoscan`: `py/claudeops/commands/web_steward.py`nin TODO taraması, GERÇEK Python'dan.

Gerçek işlevler çağrılır: `_todo_line_tagged`, `_scan_todo`, `_oldest_open_of`, `_todo_owned_by_other`, `_open_work_gated_of`
(`count` gövdesi; `_open_work_of`/`_open_tbd_of` sayıları veren sahte ile değiştirilir) ve `_claim_check_of`. Dosyaya bağlı
olanlar (`_scan_todo`, `_oldest_open_of`, `_claim_check_of`) yalıtılmış geçici dizinde GERÇEK dosyalarla koşar (TODO.md/DONE.md
baytları aynen yazılır: CRLF, tek CR, `\\x0b \\x0c \\x1c-\\x1e \\x85 U+2028 U+2029` dahil); `_cwd_resolver` geçici dizine
yönlendirilir, `_doc_path`ın git çağrısı (`rev-parse --git-common-dir`) taklit edilir (symlink'li worktree düzeni için).
Üç yerleşim: `plain` (dosya projenin kendi klasöründe), `link` (TODO.md başka kayıtlı projenin klasöründeki dosyaya symlink =
paylaşılan), `samecwd` (aynı klasörü paylaşan, adı diğerinin uzantısı olan proje = paylaşılan).

Vektör: `args` Python parametre adlarıyla; `_scan_todo`ta `shared` = GERÇEK `_todo_owned_by_other`un o yerleşimdeki sonucu.
`_todo_owned_by_other` vektörü realpath SONRASI değerleri taşır (`own_real`, `home`, `others` = kayıt sırasıyla `(ad,
realpath ya da "")`). `_claim_check_of`ta `_pid_alive`/`_gate_ahead` sözlük/sabitle değiştirilir ve ÇAĞRILARI da kaydedilir.
`open_text_lines` = Python'un `open(..., encoding="utf-8", errors="replace")` satır okuması (`for ln in f`).

Girdiler: elle kenarlar, `py/tests` sahneleri (`test_steward_owner_todo`, `test_steward_symlinked_todo`, `test_cila_gate_nudge`,
`test_steward_stale_note`) ve tohumlu rastgele belgeler. Dal kapsamı eksikse kırmızı çıkar. Çıktı
`fixtures/c8a/web_steward.<işlev>.jsonl.gz`. Taşınmayan (üretici kullanmaz): bozuk UTF-8 baytlı dosya (kod çözme G/Ç'dedir),
2 MB üstü dosya, uzak/bilinmeyen proje (çağıran). Kullanım: `python3 parity/c8a_todoscan.py` (`-I` değil: `web_steward` içe aktarımı kullanıcı site-paketindeki `websockets`i ister).
"""
import collections, gzip, json, os, random, re, shutil, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
ENVDIR = env.isolate()
sys.path.insert(0, os.path.join(env.PY, "tests"))
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

PREFIX = "web_steward."
OWN = ["todoscan_consts", "_todo_line_tagged", "_scan_todo", "_oldest_open_of", "_todo_owned_by_other", "_open_work_gated_of",
       "_claim_check_of", "open_text_lines"]
LIMIT = {"_todo_line_tagged": 3000, "_scan_todo": 6000, "_oldest_open_of": 3000, "_todo_owned_by_other": 3000,
         "_open_work_gated_of": 1000, "_claim_check_of": 3000, "open_text_lines": 1500}
OUT, SEEN, STATS = {}, set(), collections.Counter()
W = os.path.join(ENVDIR, "w")
DIR_A, DIR_B = os.path.join(W, "a"), os.path.join(W, "b")
GIT = {"common": ""}     # `_doc_path`ın taklit git çıktısı (`A` için)


def add(name, args, fn):
    assert name in OWN, name
    before = json.loads(json.dumps(args, allow_nan=False))
    try:
        ret = fn()
    except Exception as e:  # noqa: BLE001
        ret = {"__error__": type(e).__name__, "msg": str(e)[:300]}
    line = json.dumps({"args": before, "ret": ret, "now": 0}, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    line = line.replace(ENVDIR, "/tmp/cops-parity-E")     # geçici kök: vektör belirlenimli (yollar yalnız dizge olarak kıyaslanır)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)
    return ret


# ── G/Ç taklitleri ──
def fake_run(cmd, **kw):
    cwd = cmd[2] if len(cmd) > 2 else ""
    return types.SimpleNamespace(stdout=(GIT["common"] + "\n") if cwd == DIR_A and GIT["common"] else "", stderr="", returncode=0)


ws.subprocess = types.SimpleNamespace(run=fake_run, SubprocessError=Exception)
CWDS = {}
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))


def put(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if os.path.lexists(path):
        os.remove(path)
    if isinstance(data, str):
        data = data.encode("utf-8")
    with open(path, "wb") as f:
        f.write(data)


def layout(kind, proj, other):
    """Yerleşimi kur; `(projects, ana dosya yolu)`. TODO.md içeriği sonra `put(main)` ile yazılır."""
    shutil.rmtree(W, ignore_errors=True)
    os.makedirs(DIR_A)
    os.makedirs(DIR_B)
    CWDS.clear()
    GIT["common"] = ""
    if kind == "plain":
        CWDS.update({proj: DIR_A, other: DIR_B})
        main = os.path.join(DIR_A, "TODO.md")
    elif kind == "link":
        CWDS.update({proj: DIR_A, other: DIR_B})
        main = os.path.join(DIR_B, "TODO.md")
        GIT["common"] = os.path.join(DIR_B, ".git")
        os.symlink(main, os.path.join(DIR_A, "TODO.md"))
    else:       # samecwd (diğerinin uzantısı) / samecwd_unrelated
        CWDS.update({proj: DIR_A, other: DIR_A})
        main = os.path.join(DIR_A, "TODO.md")
    projects = {proj: sw.Project(name=proj, phase="planned"), other: sw.Project(name=other, phase="planned")}
    return projects, main


def owned(projects, proj):
    cwd = CWDS[proj]
    real = ws._doc_path(cwd, "TODO.md")
    return bool(real) and ws._todo_owned_by_other(projects, proj, cwd, real, ws._cwd_resolver()), real


def other_name(proj, kind):
    if kind == "samecwd":
        return proj[:max(1, len(proj) // 2)] if len(proj) > 1 else "x"
    if kind == "samecwd_unrelated":
        return "diger"
    return "diger"


# ── sabitler ──
add("todoscan_consts", {}, lambda: {
    "DONE": ws._TODO_DONE_RE.pattern, "DONE_FLAGS": ws._TODO_DONE_RE.flags, "TAG": ws._TODO_OPEN_TAG_RE.pattern,
    "TAG_FLAGS": ws._TODO_OPEN_TAG_RE.flags, "TODO_MAX_BYTES": ws.sa.TODO_MAX_BYTES})
STATS["todoscan_consts"] += 1


# ── sarmalar ──
def tagged(ln, proj):
    r = add("_todo_line_tagged", {"ln": ln, "proj": proj}, lambda: ws._todo_line_tagged(ln, proj))
    STATS["tag:" + str(r)] += 1
    return r


def lines_of(text):
    path = os.path.join(W, "lines.txt")
    put(path, text)
    with open(path, encoding="utf-8", errors="replace") as f:
        return list(f)


def lines(text):
    r = add("open_text_lines", {"text": text}, lambda: lines_of(text))
    STATS["lines:multi"] += len(r) > 1
    STATS["lines:cr"] += "\r" in text
    STATS["lines:odd"] += any(c in text for c in "\x0b\x0c\x1c\x1d\x1e\x85  ")


def scan(text, proj, kind="plain", skip_cila=False):
    other = other_name(proj, kind)
    projects, main = layout(kind, proj, other)
    put(main, text)
    shared, real = owned(projects, proj)
    want = {"plain": False, "link": True, "samecwd_unrelated": False,
            "samecwd": len(proj) > len(other) and proj.startswith(other)}[kind]
    assert shared == want, (kind, proj, other, shared)
    r = add("_scan_todo", {"text": text, "proj": proj, "shared": shared, "skip_cila": skip_cila},
            lambda: (lambda x: None if x is None else list(x))(ws._scan_todo(projects, proj, skip_cila)))
    ls = lines_of(text)
    STATS["scan:shared_none"] += shared and r is None
    STATS["scan:shared_some"] += shared and r is not None
    boxed_any = any(re.match(r"\s*(?:[-*+]|\d+[.)])\s*\[[ ~xX]\]", ln) for ln in ls)
    STATS["scan:fallback"] += (not shared) and r is not None and r[0] > 0 and not boxed_any
    STATS["scan:plain_owner"] += (not shared) and r is not None and r[1] > 0
    STATS["scan:plain_zero"] += (not shared) and r == [0, 0]
    STATS["scan:cila_skipped"] += skip_cila and any("Fable cila" in ln and re.match(r"\s*(?:[-*+]|\d+[.)])\s*\[[ ~]\]", ln)
                                                    for ln in ls)
    return r


def oldest(text, proj="p", kind="plain"):
    projects, main = layout(kind, proj, other_name(proj, kind))
    put(main, text)
    shared, _ = owned(projects, proj)
    r = add("_oldest_open_of", {"text": text, "proj": proj, "shared": shared}, lambda: ws._oldest_open_of(projects)(proj))
    STATS["oldest:shared_some"] += shared and r != ""
    STATS["oldest:shared_none"] += shared and r == ""
    STATS["oldest:empty"] += r == ""
    STATS["oldest:some"] += r != ""
    box = [ln for ln in lines_of(text) if re.match(r"\s*(?:[-*+]|\d+[.)])\s*\[[ ~]\]", ln) and not sw.OWNER_WAIT_LINE_RE.search(ln)]
    STATS["oldest:cila_only"] += bool(box) and all("Fable cila" in ln for ln in box) and r != ""
    return r


def real_of(path_str):
    return os.path.realpath(path_str)


def own_case(proj, others, own_cwd, home_dir):
    """`others`: [(ad, ham klasör ya da "")] (ad tekil). Gerçek `_todo_owned_by_other`; vektör realpath sonrası değerlerle."""
    seen, uniq = set(), []
    for n, c in others:
        if n not in seen:
            seen.add(n)
            uniq.append((n, c))
    table = dict(uniq)
    projects = {n: sw.Project(name=n) for n, _ in uniq}
    real = os.path.join(real_of(home_dir), "TODO.md")
    args = {"proj": proj, "own_real": real_of(own_cwd), "home": os.path.dirname(real),
            "others": [[n, real_of(c) if c else ""] for n, c in uniq]}
    return add("_todo_owned_by_other", args, lambda: ws._todo_owned_by_other(projects, proj, own_cwd, real,
                                                                         lambda n: table.get(n, "")))


def gated(real, all_, tbd):
    saved = (ws._open_work_of, ws._open_tbd_of)
    ws._open_work_of = lambda projects, skip_cila=False: (lambda p: real if skip_cila else all_)
    ws._open_tbd_of = lambda projects: (lambda p: tbd)
    try:
        r = add("_open_work_gated_of", {"real": real, "all": all_, "tbd": tbd},
                lambda: ws._open_work_gated_of({"p": sw.Project(name="p")})("p"))
    finally:
        ws._open_work_of, ws._open_tbd_of = saved
    if real is None:
        STATS["gate:real_none"] += 1
    elif real > 0:
        STATS["gate:real_pos"] += 1
    else:
        cila = max(0, int(all_ or 0) - real)
        STATS["gate:cila0"] += cila == 0
        STATS["gate:cila_tbd0"] += bool(cila) and int(tbd or 0) > 0
        STATS["gate:cila_ready"] += bool(cila) and not int(tbd or 0) > 0
    return r


def claim(notes, todo, done, alive=None, gate=None):
    alive = alive or {}
    projects, _ = layout("plain", "p", "diger")
    for name, data in (("TODO.md", todo), ("DONE.md", done)):
        if data is not None:
            put(os.path.join(DIR_A, name), data)
    pid_calls, gate_calls = [], [0]
    saved = (ws._pid_alive, ws._gate_ahead)

    def pa(pid):
        pid_calls.append(pid)
        return alive.get(str(pid))

    def ga(cwd):
        gate_calls[0] += 1
        return gate

    ws._pid_alive, ws._gate_ahead = pa, ga
    projects["p"].notes = notes
    args = {"notes": notes, "todo": todo, "done": done, "alive": alive, "gate": gate}
    try:
        def call():
            pid_calls.clear()
            gate_calls[0] = 0
            out = ws._claim_check_of(projects)("p")
            return {"out": out, "pids": list(pid_calls), "gate_calls": gate_calls[0]}
        r = add("_claim_check_of", args, call)
    finally:
        ws._pid_alive, ws._gate_ahead = saved
    out = r["out"]
    STATS["claim:empty_notes"] += not notes.strip()
    STATS["claim:stale"] += any("sıradaki iş" in x for x in out)
    STATS["claim:pid_dead"] += any("PID" in x and "YOK" in x for x in out)
    STATS["claim:gate0"] += any("kapıda" in x for x in out)
    STATS["claim:pid_alive_no_msg"] += bool(r["pids"]) and not any("PID" in x for x in out)
    STATS["claim:gate_called"] += r["gate_calls"] > 0
    STATS["claim:none"] += not out and bool(notes.strip())
    return r


# ── elle kenarlar ──
BULLETS = ["-", "*", "+", "1.", "4.", "12)", "٣.", "１.", "x", "", "•", "–", "1", "1.1."]
BOXES = ["[ ]", "[~]", "[x]", "[X]", "[]", "[  ]", "[-]", "[ ]x", "[ ]", "[✓]", "[xx]"]
EDGE_LINES = ["- [ ] a\n", "* [~] b\n", "4. [ ] c\n", "3) [x] d\n", "+ [X] e\n", "- [ ]no space\n", "-[ ]x\n", "1.[~]y\n",
              "  - [ ] girintili\n", "\t* [ ] sekme\n", "　- [ ] ideografik\n", "\x1c- [ ] fs\n", " - [ ] nbsp\n",
              "٣. [ ] unicode rakam\n", "١٢) [~] iki rakam\n", "１. [ ] tam genişlik\n", "- [  ] iki boşluk\n", "- [] boş\n",
              "- [ ]\n", "- [ ]   \n", "- [ ]\r\n", "- [ ]\r", "- [ ]", "5. [B] etiketli\n", "8. Tablo/grafik\n", "- Tablo\n",
              "- \n", "-\n", "- x\n", "-  x\n", "9. eski (YAPILDI)\n", "9. eski (done)\n", "9. Done list\n", "9. UNDONE\n",
              "9. donex\n", "9. xdone\n", "9. DONE_\n", "9. _DONE\n", "9. DONEı\n", "9. ıDONE\n", "9. ✅ bitti\n", "9. tamam\n",
              "9. TAMAMEN\n", "9. yapıldı\n", "9. YAPILDI\n", "9. yapildi\n", "9. kapandı\n", "9. KAPANDI\n", "9. çözüldü\n",
              "9. ÇÖZÜLDÜ\n", "9. cozuldu\n", "- SAHİPTE: parola\n", "- sahipte\n", "- (sahip) x\n", "- DIŞ GİRDİ x\n",
              "- DIS GIRDI x\n", "- dış girdi\n", "- sahip kararı bekliyor\n", "- sahip karari bekliyor\n", "- Sahip Kararı Bekliyor\n",
              "- sahip  kararı  bekliyor\n", "- sahip kararı bekliyor\n", "- STEWARD-ASK x\n", "- SAHİBE SORULDU\n",
              "- SAHIBE SORULDU\n", "- sahibe bırak\n", "- sahibe birak\n", "- sahip cevabı bekliyor\n", "- sahipin kararı bekl\n",
              "- sahip kararı̇ bekl\n", "- karar sahipte bekl\n", "- kararı sahibe bekl\n", "- sahip cevab́ı bekl\n",
              "- [ ] SAHİPTE: parola\n", "- [ ] SAHIPTE: dosya\n", "- [ ] sahipte bu\n", "- [ ] sahİpte\n", "- [ ] sahıpte\n",
              "- [ ] (sahip) onay\n", "- [ ] (Sahip)\n", "- [ ] DIŞ GİRDİ BEKLİYOR\n", "- [ ] diş girdi\n", "- [ ] DİŞ GİRDİ\n",
              "- [ ] DIŞ GİRDİ\n", "- [ ] DIŞ\x1cGİRDİ\n", "- [ ] sahip kararı bekliyor\n", "- [ ] sahip karârı bekl\n",
              "- [ ] Fable cila: bölüm\n", "- [~] Fable cila\n", "- [ ] fable cila\n", "- [ ] Fable  cila\n", "- [ ] FABLE CILA\n",
              "- [ ] Fable cila SAHİPTE\n", "- [x] Fable cila\n", "- [ ] (sahip) Fable cila\n", "- [x] SAHİPTE: kapalı\n",
              "- [ ] (rs-prov, edge) x\n", "- [ ] (26 Kas, copsdev; kapı: cops) y\n", "- [x] (copsdevderbent) bitti\n",
              "- [ ] (cops, copsdevderbentx) başkası\n", "- [ ] (sahip cevabı, copsdevderbent) SAHİPTE z\n",
              "- [ ] (copsdevderbent, edge) x\n", "- [~] (Rs_Prov) x\n", "- [ ]  (  rs prov  ) x\n", "- [ ] () x\n", "- [ ] (,) x\n",
              "- [ ] (;) x\n", "- [ ] (a;b,c) x\n", "- [ ] (x) (rsprov)\n", "- [ ] x (rsprov)\n", "- [ ] ((rsprov)\n",
              "- [ ] (rsprov\n", "- [ ] (rsprov))\n", "- [ ] (rsprov\n)\n", "- [ ] (rs\nprov)\n", "- [ ] (RSPROV)\n", "- [ ] (İzmir)\n",
              "- [ ] (izmir)\n", "- [ ] (ızmır)\n", "- [ ] (IZMIR)\n", "- [ ] (Işık)\n", "- [ ] (ışık)\n", "- [ ] (ΟΔΥΣΣΕΥΣ)\n",
              "- [ ] (οδυσσευς)\n", "- [ ] (οδυσσευσ)\n", "- [ ] (ǅ)\n", "- [ ] (ǆ)\n", "- [ ] (K)\n", "- [ ] (k)\n",
              "- [ ] (ß)\n", "- [ ] (SS)\n", "- [ ] (ss)\n", "- [ ] (٣)\n", "- [ ] (3)\n", "- [ ] (x²)\n", "- [ ] (x2)\n",
              "- [ ] (a_b)\n", "- [ ] (ab)\n", "- [ ] (a-b)\n", "- [ ] (a.b)\n", "- [ ] (ａｂ)\n", "- [ ] (ªb)\n", "- [ ] (ab)\r\n",
              "- [ ] (ab)\r", "- [ ] ​(ab)\n", "- [ ] (​ab)\n", "- [ ] (áb)\n", "- [ ] (á)\n", "- [ ] (á)\n",
              "﻿- [ ] bom\n", "- [ ] x - [ ] y\n", "- [ ] x\x0b- [ ] y\n", "- [ ] x\x85y\n", "- [ ] x\x1cy\n",
              "- [ ] x y\n", "- [ ] x\x0cy\n", "- [ ] x\ry\n", "- [ ] x\r\ny\n", "# TODO\n", "\n", "\r\n", "", "   \n"]
PROJS = ["p", "rsprov", "rs-prov", "copsdev", "copsdevderbent", "cops", "izmir", "İzmir", "ızmır", "IZMIR", "Işık", "ışık",
         "ΟΔΥΣΣΕΥΣ", "οδυσσευς", "ǅ", "k", "K", "ß", "SS", "٣", "3", "x2", "ab", "a_b", "ａｂ", "", "-", "ç", "Çağrı", "x²"]
for ln in EDGE_LINES:
    for proj in PROJS[:8] + ["izmir", "İzmir", "ΟΔΥΣΣΕΥΣ", "ab", "", "k", "ǅ", "٣"]:
        tagged(ln, proj)
    scan(ln, "p")
    scan(ln, "rsprov", "link")
    scan(ln, "rs-prov", "link", True)
    scan(ln + ln, "copsdevderbent", "samecwd")
    scan(ln, "p", skip_cila=True)
    oldest(ln)
    lines(ln)
for proj in PROJS:
    for ln in ("- [ ] (%s) x\n" % proj, "- [ ] (a, %s; b) x\n" % proj, "- [ ] (%s, a) x\n" % proj, "- [ ] (%s.x) x\n" % proj):
        tagged(ln, proj)
        scan(ln + "- [ ] baska\n", proj, "link")
        scan(ln, proj, "samecwd") if len(proj) > 1 else None
for text in ["# TODO\n5. [B] etiketli iş\n8. Tablo/grafik\n9. eski (YAPILDI)\n- SAHİPTE: parola\n",
             "# TODO\n- [x] bitti\n- Not satırı\n", "# TODO\n1. işe başla\n",
             "# TODO\n- [~] sürüyor\n2. [~] bu da\n- [~] SAHİPTE: x\n- [x] bitti\n",
             "# TODO\n1. [x] **bitti**\n4. [ ] **iş dört**\n5) [ ] iş beş\n+ [ ] artı\n12. bir not, kutu yok\n",
             "- [ ] a\n- [ ] b\n- [ ] c\n",
             "- [ ] a\n- [ ] b\n- [ ] c\n- [ ] (copsdevderbent, edge) x\n- [ ] (26 Kas, copsdev-derbent; kapı: cops) y\n"
             "- [x] (copsdevderbent) bitti\n- [ ] (cops, copsdevderbentx) başkası\n- [ ] (sahip cevabı, copsdevderbent) SAHİPTE z\n",
             "- [ ] (copsdevderbent) x\n", "- [ ] Fable cila: bölüm 3 (üslup)\n- [ ] Fable cila: özet\n",
             "- [ ] Fable cila: bölüm 3 (üslup)\n- [ ] Fable cila: özet\n- [ ] testi yaz\n",
             "- [ ] SAHİPTE a\n- [ ] Fable cila: x\n- [ ] ilk\n- [ ] (sahip) Fable cila\n", "- [ ] \n- [ ] ikinci\n",
             "- [ ] Fable cila\n- [ ] \n", "- [ ] \n- [ ] Fable cila\n"]:
    for proj in ("p", "copsdevderbent", "copsdev-derbent"):
        for kind in ("plain", "link", "samecwd"):
            for sc in (False, True):
                scan(text, proj, kind, sc)
    oldest(text)
    lines(text)
import test_steward_owner_todo as T1  # noqa: E402
for sc in (False, True):
    for proj in ("p", "copsdevderbent"):
        for kind in ("plain", "link"):
            scan(T1.TODO, proj, kind, sc)
oldest(T1.TODO)

# ── satır okuma: evrensel yeni satır ──
for t in ["", "a", "a\n", "a\nb", "a\r\nb\r\n", "a\rb\rc", "a\r\r\nb", "a\n\r b", "\r", "\r\n", "\n\n", "a\x0bb\x0cc\x1cd\x1de\x1ef\x85g h i",
          "a\r\n\r\nb", "a\r\rb", "x \n \r\x85", "\r\r\r", "\n\r\n\r"]:
    lines(t)

# ── _todo_owned_by_other ──
A, B, Cc = os.path.join(W, "a"), os.path.join(W, "b"), os.path.join(W, "c")
for proj, others, own, home in [
        ("p", [("p", A), ("q", B)], A, B),            # başka klasörde (link): doğru
        ("p", [("p", A), ("q", B)], A, A),            # kendi klasörü, başka proje başka klasörde: yanlış
        ("p", [("p", A), ("q", A)], A, A),            # aynı klasör, adlar ilgisiz: yanlış
        ("copsdevderbent", [("cops", A), ("copsdevderbent", A)], A, A),   # aynı klasör, uzantı: doğru
        ("cops", [("cops", A), ("copsdevderbent", A)], A, A),             # kısa ad, paylaşılan değil
        ("copsdev", [("cops", A), ("copsdevderbent", A)], A, A),          # ön ek: doğru
        ("cops", [("cops", A), ("cops", A)], A, A),                       # kendisi
        ("p", [("q", ""), ("r", B)], A, B),             # klasörü bilinmeyen atlanır
        ("p", [("q", "")], A, A), ("p", [], A, A), ("p", [("p", "")], A, B),
        ("p", [("q", B + "/../b")], A, B),              # realpath normalleştirir
        ("p", [("q", B + "/")], A, B), ("p", [("q", os.path.join(B, "x"))], A, B),
        ("çağrı", [("ç", A), ("çağrı", A)], A, A),    # Unicode ad uzunluk/ön ek
        ("ǅa", [("ǅ", A)], A, A), ("á", [("a", A)], A, A), ("ab", [("ab", A)], A, A), ("abc", [("ab", A), ("a", A)], A, A),
        ("abc", [("x", B), ("ab", A)], A, B), ("ab", [("abc", A)], A, A), ("", [("a", A)], A, A), ("a", [("", A)], A, A),
        ("a", [("", A)], A, B), ("a", [("b", Cc), ("c", B)], A, B), ("a", [("b", Cc), ("c", Cc)], A, B)]:
    r = own_case(proj, others, own, home)
    STATS["own:" + str(r)] += 1

# ── _open_work_gated_of ──
for real in (None, 0, 1, 5, -1):
    for all_ in (None, 0, 1, 3, 7, -2):
        for tbd in (None, 0, 1, 4, -1):
            gated(real, all_, tbd)

# ── _claim_check_of ──
NOTE = ("sıradaki: TODO.md 632 (roster'da olmayan projeye set -> her tick başarısız start, API'de reddet; "
        "history_size None handover sinyali); neden: STEWARD-NEXT sahipsiz iş")
CLOSED = ("- [x] (KAPANDI 22 Kas) **Küçükler:** roster'da olmayan projeye aktif faz `set` API'de de reddediliyor; "
          "`history_size` None için handover sinyali GEREKSİZ")
NOTE_WORDS = "sıradaki: roster'da olmayan projeye aktif faz set API'de reddet, history_size handover sinyali"
OPEN_OTHER = "- [ ] Panel kullanım sekmesinde İngilizce metinleri düzelt"
for notes in ["", " ", "\n\t", "serbest not", NOTE, NOTE_WORDS, NOTE_WORDS.upper(), NOTE_WORDS.replace("sıradaki", "next"),
              NOTE_WORDS.replace("sıradaki:", "Sıradaki iş :"), NOTE_WORDS + "\nPID 1234 koşu sürüyor",
              "koşu sürüyor, PID 1234", "pid: 55", "PID=7", "PID#99999999", "PID 1", "PID 123456789", "PID ٣٤٥",
              "PID 100 ve PID 200 ve PID 100", "kapıda bekliyor", "kapida bekliyor", "KAPIDA BEKLIYOR", "waiting at the gate",
              "waiting in the gate", "kapıda bekliyor, PID 4242", "kapıda\nbekliyor", "sıradaki: x\nkapıda bekliyor",
              "next\n: a b c d e f g", "next:", "next: x", "İSTANBUL kapıda bekliyor", "KAPIDA bekliyor PID 55 pid 66"]:
    for todo, done in [(None, None), ("", ""), (CLOSED, None), (CLOSED + "\n" + OPEN_OTHER, ""), (CLOSED.replace("[x]", "[ ]"), CLOSED),
                       (None, CLOSED.replace("- [x] ", "- ")), (OPEN_OTHER, CLOSED.replace("- [x] ", "- ")),
                       (CLOSED.replace("\n", "\r\n") + "\r\n", "")]:
        for alive, gate in [({}, None), ({"1234": False, "55": True, "66": False, "100": False, "200": None}, 0),
                            ({"1234": True}, 3), ({"99999999": False, "7": False}, None), ({}, 0)]:
            claim(notes, todo, done, alive, gate)

# ── rastgele ──
SEPS = ["", " ", "  ", "\t", "　", "\x1c", " ", "​"]
TAGS = ["", "", "", "(rs-prov, edge) ", "(26 Kas, copsdev; kapı: cops) ", "(cops) ", "(copsdevderbent) ", "(p) ", "(izmir) ",
        "(İzmir) ", "( ) ", "(,;) ", "(Σ) ", "(rsprov, copsdev) ", "(a;b) "]
BODIES = ["normal iş", "SAHİPTE: x", "(sahip) y", "DIŞ GİRDİ bekliyor", "sahip kararı bekliyor", "STEWARD-ASK z", "SAHİBE SORULDU",
          "sahibe bırak", "sahip cevabı bekliyor", "karar sahipte bekl", "Fable cila: b", "Fable cila SAHİPTE", "YAPILDI",
          "✅ bitti", "done", "DONE", "UNDONE", "TAMAM", "KAPANDI", "ÇÖZÜLDÜ", "çözüldü", "İŞ", "ışık", "x" * 80, "", "dış girdi",
          "DİŞ GİRDİ", "sahipte", "SAHIPTE", "sahıpte", "karar bekliyor"]
ENDS = ["\n"] * 10 + ["\r\n"] * 3 + ["\r", "\x0b", "\x0c", "\x1c", "\x1d", "\x1e", "\x85", " ", " ", ""]


def rnd_line(r):
    k = r.random()
    if k < 0.55:
        ln = "".join([r.choice(SEPS[:3]) if r.random() < 0.3 else "", r.choice(BULLETS[:8] if r.random() < 0.9 else BULLETS),
                      r.choice(SEPS) if r.random() < 0.4 else " ", r.choice(BOXES[:5] if r.random() < 0.85 else BOXES),
                      r.choice(SEPS) if r.random() < 0.5 else " ", r.choice(TAGS), r.choice(BODIES)])
    elif k < 0.75:
        ln = "".join([r.choice(BULLETS), r.choice(SEPS), r.choice(TAGS), r.choice(BODIES)])
    elif k < 0.85:
        ln = r.choice(["# TODO", "## Açık", "", "---", "Not: x", "  devam satırı"])
    else:
        ln = r.choice(BODIES)
    return ln + r.choice(ENDS)


def rnd_doc(r):
    return "".join(rnd_line(r) for _ in range(r.choice([0, 1, 2, 3, 5, 8, 12, 20, 40])))


r = random.Random(20261213)
for i in range(3000):
    text = rnd_doc(r)
    proj = r.choice(PROJS)
    kind = r.choice(["plain", "plain", "link", "samecwd", "samecwd_unrelated"])
    scan(text, proj, kind, r.random() < 0.4)
    if i % 3 == 0:
        oldest(text)
        oldest(text, proj, kind)
    if i % 5 == 0:
        lines(text)
for i in range(2000):
    tagged(rnd_line(r), r.choice(PROJS))
for i in range(300):
    names = ["p", "a", "ab", "abc", "ç", "çağrı", "", "x"]
    proj = r.choice(names)
    others = [(r.choice(names), r.choice([A, B, Cc, "", B + "/", A + "/../a"])) for _ in range(r.randint(0, 5))]
    own_case(proj, others, r.choice([A, B]), r.choice([A, B, Cc]))
WORDS = ["roster", "olmayan", "projeye", "aktif", "faz", "reddet", "history_size", "handover", "sinyali", "panel", "sekme"]
for i in range(1500):
    words = r.sample(WORDS, r.randint(3, 8))
    note = r.choice(["sıradaki:", "next:", "Next step:", "sıradaki iş:"]) + " " + " ".join(words)
    if r.random() < 0.3:
        note += r.choice(["; neden: x", ". reason: y", "\nPID %d çalışıyor" % r.choice([12, 345, 6789]), "\nkapıda bekliyor", " kapıda bekliyor"])
    if r.random() < 0.2:
        note = r.choice(["PID %d koşu sürüyor\n" % r.choice([12, 345]), "bilgi\n", ""]) + note
    todo = "\n".join(
        r.choice(["- [x] ", "- [ ] ", "- [~] ", "- ", "* [X] ", "1. [ ] "]) + " ".join(r.sample(WORDS, r.randint(1, 8)))
        for _ in range(r.randint(0, 5)))
    done = None if r.random() < 0.3 else "\n".join(
        r.choice(["- ", "- [x] ", "* ", "- [ ] ", "x ", "+ "]) + " ".join(r.sample(WORDS, r.randint(1, 8)))
        for _ in range(r.randint(0, 5)))
    alive = {str(p): r.choice([True, False, None]) for p in (12, 345, 6789)}
    claim(note, todo if r.random() < 0.9 else None, done, alive, r.choice([None, 0, 2]))

need = ["todoscan_consts", "tag:True", "tag:False", "lines:multi", "lines:cr", "lines:odd", "scan:shared_none", "scan:shared_some",
        "scan:fallback", "scan:plain_owner", "scan:plain_zero", "scan:cila_skipped", "oldest:empty", "oldest:some",
        "oldest:cila_only", "oldest:shared_some", "oldest:shared_none", "own:True", "own:False", "gate:real_none", "gate:real_pos", "gate:cila0", "gate:cila_tbd0",
        "gate:cila_ready", "claim:empty_notes", "claim:stale", "claim:pid_dead", "claim:gate0", "claim:pid_alive_no_msg",
        "claim:gate_called", "claim:none"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}")
assert set(OUT) == set(OWN), sorted(set(OUT) ^ set(OWN))

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for name in OWN:
    old = os.path.join(dst, PREFIX + name + ".jsonl.gz")
    if os.path.exists(old):
        os.remove(old)
for name, rows in sorted(OUT.items()):
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw, \
            gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in rows).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
