#!/usr/bin/env python3
"""C8a dilimi `advance`: `py/claudeops/steward_advance.py` saf işlevlerinin beklenen çıktıları GERÇEK Python'dan.

Girdiler burada yazılır: elle kenar durumları (boş girdi, eksik anahtar, bozuk tipli `advance_sent`/kayıt/sayaç/zaman,
`RESEND_SECONDS` ve `SEND_MAX` eşikleri, gizli desen kenarları: Türkçe I, sözcük sınırı, birleşen işaret), Python testlerinin
(`test_steward_advance`) sahneleri, geçici köklere yazılmış GERÇEK TODO dosyalarıyla `candidates` (gerçek `todo_status`:
dış klasör, symlink kaçışı, büyük dosya, dizin, geçersiz UTF-8), tohumlu rastgele sahneler ve GERÇEK `mark_sent` ile
state'i tick'ten tick'e taşıyan zincirler (yalıtılmış durum dizininde). Geri çağrıların (`cwd_of`, `remote_of`,
`remote_todo_of`, modül içi `todo_status`) yapılan GERÇEK çağrıları `callbacks` altında `[[argümanlar], sonuç]` olarak
kaydedilir. Geçici kökün yolu vektörlerde `/c8a-advance` olur (çıktı belirlenimli). Çıktı
`fixtures/c8a/steward_advance.<işlev>.jsonl.gz` (satır biçimi `harness::Case`; Python istisnası `{"__error__": sınıf,
"msg": ileti}`). Yalnız bu önekteki dosyalar silinip yeniden yazılır. Ağ ve `~/.claude` yok (`env.isolate`).
Kullanım: `python3 -I parity/c8a_advance.py`.
"""
import collections, dataclasses, glob, gzip, json, os, random, re, sys, tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
from claudeops import steward as sw, steward_advance as sa  # noqa: E402

PREFIX = "steward_advance."
NOW = 1_800_000_000.0
LIMIT = {"candidates": 4000, "plan_advance_deliveries": 6000, "build_advance_message": 3000, "is_sensitive": 3000,
         "body_sensitive": 2000, "todo_status_text": 1500}
OUT, SEEN, STATS = {}, set(), collections.Counter()
TMP_RAW = tempfile.mkdtemp(prefix="advance-", dir=os.path.dirname(os.environ["CLAUDEOPS_DIR"]))   # env.isolate siler
TMP = os.path.realpath(TMP_RAW)
FIXED = "/c8a-advance"
REAL_TODO_STATUS = sa.todo_status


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


def add(name, args, fn, cbs=None):
    """`args`: Python parametre adlarıyla kayıt; `fn(live)` gerçek çağrı. `cbs` {ad: işlev ya da None}: verilen her geri
    çağrının yapılan çağrıları kaydedilir (verilmeyen = Rust'ta `None`). Python istisnası da vektördür (Rust `Err`)."""
    before = json.loads(json.dumps(enc(args), allow_nan=False))
    live, logs = {}, {}
    for p, f in (cbs or {}).items():
        if f is None:
            live[p] = None
            continue
        log = logs.setdefault(p, [])

        def call(*a, f=f, log=log):
            r = f(*a)
            log.append([list(a), r])
            return r
        live[p] = call
    try:
        ret = fn(live)
    except Exception as e:  # noqa: BLE001
        ret = {"__error__": type(e).__name__, "msg": str(e)}
    rec = {"args": before, "ret": enc(ret), "now": NOW}
    if logs:
        rec["callbacks"] = logs
    line = json.dumps(rec, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    for root in sorted({TMP, TMP_RAW}, key=len, reverse=True):
        line = line.replace(root, FIXED)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)
    return ret


# ── sarmalar: çağrı + vektör + dal sayımı ──
def sens(rec, body=None):
    args = {"rec": rec} if body is None else {"rec": rec, "body": body}
    ret = add("is_sensitive", args, lambda _: sa.is_sensitive(rec) if body is None else sa.is_sensitive(rec, body=body))
    STATS["sens:" + str(ret)] += 1
    ret = add("body_sensitive", {"rec": rec}, lambda _: sa.body_sensitive(rec))
    STATS["body_sens:" + str(ret)] += 1


def tst(text, fid):
    ret = add("todo_status_text", {"text": text, "fid": fid}, lambda _: sa.todo_status_text(text, fid))
    STATS["todo:" + ret] += 1


def cand(data, cwd=None, remote=None, rtodo=None):
    """`cwd` {proje: klasör}; `remote` {proje: host} ya da None (geri çağrı yok); `rtodo` {proje: {kimlik: durum}} ya da None."""
    cwd = cwd or {}
    cbs = {"cwd_of": lambda p: cwd.get(p, ""),
           "remote_of": None if remote is None else (lambda p: remote.get(p)),
           "remote_todo_of": None if rtodo is None else (lambda p, f: (rtodo.get(p) or {}).get(f)),
           "todo_status": REAL_TODO_STATUS}

    def run(live):
        sa.todo_status = live["todo_status"]
        try:
            return sa.candidates(data, live["cwd_of"], live["remote_of"], live["remote_todo_of"])
        finally:
            sa.todo_status = REAL_TODO_STATUS
    ret = add("candidates", {"findings_by_sid": data}, run, cbs)
    for r in ret:
        if r.get("remote"):
            STATS["cand:remote:" + (r.get("remote_state") or ("done" if r["todo"] == "done" else "plain"))] += 1
            STATS["cand:body_omitted"] += r["body_omitted"]
        else:
            STATS["cand:local:" + r["todo"]] += 1
    STATS["cand:held"] += sum(1 for d in data if isinstance(d, dict) for k, x in d.items()
                              if isinstance(x, dict) and x.get("state") in ("approved", "exported") and sa.is_sensitive(x))
    return ret


def plan(views, cands, state=None, planned=(), projects=None, world=None, limit=1, now=NOW):
    projects = PROJ if projects is None else projects
    state = {} if state is None else state
    planned = list(planned)
    args = {"views": views, "projects": projects, "cands": cands, "state": state, "now": now, "planned": planned,
            "world": world, "limit": limit}
    ret = add("plan_advance_deliveries", args,
              lambda _: sa.plan_advance_deliveries(views, projects, cands, state, now, planned, world, limit))
    if isinstance(ret, dict):
        STATS["plan:error"] += 1
    elif ret[0]:
        STATS["plan:sent"] += 1
        STATS["plan:multi"] += len(ret[0]) > 1
        STATS["plan:batch_full"] += any(len(a.payload["rows"]) == sa.BATCH_MAX for a in ret[0])
        STATS["plan:remote"] += any(r.get("remote") for a in ret[0] for r in a.payload["rows"])
    else:
        STATS["plan:none"] += 1
    return ret


def msg(rows, lang=None):
    args = {"rows": rows} if lang is None else {"rows": rows, "lang": lang}
    ret = add("build_advance_message", args,
              lambda _: sa.build_advance_message(rows) if lang is None else sa.build_advance_message(rows, lang))
    if isinstance(ret, dict):
        STATS["msg:error"] += 1
    else:
        STATS["msg:" + ("remote" if ("NOT in your TODO" in ret or "henüz TODO'nda YOK" in ret) else "local")] += 1


P = sw.Project
PROJ = {"cli": P(name="cli")}


def view(name="cli", **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0, last_activity=NOW - 600)
    base.update(kw)
    return sw.SessionView(name=name, **base)


def cd(fid="p:a:R-1", project="cli", sev="P2", todo="open", **kw):
    return dict({"id": fid, "project": project, "severity": sev, "where": "a.py:1", "title": "t", "todo": todo}, **kw)


def write(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data.encode() if isinstance(data, str) else data)
    return path


add("consts", {}, lambda _: {
    "BATCH_MAX": sa.BATCH_MAX, "RESEND_SECONDS": sa.RESEND_SECONDS, "SEND_MAX": sa.SEND_MAX,
    "SEND_MAX_REMOTE": sa.SEND_MAX_REMOTE, "BODY_MAX": sa.BODY_MAX, "SENT_KEEP": sa.SENT_KEEP,
    "TODO_MAX_BYTES": sa.TODO_MAX_BYTES, "_SEV": dict(sa._SEV), "_SENSITIVE_RE": sa._SENSITIVE_RE.pattern,
    "_SENSITIVE_RE.ignorecase": bool(sa._SENSITIVE_RE.flags & re.IGNORECASE)})

# ── is_sensitive / body_sensitive ──
SENS = ["", "temiz", "parola", "PAROLA", "Parolası", "şifre", "ŞİFRE", "ŞIFRE", "şıfre", "SİFRE", "sifre", "password",
        "PassWord", "passwd", "credentials", "CREDENTİAL", "credentıal", "secret", "SECRETS", "ſecret", "api key", "api-key",
        "api_key", "apikey", "API KEY", "apİ key", "api  key", "api\tkey", "api\u212aey", "dsn", "DSN", "dſn", "x dsn y",
        "xdsn", "dsnx", "dsn_x", "_dsn", "dsn1", "1dsn", "dsnç", "a.dsn.b", "ödsn", "dsn\u0301", "(dsn)", "dsn\u00a0",
        "gizli değer", "GİZLİ DEĞER", "gizli anahtar", "Gizli Anahtar", "gizli  değer", "gizli\u00a0değer", "gizli degeri",
        "gizlideğer", "gizli değerler", "Arapça anahtar kelime kaçışsız", "Veritabanı parolası kaynak koduna gömülü",
        "DB password hardcoded", "pass word", "par ola", "sec\nret", "PAS\u0307SWORD"]
for t in SENS:
    sens({"title": t})
    sens({"where": t}, body=False)
    sens({"body": t}, body=True)
    sens({"body": t}, body=False)
for title, where in (("api", "key"), ("pass", "word"), ("", "dsn"), ("gizli", "değer"), ("ds", "n"), ("x", "secret"),
                     (None, "dsn"), (5, None), (["parola"], ""), ({"k": "secret"}, ""), (True, False), (0, "dsn"),
                     (1.5, "x"), ("dsn", 0), ("parola", None)):
    sens({"title": title, "where": where})
    sens({"title": title, "where": where, "body": "parola"}, body=True)
    sens({"title": title, "where": where, "body": "parola"})
for b in (None, 0, 5, True, ["dsn"], {"a": "secret"}, "", " ", 1e16):
    sens({"title": "t", "body": b}, body=True)
sens({})
sens({"title": "x"}, body=True)

# ── todo_status_text ──
F = "p:a:R-1"
TEXTS = ["", "- [ ] (review p:a:R-1) x", "- [x] (review p:a:R-1) x", "- [X] (review p:a:R-1)", "* [X] (review p:a:R-1) z",
         "* [ ] (review p:a:R-1)", "  -   [x]  (review p:a:R-1)", "-[x](review p:a:R-1)", "+ [x] (review p:a:R-1)",
         "- [y] (review p:a:R-1)", "- [xx] (review p:a:R-1)", "- [ x] (review p:a:R-1)", "-\t[x] (review p:a:R-1)",
         "\u3000- [x] (review p:a:R-1)", "\x1f- [x] (review p:a:R-1)", "\u00a0* [X] (review p:a:R-1)",
         "\u200b- [x] (review p:a:R-1)", "1. [x] (review p:a:R-1)", "(review p:a:R-1) - [x]", "- [x]",
         "- [ ] (review p:a:R-2)\n- [x] (review p:a:R-1)", "- [x] (review p:a:R-1)\n- [ ] (review p:a:R-1)",
         "- [ ] (review p:a:R-1)\n- [x] (review p:a:R-1)", "x\r\n- [x] (review p:a:R-1)\r\n", "a\x1c- [x] (review p:a:R-1)",
         "a\x85- [x] (review p:a:R-1)", "a\u2028- [x] (review p:a:R-1)", "- [x] (review p:a:R-10)", "- [x] (review p:a:R-1 )",
         "- [x] (Review p:a:R-1)", "- [x] (review  p:a:R-1)", "- [x]\n(review p:a:R-1)", "- [\u00a0] (review p:a:R-1)",
         "- [Ｘ] (review p:a:R-1)", "– [x] (review p:a:R-1)", "- [x] (review p:a:R-1) (review p:a:R-2)"]
for text in TEXTS:
    for fid in (F, "p:a:R-2", "", "p:a:R-1 ", "a.b*", "çğ"):
        tst(text, fid)
for fid in ("", "a.b*", "çğ", "(x)", "p:a:R-1"):
    tst(f"- [x] (review {fid})\n", fid)
    tst(f"* [ ] (review {fid})", fid)

# ── candidates: GERÇEK TODO dosyaları ──
D = os.path.join(TMP, "cli")
TODO = write(os.path.join(D, "TODO.md"),
             "- [ ] (review f1) x\n- [ ] (review p:a:R-1) [P2] a.py:1: x\n- [x] (review p:a:R-2) [P2] b.py:1: y\n"
             "* [X] (review p:a:R-3) z\n- [ ] (review p:a:R-4) dört\n  - [x] (review p:a:R-5) beş\n")
OUTSIDE = write(os.path.join(TMP, "dis", "x.md"), "- [ ] (review p:a:R-1) kaçış\n")
LINK = os.path.join(D, "L.md")
os.symlink(OUTSIDE, LINK)
BIG = write(os.path.join(D, "BIG.md"), "- [ ] (review p:a:R-1) büyük\n" + "x" * sa.TODO_MAX_BYTES)
DIRP = os.path.join(D, "sub")
os.makedirs(DIRP)
NOPE = os.path.join(D, "yok.md")
BADUTF = write(os.path.join(D, "bad.md"), b"- [x] (review p:a:R-1) \xff\xfe\n- [ ] (review p:a:R-4) \xed\xa0\x80\n")
D2 = os.path.join(TMP, "cli2")
OTHER = write(os.path.join(D2, "TODO.md"), "- [ ] (review p:a:R-1) komşu\n")
CWD = {"cli": D, "cli2": D2}
FILES = [TODO, OUTSIDE, LINK, BIG, DIRP, NOPE, BADUTF, OTHER, D, "", None, 5, os.path.join(D, "..", "cli", "TODO.md")]

# test_steward_advance.TodoStatusTest / RemoteAdvanceTest sahneleri
cand([{"f1": {"project": "cli", "state": "exported", "exported_to": TODO, "severity": "P1", "title": "a  b"},
       "f2": {"project": "cli", "state": "approved", "exported_to": TODO},
       "f3": {"project": "cli", "state": "verified"}}], CWD)
cand([{"f1": {"project": "ncs", "state": "exported", "title": "Veritabanı parolası kaynak koduna gömülü"},
       "f2": {"project": "ncs", "state": "exported", "title": "DB password hardcoded", "where": "a.py:6"},
       "f3": {"project": "ncs", "state": "exported", "title": "Arapça anahtar kelime kaçışsız"}}], {"ncs": D})
HOSTS = {"ulak": "ulak_31"}
cand([{"f1": {"project": "ulak", "state": "approved", "severity": "P2", "title": "t", "body": "uzun\n gövde"},
       "f2": {"project": "ulak", "state": "exported", "severity": "P3", "title": "u"},
       "f3": {"project": "ulak", "state": "verified", "title": "onaysız"},
       "f4": {"project": "cli", "state": "approved", "title": "yerel + approved: export bekler"}}], {}, HOSTS)
cand([{"f1": {"project": "ulak", "state": "approved", "title": "x", "body": "DSN içinde parola var"},
       "f2": {"project": "ulak", "state": "approved", "title": "x", "body": "temiz"},
       "f3": {"project": "ulak", "state": "approved", "title": "parola sızıyor", "body": "temiz"}}], {}, HOSTS)
RT = {f"f{i}": {"project": "ulak", "state": "approved", "title": t} for i, t in enumerate("abcdef", 1)}
REMOTE_ST = {"ulak": {"f1": "done", "f2": "open", "f3": "missing", "f4": "", "f5": None, "f6": "başka"}}
GOT_RT = cand([RT], {}, HOSTS, REMOTE_ST)
cand([RT], {}, HOSTS, {})
cand([RT], {}, HOSTS, None)

# yollar ve klasörler (gerçek `todo_status`)
for path in FILES:
    for fid in ("p:a:R-1", "p:a:R-2", "p:a:R-3", "p:a:R-4", "p:a:R-5", "p:a:R-9"):
        cand([{fid: {"project": "cli", "state": "exported", "exported_to": path}}], CWD)
for cwd in ({"cli": D}, {"cli": D + "/"}, {"cli": ""}, {}, {"cli": os.path.join(D, "..", "cli")}, {"cli": TMP},
            {"cli": os.path.join(TMP, "dis")}, {"cli": LINK}):
    cand([{"p:a:R-1": {"project": "cli", "state": "exported", "exported_to": TODO},
           "p:a:R-2": {"project": "cli", "state": "exported", "exported_to": LINK}}], cwd)
# proje yok/boş: `cwd_of` çağrılmaz, klasör ""
cand([{"p:a:R-1": {"state": "exported", "exported_to": TODO}, "p:a:R-2": {"project": "", "state": "exported"},
       "p:a:R-3": {"project": None, "state": "exported"}, "p:a:R-4": {"project": 0, "state": "exported"}}], CWD, HOSTS)
cand([{"p:a:R-1": {"project": 5, "state": "exported"}, "p:a:R-2": {"project": ["cli"], "state": "exported"},
       "p:a:R-3": {"project": True, "state": "approved"}}], {"5": D, "True": D}, {"5": "h", "True": "h2"})

# veri/kayıt biçimleri, kimlik tekilliği, durum değerleri, alan tipleri
for data in ([], [None, 5, "x", [1], {"f1": None}, {"f1": 5}, {"f1": "x"}, {"f1": []}],
             [{"f1": {"project": "cli", "state": "verified"}}, {"f1": {"project": "cli", "state": "exported", "exported_to": TODO}}],
             [{"f1": {"project": "cli", "state": "exported", "title": "parola"}},
              {"f1": {"project": "cli", "state": "exported", "title": "ikinci"}}],
             [{"f1": {"project": "cli", "state": "exported", "title": "bir"}},
              {"f1": {"project": "cli", "state": "exported", "title": "iki"}}],
             [{"f1": {"project": "ulak", "state": "approved"}}, {"f1": {"project": "cli", "state": "exported"}}]):
    cand(data, CWD, HOSTS)
    cand(data, CWD)
for state in ("exported", "approved", "Exported", "EXPORTED", "", None, 5, True, ["exported"], {"a": 1}, "new", "rejected"):
    cand([{"f1": {"project": "cli", "state": state}, "f2": {"project": "ulak", "state": state}}], CWD, HOSTS)
LONG = " ".join(["kelime"] * 60)
for title in (None, "", 0, 5, 1.5, True, [1, 2], {"a": "b"}, "a\tb\n c", " \u3000ç\x1cd\u2028e ", "x" * 250, "ç" * 199 + "ğğ",
              LONG, "\x85baş\x85"):
    for body in (None, "", 7, "y" * 800, "ğ" * 699 + " son", "çok\n satırlı \t gövde", ["parola"], "DSN", LONG * 3):
        cand([{"f1": {"project": "ulak", "state": "approved", "title": title, "body": body, "severity": title,
                      "where": body, "exported_to": title}}], CWD, HOSTS)
    cand([{"f1": {"project": "cli", "state": "exported", "title": title, "severity": title, "where": title,
                  "exported_to": TODO}}], CWD)
for host_table in ({"ulak": None}, {"ulak": ""}, {"ulak": "h", "cli": "h2"}, {}):
    cand([{"f1": {"project": "ulak", "state": "approved"}, "f2": {"project": "cli", "state": "exported", "exported_to": TODO}}],
         CWD, host_table, {"ulak": {"f1": "open"}, "cli": {"f2": "done"}})

# ── plan_advance_deliveries: test_steward_advance.PlanTest / RemoteAdvanceTest sahneleri + kenarlar ──
V = view
plan([V()], [cd(f"f{i}", sev="P3") for i in range(5)] + [cd("fp1", sev="P1")])
for c in ([cd(project="baska")], [cd(todo="done")], [cd(todo="missing")]):
    plan([V()], c)
for v in (V(busy=True), V(subagent_active=True), V(subagent_unknown=True), V(running=False), V(busy=None),
          V(subagent_active=True, shell_only_stale=True), V(subagent_unknown=True, shell_only_stale=True)):
    plan([v], [cd()])
plan([], [cd()])
plan([V()], [cd()], planned=[sw.Action("directive", "cli", "x", {})])
plan([V()], [cd()], planned=[sw.Action("directive", "baska", "x", {})])
plan([V()], [])
plan([], [], {"advance_sent": 5, "last_directive_at": 5})
C1 = [cd("f1")]
for rec in ({"at": NOW - 3600, "n": 1}, {"at": NOW - 13 * 3600, "n": 1}, {"at": NOW - 99 * 3600, "n": sa.SEND_MAX},
            {"at": NOW - 12 * 3600, "n": 1}, {"at": NOW - 12 * 3600 + 0.5, "n": 1}, {"at": NOW - 12 * 3600 - 0.5}, {}, None, 0,
            "", [], 5, "x", [1], True, {"n": "abc"}, {"n": "abc", "at": 0}, {"n": sa.SEND_MAX, "at": "abc"}, {"n": 2.9},
            {"n": 3.0}, {"n": "3"}, {"n": " 2 "}, {"n": True}, {"n": None, "at": None}, {"at": "abc"}, {"at": str(NOW)},
            {"at": "nan"}, {"at": "inf"}, {"at": "-inf"}, {"at": [1]}, {"at": NOW + 10}, {"n": -5}, {"n": "٣"}, {"n": [1]},
            {"n": "2.5"}, {"n": 1, "at": True}, {"n": 2, "at": "1_000"}):
    plan([V()], C1, {"advance_sent": {"f1": rec}})
for sent in (None, {}, [], 0, "", 5, "abc", [1], True, {"f2": 5}):
    plan([V()], C1, {"advance_sent": sent})
    plan([V()], [cd("f1", todo="done")], {"advance_sent": sent})        # süzülen satır: bozuk `sent` okunmaz
# uzak
PU = {"ulak": P(name="ulak", host="ulak_31")}
VU = V("ulak", host="ulak_31")
CU = [cd("f1", project="ulak", remote="ulak_31", body="b")]
plan([VU], CU, projects=PU)
for n in (0, 1, 2, 3):
    plan([VU], CU, {"advance_sent": {"f1": {"at": NOW - 99 * 3600, "n": n}}}, projects=PU)
for rs in ("tracked", "missing", "", None, "other"):
    c = [cd("f1", project="ulak", remote="ulak_31", remote_state=rs)]
    for n in (0, 1, 3):
        plan([VU], c, {"advance_sent": {"f1": {"at": NOW - 99 * 3600, "n": n}}}, projects=PU)
    plan([VU], c, {"advance_sent": {"f1": 5}}, projects=PU)              # tracked: kayıt okunmaz
    plan([VU], c, {"advance_sent": 5}, projects=PU)                      # `sent.get` her durumda çağrılır
sent_rt = {"advance_sent": {k: {"at": NOW - 99 * 3600, "n": 1} for k in RT}}
plan([VU], GOT_RT, sent_rt, projects=PU, limit=9)
for remote in (1, True, "h", 0, "", None, [1], {}):
    plan([V()], [cd("f1", remote=remote)], {"advance_sent": {"f1": {"at": 0, "n": 1}}})
# eksik/bozuk anahtarlar
BADC = [{"id": "f1", "todo": "open", "severity": "P1"}, {"id": "f1", "project": "cli", "severity": "P1"},
        {"project": "cli", "todo": "open", "severity": "P1"}, {"id": "f1", "project": "cli", "todo": "open"},
        {"id": "f1", "project": ["cli"], "todo": "open", "severity": "P1"}, {"id": "f1", "project": {"a": 1}, "todo": "open"},
        {"id": "f1", "project": None, "todo": "open"}, {"id": "f1", "project": 5, "todo": "open"}, {"id": "f1", "project": True},
        {"id": ["f1"], "project": "cli", "todo": "open", "severity": "P1"},
        {"id": {"a": 1}, "project": "cli", "todo": "open", "severity": "P1"},
        {"id": 5, "project": "cli", "todo": "open", "severity": "P1"}, {"id": None, "project": "cli", "todo": "open", "severity": "P1"},
        {"id": 1.5, "project": "cli", "todo": "open", "severity": "P1"}]
BADC += [{"id": "f1", "project": "cli", "todo": "open", "severity": s} for s in (["P1"], {"a": 1}, None, 5, "p1", "P1 ", True, "")]
BADC += [{"id": "f1", "project": "cli", "todo": t, "severity": "P1"} for t in (True, None, ["open"], "OPEN", " open")]
for c in BADC:
    plan([V()], [c])
    plan([V()], [c], {"advance_sent": 5})
    plan([V()], [c], limit=0)
    plan([V()], [cd("a", sev="P1"), c])
# sıralama: aynı önemde kimlik (kod noktası) sırası, kararlı; farklı önemde kimlik karşılaştırılmaz
plan([V()], [cd("b"), cd("a"), cd("B"), cd("ç"), cd("a", title="ikinci"), cd("Ä")])
plan([V()], [cd(5, sev="P1"), cd("a", sev="P2")])
plan([V()], [cd(5, sev="P1")])
plan([V()], [cd(None, sev="P3"), cd("x", sev="P1"), cd(2.5, sev="P2"), cd("y", sev="P9")])
plan([V()], [cd("z", sev="P4"), cd("y", sev=""), cd("x", sev=None), cd("w", sev="P1"), cd("v", sev=7)])
# çok proje, `limit`, tembel sıralama
PM = {n: P(name=n) for n in ("alpha", "Zeta", "çli", "cli", "cli-2")}
VM = [V(n) for n in PM]
CM = [cd(f"{n}:R-{i}", project=n, sev=s) for n in PM for i, s in enumerate(("P3", "P1", "P2", "P1"))]
for limit in (-1, 0, 1, 2, 3, 9):
    plan(VM, CM, projects=PM, limit=limit)
BAD_LATE = CM + [{"id": "zz", "project": "çli", "todo": "open"}]        # "çli" en sonda sıralanır
for limit in (1, 4, 5, 9):
    plan(VM, BAD_LATE, projects=PM, limit=limit)
plan(VM, CM + [{"id": "zz", "project": "Zeta", "todo": "open"}], projects=PM, limit=1)
plan(VM[:1], BAD_LATE, projects=PM, limit=9)
plan(VM, CM + [cd(7, project="alpha", sev="P1")], projects=PM, limit=1)
plan([V("cli", busy=True), V("cli-2"), V("cli_1", blueprint="cli")], CM, projects=PM, limit=9)
plan(VM, CM, projects=PM, limit=9, planned=[sw.Action("directive", "alpha"), sw.Action("x", "cli-2")])
# last_directive_at
for lda in (5, "ab", [1], {"x": 1}, None, 0, "", [], True, {"cli": "q"}):
    plan([V()], [cd()], {"last_directive_at": lda})
    plan([], [cd()], {"last_directive_at": lda})
# faz, yalnız görev, dünya sınıfları
for ph in ("paused", "done", "planned", "", "PAUSED"):
    plan([V()], [cd()], projects={"cli": P(name="cli", phase=ph)})
plan([V()], [cd()], projects={"cli": P(name="cli", only_task=True)})
plan([V()], [cd()], projects={})
for world in (sw.World(), sw.World(owners={"cli": "default"}), sw.World(sid="iso", owners={"cli": "default"}),
              sw.World(owners={"cli": "default"}, conflicts=frozenset({"cli"})), sw.World(owners={"cli": "default"}, owned={"cli": "cli-2"}),
              sw.World(owners={"cli": "default"}, owned={"cli": "cli"}), sw.World(owners={"cli": "default"}, brains={"cli": "default"}),
              sw.World(owners={"cli": "default"}, services={"cli": {"match": "exact"}})):
    for v in (V(), V("cli-2", blueprint="cli"), V("cli-2")):
        plan([v], [cd()], world=world)
    plan([V()], [cd()], projects={"cli": P(name="cli", only_task=True)}, world=world)

# ── build_advance_message ──
ROWS = [[], [cd("f1", sev="P1", title="parola")], [cd(file=TODO), cd("f2", file=TODO), cd("f3", file=OTHER), cd("f4", file="")],
        [cd(file="b.md"), cd("x", file="a.md"), cd("y", file="ç.md"), cd("z", file="B.md")],
        [cd(sev="", title=None, where=None), cd(5, sev=None, title=5, where=0), cd(None, sev=1.5, title=True, where=[1])],
        [cd("f1", sev="P1", title="başlık", remote="ulak_31", body="ayrıntı metni")], [cd(remote="h", body="b")],
        [cd(remote="h"), cd("f2", body="yerel gövde"), cd("f3", remote="", body=None), cd("f4", body=5, remote="h")],
        [cd(remote=1, body="çok\nsatır"), cd("f2", file=TODO)], [cd(remote=0, body="b", file="a.md")],
        [cd(file=5)], [cd(file=0), cd("x", file=None)], [cd(file=["a"])], [cd(file="a"), cd("x", file=5)],
        [{"severity": "P1"}], [{"id": "f1"}], [{"id": "f1", "remote": "h"}], [{"remote": "h", "body": "x"}],
        [cd(remote="h", file=5)], [cd("i" * 300, title="t" * 300, where="w\nx")]]
for rows in ROWS:
    for lang in (None, "tr", "en", "EN", "", "de"):
        msg(rows, lang)
for rows in ([cd("f1", auto=True), cd("f2")], [cd("f1", auto=True, remote="h", body="b")], [cd("f1", auto=False)]):      # S21: kural onayı
    for lang in ("tr", "en"):
        msg(rows, lang)
for by in ("auto", "owner", "", None, 5):
    cand([{"f1": {"project": "ulak", "state": "approved", "title": "t", "decided_by": by},
           "f2": {"project": "cli", "state": "exported", "title": "t", "decided_by": by}}], CWD, HOSTS)

# ── tohumlu rastgele sahneler ──
FIDS = [f"p:a:R-{i}" for i in range(1, 10)] + ["f1", "f2", "ulak:R-1", "ç:R-1"]
STATES = ["exported"] * 4 + ["approved"] * 3 + ["verified", "new", "", None, 5]
TITLES = ["t", "a  b", "gerçek bulgu", "Veritabanı parolası", "DB password hardcoded", "api key sızıntısı", "ŞİFRE", "x" * 250,
          "ç" * 210, " çok \n satırlı\tbaşlık ", None, 5, "", "dsn_x yolu"]
BODIES = [None, "", "uzun\n gövde", "DSN içinde parola var", "temiz", "y" * 800, "ğ" * 705 + " son", 7, ["parola"]]
WHERES = ["a.py:1", "", None, "secret.py:3", "dsn.py", "x/y.rs:9", "credentials.rs"]
SEVS = ["P1", "P2", "P3", "P4", "", None, "p1"]
CPROJS = ["cli", "cli", "ulak", "ulak", "baska", "", None, "cli2"]
RFILES = [TODO, TODO, OUTSIDE, LINK, BIG, DIRP, NOPE, BADUTF, OTHER, "", None]
VNAMES = ["cli", "cli-2", "ulak", "baska", "degnekci", "cli2"]
PNAMES = ["cli", "ulak", "baska", "cli2"]


def rnd_data(r):
    out = []
    for _ in range(r.choice([0, 1, 1, 1, 2, 3])):
        if r.random() < 0.03:
            out.append(r.choice([None, 5, "x", [1]]))
            continue
        d = {}
        for _ in range(r.choice([0, 1, 2, 3, 5])):
            rec = {"project": r.choice(CPROJS), "state": r.choice(STATES), "severity": r.choice(SEVS), "where": r.choice(WHERES),
                   "title": r.choice(TITLES), "exported_to": r.choice(RFILES)}
            if r.random() < 0.5:
                rec["body"] = r.choice(BODIES)
            for k in [k for k in rec if r.random() < 0.05]:
                del rec[k]
            d[r.choice(FIDS)] = rec if r.random() > 0.02 else r.choice([None, 5, "x"])
        out.append(d)
    return out


def rnd_hosts(r):
    x = r.random()
    if x < 0.3:
        return None
    if x < 0.4:
        return {}
    return {n: r.choice(["ulak_31", "ulak_31", "h2", "", None]) for n in ("ulak", "cli2", "baska") if r.random() < 0.7}


def rnd_rtodo(r):
    if r.random() < 0.4:
        return None
    return {n: {f: r.choice(["done", "open", "missing", "", None, "x"]) for f in FIDS if r.random() < 0.4} for n in ("ulak", "cli2")}


def rnd_view(r):
    return sw.SessionView(name=r.choice(VNAMES), running=r.random() < 0.9, cwd="/w", cli=r.choice(["claude"] * 5 + ["ucli"]),
                          busy=r.choice([False] * 6 + [True, None]), tmux=True, started_at=1.0, last_activity=NOW - 600,
                          subagent_active=r.random() < 0.08, subagent_unknown=r.random() < 0.06, shell_only_stale=r.random() < 0.3,
                          blueprint=r.choice([None] * 4 + ["", "cli", "ulak"]), host=r.choice(["", "", "ulak_31"]))


def rnd_projects(r):
    return {n: P(name=n, only_task=r.random() < 0.08, phase=r.choice(["planned"] * 4 + ["paused", "done"]),
                 host="ulak_31" if n == "ulak" else "") for n in PNAMES if r.random() < 0.85}


def rnd_world(r):
    if r.random() < 0.6:
        return None
    sid = r.choice(["default", "iso"])
    other = "iso" if sid == "default" else "default"
    return sw.World(sid=sid, owners={n: r.choice([sid, sid, sid, other, ""]) for n in PNAMES if r.random() < 0.9},
                    conflicts=frozenset(n for n in ("cli", "ulak") if r.random() < 0.08), brains={"degnekci": sid},
                    owned={n: r.choice(["", n, n + "-2"]) for n in ("cli",) if r.random() < 0.2})


def rnd_sent(r, ids):
    st = {}
    if r.random() < 0.6:
        st["advance_sent"] = {i: r.choice([{"at": NOW - 3600, "n": 1}, {"at": NOW - 13 * 3600, "n": 1}, {"at": 0, "n": 3},
                                           {"at": NOW - 12 * 3600, "n": 2}, {"n": 1}, {}, None, {"at": NOW - 50 * 3600, "n": 0}])
                              for i in ids if r.random() < 0.5}
    if r.random() < 0.3:
        st["last_directive_at"] = {r.choice(["cli", "x"]): NOW - 10}
    if r.random() < 0.03:
        st[r.choice(["advance_sent", "last_directive_at"])] = r.choice([5, "ab", [1, 2], True])
    if ids and r.random() < 0.02:
        st["advance_sent"] = {r.choice(ids): r.choice(["abc", [1], {"n": "x"}, {"at": "y"}])}
    return st


r = random.Random(424_242)
for _ in range(2500):
    data = rnd_data(r)
    got = cand(data, CWD, rnd_hosts(r), rnd_rtodo(r))
    cands = [dict(c) for c in got]
    for c in cands:
        if r.random() < 0.05:
            c["todo"] = r.choice(["open", "done"])
        if r.random() < 0.03:
            del c[r.choice(["id", "project", "todo", "severity"])]
    if r.random() < 0.3:
        cands += [cd(r.choice(FIDS), project=r.choice(PNAMES), sev=r.choice(SEVS)) for _ in range(r.choice([1, 2, 4]))]
    ids = sorted({c["id"] for c in cands if isinstance(c.get("id"), str)})
    ret = plan([rnd_view(r) for _ in range(r.choice([0, 1, 1, 2, 3]))], cands, rnd_sent(r, ids),
               [] if r.random() < 0.85 else [sw.Action("directive", r.choice(VNAMES))], rnd_projects(r), rnd_world(r),
               r.choice([1, 1, 1, 2, 3, 0, 9]))
    if not isinstance(ret, dict):
        for a in ret[0]:
            msg(a.payload["rows"], r.choice([None, "tr", "en"]))
    if got and r.random() < 0.3:
        msg(got[:3], r.choice([None, "en"]))
    for d in data[:1]:
        if isinstance(d, dict):
            for x in list(d.values())[:2]:
                if isinstance(x, dict):
                    sens(x, body=r.random() < 0.5)


# ── zincirler: GERÇEK mark_sent ile state tick'ten tick'e taşınır (yalıtılmış durum dizini) ──
def chain(seed, steps=9):
    cr = random.Random(seed)
    paths = sw.paths_for("default")
    sw.save_state({}, paths)
    hosts = {"ulak": "ulak_31"}
    rtodo = {"ulak": {}}
    data = [{f: {"project": cr.choice(["cli", "ulak"]), "state": cr.choice(["exported", "approved"]),
                 "severity": cr.choice(SEVS), "title": cr.choice(TITLES), "exported_to": TODO, "body": cr.choice(BODIES)}
             for f in cr.sample(FIDS, cr.choice([2, 4, 6]))}]
    projects = {"cli": P(name="cli"), "ulak": P(name="ulak", host="ulak_31")}
    views = [V("cli"), V("ulak", host="ulak_31")]
    for i in range(steps):
        now = NOW + i * 3600 * cr.choice([1, 6, 13])
        st = sw.load_state(paths)
        cands = cand(data, CWD, hosts, rtodo)
        for v in views:
            v.busy = cr.random() < 0.2
        ret = plan(views, cands, st, projects=projects, limit=cr.choice([1, 2]), now=now)
        if isinstance(ret, dict) or not ret[0]:
            continue
        sw.save_state(ret[1], paths)
        for a in ret[0]:
            msg(a.payload["rows"], cr.choice(["tr", "en"]))
            sa.mark_sent([row["id"] for row in a.payload["rows"]], now, paths)
            for row in a.payload["rows"]:
                if row.get("remote") and cr.random() < 0.5:
                    rtodo["ulak"][row["id"]] = cr.choice(["open", "missing", "done"])


for seed in range(30):
    chain(seed)

need = ["sens:True", "sens:False", "body_sens:True", "body_sens:False", "todo:open", "todo:done", "todo:missing",
        "cand:local:open", "cand:local:done", "cand:local:missing", "cand:remote:tracked", "cand:remote:missing",
        "cand:remote:done", "cand:remote:plain", "cand:body_omitted", "cand:held", "plan:error", "plan:sent", "plan:none",
        "plan:multi", "plan:batch_full", "plan:remote", "msg:local", "msg:remote", "msg:error"]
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
