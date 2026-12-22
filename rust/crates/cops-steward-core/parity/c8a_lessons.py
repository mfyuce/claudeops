#!/usr/bin/env python3
"""C8a dilimi `lessons`: `py/claudeops/steward_lessons.py` saf işlevlerinin beklenen çıktıları GERÇEK Python'dan.

Girdiler burada yazılır: elle kenar durumları (boş girdi, eksik ve bozuk tipli state alanları, `STALE_HOURS` ve
`FAIL_MAX` eşikleri, imza/onay ayrıştırma kenarları, Unicode boşluk ve rakamlar), Python testlerinin
(`test_steward_lessons`) sahneleri, tohumlu rastgele sahneler ve GERÇEK `mark_sent`/`mark_failed`/`mark_done`/`resend` ile
state'i tick'ten tick'e taşıyan zincirler (yalıtılmış durum dizininde; saat `sl.time` yerine sabit). `read_lessons` için
dosyalar geçici köklere yazılır; vektörde bayt dizisi (yok/dizin = null) durur, Rust çağıranın yapacağı gibi
`from_utf8_lossy` ile okur. Çıktı `fixtures/c8a/steward_lessons.<işlev>.jsonl.gz` (satır biçimi `harness::Case`: args,
ret, now; Python istisnası `{"__error__": sınıf, "msg": ileti}`). Yalnız bu önekteki dosyalar silinip yeniden yazılır.
Ağ ve `~/.claude` yok (`env.isolate`); çıktı belirlenimli. Kullanım: `python3 -I parity/c8a_lessons.py`.
"""
import collections, dataclasses, glob, gzip, json, os, random, sys, tempfile, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
from claudeops import steward as sw, steward_lessons as sl  # noqa: E402

PREFIX = "steward_lessons."
NOW = 1_800_000_000.0
LIMIT = {"line_hash": 3000, "signature": 3000, "parse_ack": 2000, "duplicate_ids": 3000, "pending": 5000,
         "lesson_rows": 5000, "plan_lesson_deliveries": 6000}
OUT, SEEN, STATS = {}, set(), collections.Counter()
TMP = tempfile.mkdtemp(prefix="lessons-", dir=os.path.dirname(os.environ["CLAUDEOPS_DIR"]))   # env.isolate siler
CLOCK = [NOW]
sl.time = types.SimpleNamespace(time=lambda: CLOCK[0])     # `mark_sent` zaman damgası belirlenimli olsun
AUTO = sl.AUTO_TAG
H = "971b9269fa7f"


def enc(v):
    if dataclasses.is_dataclass(v):
        return {k: enc(x) for k, x in dataclasses.asdict(v).items()}
    if isinstance(v, dict):
        return {k: enc(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [enc(x) for x in v]
    if isinstance(v, (set, frozenset)):
        return sorted(enc(x) for x in v)
    return v


def add(name, args, fn):
    """`args`: Python parametre adlarıyla kayıt; `fn()` gerçek çağrı. Python istisnası da vektördür (Rust `Err`)."""
    before = json.loads(json.dumps(enc(args), allow_nan=False))
    try:
        ret = fn()
    except Exception as e:  # noqa: BLE001
        ret = {"__error__": type(e).__name__, "msg": str(e)}
    line = json.dumps({"args": before, "ret": enc(ret), "now": NOW}, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)
    return ret


# ── sarmalar: çağrı + vektör + dal sayımı ──
def tp(value):
    add("target_project", {"value": value}, lambda: sl.target_project(value))


def sig(line):
    add("signature", {"line": line}, lambda: sl.signature(line))
    add("line_hash", {"line": line}, lambda: sl.line_hash(line))


def dup(lessons):
    ret = add("duplicate_ids", {"lessons": lessons}, lambda: sl.duplicate_ids(lessons))
    STATS["dup:" + ("some" if ret else "none")] += 1


def read(files):
    """`files`: kök başına bayt (dosya içeriği), None (dosya yok) ya da "dir" (aynı adlı dizin: `open` OSError)."""
    roots = []
    for data in files:
        root = tempfile.mkdtemp(dir=TMP)
        path = os.path.join(root, sl.LESSONS_FILE)
        if isinstance(data, str):
            os.mkdir(path)
        elif data is not None:
            with open(path, "wb") as f:
                f.write(data)
        roots.append(root)
    args = {"files": [list(d) if isinstance(d, bytes) else None for d in files]}
    ret = add("read_lessons", args, lambda: sl.read_lessons(roots))
    STATS["read:" + ("some" if ret else "none")] += 1


def prune(text, keep=None):
    args = {"text": text} if keep is None else {"text": text, "keep": keep}
    ret = add("prune_lessons", args, lambda: sl.prune_lessons(text) if keep is None else sl.prune_lessons(text, keep=keep))
    STATS["prune:" + ("same" if ret == text else "cut")] += 1


def pend(lessons, state):
    ret = add("pending", {"lessons": lessons, "state": state}, lambda: sl.pending(lessons, state))
    if isinstance(ret, dict):
        STATS["pending:error"] += 1
        return
    STATS["pending:" + ("some" if ret else "empty")] += 1
    sent, dups, kept = set(state.get("lessons_sent") or []), sl.duplicate_ids(lessons), {h for h, _ in ret}
    STATS["pending:told_or_fail"] += sum(1 for h, _ in lessons if h not in kept and h not in sent and h not in dups)


def plan(views, lessons, state=None, project="cli", planned=(), projects=None, world=None, now=NOW):
    projects = PROJ if projects is None else projects
    state = {} if state is None else state
    planned = list(planned)
    args = {"views": views, "projects": projects, "lessons": lessons, "state": state, "now": now, "project": project,
            "planned": planned, "world": world}
    ret = add("plan_lesson_deliveries", args,
              lambda: sl.plan_lesson_deliveries(views, projects, lessons, state, now, project, planned, world))
    if isinstance(ret, dict):
        STATS["plan:error"] += 1
    elif ret[0]:
        STATS["plan:sent"] += 1
        STATS["plan:batch_full"] += len(ret[0][0].payload["hashes"]) == sl.BATCH_MAX
    else:
        STATS["plan:none"] += 1
    return ret


def msg(lines, lang=None, ids=None):
    args = {"lines": lines, "ids": ids}
    if lang is not None:
        args["lang"] = lang
    add("build_lesson_message", args,
        lambda: sl.build_lesson_message(lines, ids=ids) if lang is None else sl.build_lesson_message(lines, lang, ids=ids))


def ack(text):
    ret = add("parse_ack", {"text": text}, lambda: sl.parse_ack(text))
    STATS["ack:" + ("ok" if ret else "none")] += 1


def rows(lessons, states, now=NOW):
    ret = add("lesson_rows", {"lessons": lessons, "states": states, "now": now}, lambda: sl.lesson_rows(lessons, states, now))
    if isinstance(ret, dict):
        STATS["rows:error"] += 1
        return
    for r in ret:
        STATS["row:" + r["status"]] += 1
        STATS["row:dup"] += r["status"] == "done" and r["ack"] == "duplicate" and r["ack_at"] is None


P = sw.Project
PROJ = {"cli": P(name="cli")}


def L(*xs):
    return [(sl.line_hash(AUTO + x), AUTO + x) for x in xs]


def lesson(ln):
    return (sl.line_hash(ln), ln)


def view(name="cli", **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0, last_activity=NOW - 600)
    base.update(kw)
    return sw.SessionView(name=name, **base)


def err_line(project, secs, model="qwen3.8-flash-next", ts="2026-12-05 21:50"):
    return lesson(f"- [otomatik] {ts} proje={project} model={model} durum=error hata=The model gave no answer within {secs} s "
                  f"after the wall-clock budget (2100 s, --max-wall-secs) ran out: ucli bu model/proje çiftinde review'u bitiremedi.")


def dl(ts, err="zaman aşımı", model="glm-5.3"):
    return lesson(f"{AUTO}{ts} proje=ncs model={model} durum=error hata={err}: ucli bitiremedi")


add("consts", {}, lambda: {
    "LESSONS_FILE": sl.LESSONS_FILE, "AUTO_TAG": sl.AUTO_TAG, "SENT_MAX": sl.SENT_MAX, "BATCH_MAX": sl.BATCH_MAX,
    "FAIL_MAX": sl.FAIL_MAX, "LINE_CHARS": sl.LINE_CHARS, "FILE_MAX": sl.FILE_MAX, "ACK_STATUSES": list(sl.ACK_STATUSES),
    "DONE_MAX": sl.DONE_MAX, "STALE_HOURS": sl.STALE_HOURS, "_SIG_TS_RE": sl._SIG_TS_RE.pattern,
    "_SIG_PROJECT_RE": sl._SIG_PROJECT_RE.pattern})

# ── target_project ──
for value in (None, "", " ", "off", "Off", "OFF", " none ", "None", "-", " - ", "kapalı", "KAPALI", "Kapalı", "KAPALİ", "kapali",
              "cli", " cli ", "\tcli\n", "\u3000cli\u3000", "\x1ccli\x1f", "c l i", "İ", "offf", "--", 0, 1, 5, -1, 1.5, 0.0,
              1e20, True, False, [], [1, 2], ["x", None], {}, {"a": 1}, {"k": "off"}, "\u00a0off\u00a0", "OfF\n"):
    tp(value)

# ── signature / line_hash ──
SIG = ["", "   ", "a", " a  b\tc ", AUTO + "x", AUTO, AUTO.strip(), AUTO + "  x  y ",
       "- [otomatik] 2026-11-08 10:00 proje=ncs model=glm-5.3 durum=error hata=zaman aşımı",
       "- [otomatik] 2026-11-08 10:00:59 proje=ncs model=glm-5.3 durum=error hata=zaman aşımı 305 s",
       "- [otomatik] 2026-11-08T10:00 proje=ncs model=glm-5.3 hata=1 2 33",
       "- [otomatik]   2026-11-08 10:00   proje=x   model=y  hata=7",
       "- [otomatik] 2026-11-08 10:00proje=x model=y", "- [otomatik] 2026-11-08 10:00:5 proje=x",
       "2026-11-08 10:00 proje=x model=y hata=3", "2026-11-08 10:00 x", "2026-11-08 10:00", "proje=x model=y hata=4",
       "proje= model=y", "proje=x", "proje=x  ", "model=y hata=", "hata=5", " hata=5", "a hata=b hata=7 12", "a hata=٣٤ s ١٢",
       "a hata=１２ s", "a hata=²³ s", "a hata=0x1F 3.14 -2", "- [otomatik] ٢٠٢٦-١١-٠٨ ١٠:٠٠ proje=x model=y hata=5",
       "- [otomatik]\u00a02026-11-08 10:00\u2003proje=a\u3000model=b hata=9", "- [otomatik]\x1c2026-11-08 10:00\x1fproje=a\x1dmodel=b",
       "- [OTOMATIK] 2026-11-08 10:00 proje=a model=b", "- [otomatik] 2026-1-08 10:00 proje=a",
       "- [otomatik] 2026-11-08 10:00 2026-11-08 10:00 proje=a", "- [otomatik] 2026-11-08 10:00 proje=a proje=b model=c",
       "- [otomatik] 2026-11-08 10:00 proje=a\nmodel=b hata=1\n2", "x hata=1\u20282", "ç ğ ı İ hata=10 ş",
       "-  [otomatik] 2026-11-08 10:00 proje=a", "- [otomatik]2026-11-08 10:00 proje=a", "\t- [otomatik] 2026-11-08 10:00 proje=a\t"]
for ln in SIG:
    sig(ln)
for project, secs, model, ts in (("vrk", 305, "qwen3.8-flash-next", "2026-12-05 21:50"), ("sesim", 558, "qwen3.8-flash-next", "2026-12-05 21:54"),
                                 ("vrk", 305, "qwen3.9-flash-next", "2026-12-05 21:50")):
    sig(err_line(project, secs, model, ts)[1])

# ── duplicate_ids: test_steward_lessons.DuplicateSignature / SameCauseSignature sahneleri + kenarlar ──
A, B, C = dl("2026-11-08 10:00"), dl("2026-11-08 11:30"), dl("2026-11-08 12:00", model="baska")
dup([A, B, C])
dup([err_line("vrk", 305), err_line("sesim", 558, ts="2026-12-05 21:54")])
dup([err_line("vrk", 305), err_line("vrk", 305, model="qwen3.9-flash-next")])
dup([])
dup([A])
dup([A, A])
dup([B, A, C, B])
dup([("h1", AUTO + "x"), ("h2", AUTO + " x"), ("h3", "x")])

# ── read_lessons: test_steward_lessons.Read + kenarlar ──
read([("- 2026-10-24 elle yazılmış not\n" + AUTO + "a\n" + AUTO + "b\n" + AUTO + "a\nbaşlıksız satır\n").encode(), None])
read([])
read([None, "dir"])
read([b""])
read([(AUTO + "a\r\n" + AUTO + "b\r" + AUTO + "c\n").encode()])
read([(AUTO + "a\u2028" + AUTO + "b\x1c" + AUTO + "c\x85" + AUTO + "d").encode()])
read([("   " + AUTO + "x  \n\t" + AUTO + "y\n" + AUTO + "\n" + AUTO.strip() + "z\n\ufeff" + AUTO + "bom\n").encode()])
read([b"- [otomatik] a\xff\xfeb\n- [otomatik] \xe2\x82\n- [otomatik] \xed\xa0\x80x\n- [otomatik] \xf0\x80q\n- [otomatik] son\xe2"])
read([(AUTO + "a  b\n").encode(), (AUTO + "a b\n" + AUTO + "c\n").encode(), "dir", (AUTO + "c\n").encode()])
read([(AUTO + "ç ğ\n").encode("utf-8"), (AUTO + "x\r\r\n" + AUTO + "y").encode()])

# ── prune_lessons: test_steward_lessons.Prune + kenarlar ──
TEXT = "# başlık\n" + AUTO + "1\n- elle not\n" + AUTO + "2\n" + AUTO + "3\n"
for keep in (None, -1, 0, 1, 2, 3, 5, 200):
    prune(TEXT, keep)
prune("".join(AUTO + "eski%d\n" % i for i in range(sl.FILE_MAX + 20)))
prune("".join(AUTO + "eski%d\n" % i for i in range(sl.FILE_MAX)))
for keep in (None, 1, 2):
    prune("")
    prune("# yalnız başlık\n- elle", keep)
    prune(AUTO + "1\r\n" + AUTO + "2\r" + AUTO + "3\u2028" + AUTO + "4", keep)
    prune(" " + AUTO + "girintili\n" + AUTO + "a\n" + AUTO + "b", keep)
    prune(AUTO + "1\x1c" + AUTO + "2\x85x\n\n" + AUTO + "3\n", keep)

# ── pending ──
pend([A, B, C], {})
pend([err_line("vrk", 305), err_line("sesim", 558)], {"lessons_sent": [err_line("sesim", 558)[0]]})
LS = L("a", "b")
pend(LS, {"lessons_sent": [LS[0][0]]})
pend(LS, {"lessons_sent": [LS[0][0]], "lessons_fail": {LS[1][0]: sl.FAIL_MAX}})
pend([], {})
pend([], {"lessons_sent": 5})
for bad in (5, True, 1.5, "abc", [[1]], [{}], [1, None, 2.5], {"x": 1}, [], None, "", 0, {LS[0][0]: 1}, [LS[0][0], 7]):
    pend(LS, {"lessons_sent": bad})
for bad in (5, "ab", [1], True, 1.5, [], None, "", 0):
    pend(LS, {"lessons_fail": bad})
    pend(LS, {"lessons_fail": bad, "lessons_sent": [h for h, _ in LS]})       # okunmayan bozuk sayaç hata vermez
for n in ("abc", 4.9, 5.0, 4, 5, 6, -1, "5", " 4 ", "1_0", "٥", True, None, [1], 0, "", "4.0", {"a": 1}):
    pend(LS, {"lessons_fail": {LS[0][0]: n}})
pend([("a", AUTO + "x"), ("abc", AUTO + "y")], {"lessons_sent": "abc"})
pend([("a", AUTO + "x"), ("b", AUTO + "y")], {"lessons_sent": {"a": 0}})

# ── plan_lesson_deliveries: test_steward_lessons.Plan sahneleri + kenarlar ──
L8 = L(*[f"d{i}" for i in range(8)])
plan([view()], L8)
X = L("x")
for v in (view(busy=True), view(subagent_active=True), view(subagent_unknown=True), view(running=False), view(busy=None)):
    plan([v], X)
plan([], X)
plan([view()], X, project="")
plan([view()], X, project="baska")
plan([view()], X, planned=[sw.Action("directive", "cli", "x", {})])
plan([view()], X, planned=[sw.Action("directive", "baska", "x", {})])
plan([view()], LS, {"lessons_sent": [LS[0][0]]})
plan([view()], LS, {"lessons_sent": [LS[0][0]], "lessons_fail": {LS[1][0]: sl.FAIL_MAX}})
plan([view()], [])
for k in (4, 5, 6):
    plan([view()], L8[:k])
plan([view()], X, projects={"cli": P(name="cli", only_task=True)})
plan([view()], X, projects={})
plan([view("cli-2")], X)
plan([view("cli-2", blueprint="cli")], X)
plan([view("cli-b", blueprint="cli"), view("zz", blueprint="cli"), view("cli-a", blueprint="cli"), view("cli")], X)
plan([view("zz", blueprint="cli", running=False), view("cli-a", blueprint="cli"), view("cli-b", blueprint="cli", busy=True)], X)
plan([view("cli", busy=True), view("ab", blueprint="cli")], X)
for bad in (5, "x", "ab", [1], None, {}, {"cli": 1}, {"baska": "y"}, 0, "", [], True):
    plan([view()], X, {"last_directive_at": bad})
    plan([], X, {"last_directive_at": bad})
for bad in (5, [[1]], {"x": 1}, "abc"):
    plan([view()], X, {"lessons_sent": bad})
plan([view()], X, {"lessons_fail": "ab"})
plan([view()], X, {"lessons_fail": "ab", "lessons_sent": [X[0][0]]})
plan([view()], [A, B, C], {"other": [1, 2]})
for world in (sw.World(), sw.World(owners={"cli": "default"}), sw.World(sid="iso", owners={"cli": "default"}),
              sw.World(owners={"cli": "default"}, conflicts=frozenset({"cli"})), sw.World(owners={"cli": "default"}, owned={"cli": "cli-2"}),
              sw.World(owners={"cli": "default"}, owned={"cli": "cli"}), sw.World(owners={"cli": "default"}, brains={"cli": "default"}),
              sw.World(owners={"cli": "default"}, services={"cli": {"match": "exact"}})):
    for v in (view(), view("cli-2", blueprint="cli"), view("cli-2")):
        plan([v], X, world=world)
    plan([view()], X, projects={"cli": P(name="cli", only_task=True)}, world=world)

# ── build_lesson_message ──
for lines in ([], [AUTO + "a"], [AUTO + "a", AUTO + "b"], ["x" * 800], ["ç" * 701 + "z"], ["", "satır\niç"], [AUTO + "a"] * 3):
    for lang in (None, "tr", "en", "EN", "", "de"):
        for ids in (None, [], [H], ["a", "b"], ["a", "b", "c"]):
            msg(lines, lang, ids)

# ── parse_ack: test_steward_lessons.Ack + kenarlar ──
for text in ("", " ", "`", "``", H, f"{H} todo not burada", f"[{H.upper()}] fixed", "xyz todo", f"{H} belki", f"{H[:-1]} todo",
             f"`{H} todo`", f"[{H}] `fixed`, not", f"{H} TODO.", f"{H.upper()} no-action  çok   boşluklu not  ",
             f"{H} duplicate " + "x" * 400, f"  {H}\ttbd\tnot\t", f"{H[:-1]}g todo", f"{H}f todo", f"[[{H}]] todo", f"{H} todo,",
             f"{H} ,todo", f"{H} fixed: düzelttim", f"\u3000{H}\u3000fixed\u3000not\u3000", f"{H} done", f"{H}\u2028todo",
             "١٢٣٤٥٦٧٨٩٠ab todo", "ＡＢＣＤＥＦ123456 todo", f"{H} todo not`", f"{H} todo `not`", f"`[{H}]` `tbd` ``not``",
             f"{H} no-action", f"{H} No-Action. gerekçe", f"{H} tbd " + "ç" * 305, f"{H}  todo", f"{H} todo\x1cnot", f"{H} t odo",
             f"{H} :todo:", f"{H} `todo`;", f"[{H} todo", f"{H}] todo", f"{H} todo \n çok satır\n", f"{H} \u0130todo", f"{H} fıxed",
             "KKKKKKKKKKKK todo", "\u212a" * 12 + " todo", "abcdefabcdef duplicate", "ABCDEFABCDEF\tfixed\t\tnot", f"{H} todo   ",
             f"{H} todo  \u00a0 not \u00a0", f"{H}\x1ftodo\x1fnot", f"{H} todo " + "a" * 299 + " b"):
    ack(text)

# ── lesson_rows: test_steward_lessons.DuplicateSignature / AckState sahneleri + kenarlar ──
rows([A, B, C], [{}])
H1, H2 = lesson(AUTO + "bir"), lesson(AUTO + "iki")
rows([H1, H2], [{"lessons_sent": [H1[0]], "lessons_sent_at": {H1[0]: NOW}, "lessons_fail": {},
                 "lessons_done": {H1[0]: {"at": NOW, "status": "todo", "note": "TODO'ya yazdım", "session": "cli"}}}])
XL = lesson(AUTO + "x")
rows([XL], [{"lessons_sent": [XL[0]], "lessons_sent_at": {XL[0]: NOW - 25 * 3600}}])
rows([XL], [{"lessons_fail": {XL[0]: sl.FAIL_MAX}}])
rows([], [])
rows([XL], [])
for sig in ({"eski": sl.signature(XL[1])}, {"eski": "baska"}, {}, None):      # budanmış satırın saklanan imzası
    pend([XL, H1], {"lessons_sent": ["eski"], "lessons_sent_sig": sig})
    rows([XL, H1], [{"lessons_sent": ["eski"], "lessons_sent_sig": sig}])
rows([XL, ("raw", "elle satır")], [{}])
for at in (NOW - 24 * 3600, NOW - 24 * 3600 - 0.5, NOW - 24 * 3600 + 0.5, NOW + 10, 0, None, "", "abc", "nan", "inf", "-inf", "1e3", " 12 ",
           "1_000", [1], True, False, str(NOW - 30 * 3600), {"a": 1}):
    rows([XL], [{"lessons_sent": [XL[0]], "lessons_sent_at": {XL[0]: at}}])
    rows([XL], [{"lessons_sent_at": {XL[0]: at}}])                                # gönderilmemiş: zaman okunmaz
for bad in (5, True, [[1]], "abc", {"x": 1}, [XL[0], None]):
    rows([XL], [{"lessons_sent": bad}])
for bad in (5, "ab", [1, 2], True, 1.5, [], 0):
    for key in ("lessons_sent_at", "lessons_fail", "lessons_done"):
        rows([XL], [{key: bad}])
for n in ("abc", [1], None, "3", 7.9, 4, 5, True, "", "٥"):
    rows([XL], [{"lessons_fail": {XL[0]: n}}])
rows([XL], [{"lessons_fail": {XL[0]: 2}}, {"lessons_fail": {XL[0]: 6}}, {"lessons_fail": {XL[0]: 3}}])
rows([XL], [{"lessons_fail": {XL[0]: 6}}, {"lessons_sent": [XL[0]]}])
for d in ("x", [1], 0, "", {}, {"status": None}, {"note": "n"}, True, 5, None, {"status": "fixed", "at": "dün", "session": 5},
          {"status": "todo", "note": "n", "at": NOW, "session": "cli", "fazla": 1}):
    rows([XL], [{"lessons_done": {XL[0]: d}}])
    rows([XL], [{"lessons_done": {XL[0]: d}, "lessons_sent": [XL[0]], "lessons_sent_at": {XL[0]: NOW - 30 * 3600}}])
    rows([A, B], [{"lessons_done": {B[0]: d}}])
rows([A, B], [{"lessons_sent": [B[0]]}])
rows([A, B, C], [{"lessons_sent": [A[0]]}, {"lessons_sent_at": {A[0]: NOW - 90000}}, {"lessons_done": {C[0]: {"status": "tbd"}}}])
rows([A, B], [{"lessons_done": {A[0]: {"status": "todo"}}}, {"lessons_done": {A[0]: {"status": "fixed"}}}])

# ── tohumlu rastgele sahneler ──
MODELS = ["glm-5.3", "qwen3.8-flash-next", "qwen3.9-flash-next", "sonnet-5"]
PROJS = ["ncs", "vrk", "sesim", "cli"]
ERRS = ["zaman aşımı", "The model gave no answer within {n} s", "bütçe {n} token aşıldı", "HTTP {n}", "boş yanıt"]
STAMPS = ["2026-11-08 10:00", "2026-11-08T10:00:59", "2026-12-05 21:54", ""]
VNAMES = ["cli", "cli-2", "zz", "baska", "degnekci", "cli-10"]
PNAMES = ["cli", "baska", "zz"]


def rnd_line(r):
    ts = r.choice(STAMPS)
    head = AUTO if r.random() < 0.9 else r.choice(["", "- "])
    err = r.choice(ERRS).replace("{n}", str(r.choice([5, 305, 558, 2100])))
    return (f"{head}{ts + ' ' if ts else ''}proje={r.choice(PROJS)} model={r.choice(MODELS)} "
            f"durum={r.choice(['error', 'timeout'])} hata={err}")


def rnd_lessons(r):
    out = []
    for _ in range(r.choice([0, 1, 1, 2, 3, 4, 6, 8])):
        ln = rnd_line(r)
        h = r.choice(out)[0] if out and r.random() < 0.04 else sl.line_hash(ln)
        out.append((h, ln))
    return out


def rnd_state(r, hashes):
    st = {}
    pick = lambda p: [h for h in hashes if r.random() < p]  # noqa: E731
    if r.random() < 0.6:
        st["lessons_sent"] = pick(0.3) + (["eski"] if r.random() < 0.2 else [])
    if r.random() < 0.4:
        st["lessons_fail"] = {h: r.choice([1, 4, 5, 6, "5", 0, None, 4.9]) for h in pick(0.3)}
    if r.random() < 0.4:
        st["lessons_sent_at"] = {h: r.choice([NOW - 3600, NOW - 25 * 3600, NOW - 24 * 3600, 0, None, "12"]) for h in pick(0.4)}
    if r.random() < 0.3:
        st["lessons_done"] = {h: r.choice([{"at": NOW, "status": "todo", "note": "n", "session": "cli"}, {"status": "fixed"}, {}, None, 0])
                              for h in pick(0.3)}
    if r.random() < 0.3:
        st["last_directive_at"] = {r.choice(["cli", "x"]): NOW - 10}
    if r.random() < 0.04:
        st[r.choice(["lessons_sent", "lessons_fail", "lessons_sent_at", "lessons_done", "last_directive_at"])] = \
            r.choice([5, "ab", [1, 2], True, 1.5])
    if hashes and r.random() < 0.02:
        st["lessons_fail"] = {r.choice(hashes): r.choice(["abc", [1]])}
    return st


def rnd_view(r):
    return sw.SessionView(name=r.choice(VNAMES), running=r.random() < 0.9, cwd="/w", cli=r.choice(["claude"] * 5 + ["ucli"]),
                          busy=r.choice([False] * 6 + [True, None]), tmux=True, started_at=1.0, last_activity=NOW - 600,
                          subagent_active=r.random() < 0.08, subagent_unknown=r.random() < 0.08,
                          blueprint=r.choice([None] * 4 + ["", "cli", "baska"]))


def rnd_projects(r):
    return {n: P(name=n, only_task=r.random() < 0.1, phase=r.choice(["planned", "paused"])) for n in PNAMES if r.random() < 0.85}


def rnd_world(r):
    if r.random() < 0.6:
        return None
    sid = r.choice(["default", "iso"])
    other = "iso" if sid == "default" else "default"
    return sw.World(sid=sid, owners={n: r.choice([sid, sid, sid, other, ""]) for n in PNAMES if r.random() < 0.9},
                    conflicts=frozenset(n for n in ("cli", "zz") if r.random() < 0.08), brains={"degnekci": sid},
                    owned={n: r.choice(["", n, n + "-2"]) for n in ("cli",) if r.random() < 0.2})


r = random.Random(171_717)
for _ in range(2500):
    lessons = rnd_lessons(r)
    hashes = [h for h, _ in lessons]
    state = rnd_state(r, hashes)
    pend(lessons, state)
    dup(lessons)
    rows(lessons, [state] + [rnd_state(r, hashes) for _ in range(r.choice([0, 0, 1, 2]))], NOW + r.choice([0, 3600, 86400]))
    planned = [] if r.random() < 0.85 else [sw.Action("directive", r.choice(VNAMES))]
    plan([rnd_view(r) for _ in range(r.choice([0, 1, 1, 2, 3]))], lessons, state, r.choice(["cli", "cli", "cli", "", "baska", "yok"]),
         planned, rnd_projects(r), rnd_world(r))
    for _, ln in lessons[:2]:
        sig(ln)
for _ in range(500):
    h = "".join(r.choice("0123456789abcdefABCDEFgx") for _ in range(r.choice([11, 12, 12, 12, 13])))
    sep = lambda: r.choice([" ", "  ", "\t", "\u3000", "\x1c"])  # noqa: E731
    text = r.choice(["", "`", "["]) + h + r.choice(["", "]", "`"]) + sep() + r.choice(list(sl.ACK_STATUSES) + ["TODO", "fixed,", "`tbd`", "x"]) \
        + r.choice(["", sep() + "not " + "ç" * r.choice([1, 300, 310])])
    ack(text)


# ── zincirler: GERÇEK mark_* ile state tick'ten tick'e taşınır (yalıtılmış durum dizini) ──
def chain(seed, steps=8):
    cr = random.Random(seed)
    paths = sw.paths_for("default")
    sw.save_state({}, paths)
    lessons = [lesson(rnd_line(cr)) for _ in range(cr.choice([3, 6, 9]))]
    fail_p = cr.choice([0.0, 0.3, 1.0])
    for i in range(steps):
        now = NOW + i * 3600 * cr.choice([1, 13])
        CLOCK[0] = now
        st = sw.load_state(paths)
        ret = plan([view(busy=cr.random() < 0.2)], lessons, st, now=now)
        rows(lessons, [st], now)
        pend(lessons, st)
        if isinstance(ret, dict) or not ret[0]:
            continue
        sw.save_state(ret[1], paths)
        hashes = ret[0][0].payload["hashes"]
        if cr.random() < fail_p:
            sl.mark_failed(hashes, paths)
        else:
            sl.mark_sent(hashes, paths)
        if cr.random() < 0.4:
            sl.mark_done(cr.choice(hashes), cr.choice(sl.ACK_STATUSES), "not", "cli", now, paths)
        if cr.random() < 0.1:
            sl.resend(hashes[0], paths)
    CLOCK[0] = NOW


for seed in range(40):
    chain(seed)

need = ["dup:some", "dup:none", "read:some", "read:none", "prune:same", "prune:cut", "pending:error", "pending:some",
        "pending:empty", "pending:told_or_fail", "plan:error", "plan:sent", "plan:none", "plan:batch_full", "ack:ok", "ack:none",
        "rows:error", "row:pending", "row:sent", "row:stale", "row:failed", "row:done", "row:dup"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}")

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for old in glob.glob(os.path.join(dst, PREFIX + "*.jsonl.gz")):
    os.remove(old)
for name, lines in sorted(OUT.items()):
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in lines).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
