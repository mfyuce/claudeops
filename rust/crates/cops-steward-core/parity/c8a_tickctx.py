#!/usr/bin/env python3
"""C8a dilimi `tickctx` (T10): `py/claudeops/commands/web_steward.py`nin tick görünüm toplamasının saf kenarı, GERÇEK Python'dan.

Gerçek işlevler çağrılır, G/Ç sahtedir ve ÇAĞRI GÜNLÜĞÜ kaydedilir:
- `_ready_check_of` (yerel: GERÇEK geçici dosya ağacı, `os.path.realpath`/`os.path.isfile` kaydeden sarmalayıcı; uzak: `_remote_files_gate`/
  `_remote_ref`/`_remote_file_head`/`time.monotonic` sahte; aynı nesnede art arda çağrılar = tick bütçesi taşınır), `_cwd_resolver` sahte.
- `_fresh_note_project` (`_doc_text_of` sahte), `_has_question_of` (`sw.load_questions` sahte), `_close_ctx` (`sw.load_questions` 1. ve 2.
  çağrı, `sj.load_jobs`, `sw.reviewer_ids`, `rv.load_findings`, `_advance_candidates`, `web_review.running_keys`, `_lessons`, `steward_ids`,
  `sw.load_state`, `time.time` sahte).
- `usage_poll.normalize_mode`/`due`/`tick` (`spawn` toplayıcıyı bekletir, `run` işlemiyle koşar; `_STATE` her zincirde tohumlanır),
  `web_steward.usage_tick` (`_USAGE_HOOK`, `settings.load_settings`, `usage_poll.tick` sahte).
- `_tick_round_inner` (`steward_config`, `steward_ids`, `quota_tick`, `usage_tick`, `ucli_cost_watch`, `disk_watch`, `tick_once`,
  `web_review.review_tick`/`review_disable`, `_mark_reviewer_tick`, `auto_review_verify`, `cards_round`, `shutdown_tick`, `_collect_views`,
  `_ownership_index`, `passive_scan`, `diag_log`, `sw.log_event` sahte).
Vektör biçimleri (`{args, ret}`): her işlevin `add` çağrısındaki sözlükler; ayrıntı `tests/parity/tickctx.rs`.
Kullanım: `python3 parity/c8a_tickctx.py` (`-I` değil: `web_steward` içe aktarımı kullanıcı site-paketindeki `websockets`i ister).
"""
import collections, dataclasses, gzip, json, os, random, sys, tempfile, time, types
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
ENVDIR = env.isolate()
from claudeops import steward as sw, usage_poll, settings as settings_mod  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

PREFIX = "web_steward."
OWN = ["_ready_check_of", "_fresh_note_project", "_has_question_of", "_close_ctx", "usage_poll.normalize_mode", "usage_poll.due",
       "usage_poll.tick", "usage_tick", "_tick_round_inner"]
LIMIT = {"_ready_check_of": 2500, "_fresh_note_project": 800, "_has_question_of": 1200, "_close_ctx": 2500, "usage_poll.normalize_mode": 300,
         "usage_poll.due": 900, "usage_poll.tick": 1500, "usage_tick": 200, "_tick_round_inner": 2500}
OUT, SEEN, STATS = {}, set(), collections.Counter()
SAMPLE = {}
TREE = tempfile.mkdtemp(prefix="tickctx-", dir=ENVDIR)
r = random.Random(20261213)
LOG = []


def add(name, args, ret):
    assert name in OWN, name
    line = json.dumps({"args": args, "ret": ret, "now": 0}, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    line = line.replace(TREE, "/T")       # geçici kök: vektör belirlenimli (Rust günlükteki yolları aynen oynatır)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)


def boom(tag):
    return RuntimeError("boom-" + str(tag))


# ── _ready_check_of ─────────────────────────────────────────────────────────────────────────────────────────────────────
ROOT = os.path.join(TREE, "proj")
for d in ("proj/sub", "proj/d", "proj2", "real"):
    os.makedirs(os.path.join(TREE, d))
for f in ("proj/a.txt", "proj/sub/b.md", "proj2/f", "real/x.md", "proj/ü ş.md", "proj/.hidden"):
    open(os.path.join(TREE, f), "w").close()
os.symlink(os.path.join(ROOT, "a.txt"), os.path.join(ROOT, "in"))
os.symlink(os.path.join(TREE, "real", "x.md"), os.path.join(ROOT, "out"))
os.symlink(os.path.join(ROOT, "nope"), os.path.join(ROOT, "broken"))
os.symlink(os.path.join(ROOT, "loop"), os.path.join(ROOT, "loop"))
os.symlink(ROOT, os.path.join(TREE, "alias"))          # kök sembolik bağ: realpath kökü değiştirir
os.symlink("/", os.path.join(TREE, "slash"))
RELS = ["a.txt", "sub/b.md", "d", "in", "out", "broken", "loop", "", ".", "..", "../proj2/f", "/nonexistent-cops/x", os.path.join(ROOT, "a.txt"),
        "nope.md", "ü ş.md", ".hidden", "sub/../a.txt", "sub//b.md", "a\x00b", "d/", "a.txt/"]
CWDS = [ROOT, ROOT + "/", os.path.join(TREE, "alias"), "rel/proj", "", os.path.join(TREE, "slash"), os.path.join(TREE, "missing")]
HOSTS = ["", "local", " ", "hostA", " hostB ", "LOCAL"]
REAL_RP, REAL_ISF = os.path.realpath, os.path.isfile


def ready_case(ops, project, io):
    """ops: [{view, paths}]; io: resolve (str|"raise"), gate {host: bool|"raise"}, ref {host: [real, cwd]|"raise"}, heads (ok|"raise" sırası),
    mono (sayı sırası). Gerçek realpath/isfile kaydedilir."""
    rp_map, isf_map, heads, mono = {}, {}, list(io.get("heads", [])), list(io.get("mono", []))

    def rp(p, *a, **k):
        LOG.append(["realpath", p])
        try:
            v = REAL_RP(p)
        except Exception as e:
            rp_map[p] = "raise:" + repr(e)
            raise
        rp_map[p] = v
        return v

    def isf(p):
        LOG.append(["isfile", p])
        v = REAL_ISF(p)
        isf_map[p] = v
        return v

    def resolver():
        def f(proj):
            LOG.append(["resolve", proj])
            if io["resolve"] == "raise":
                raise boom("resolve")
            return io["resolve"]
        return f

    def gate(host, sid):
        LOG.append(["gate", host])
        v = io.get("gate", {}).get(host, True)
        if v == "raise":
            raise boom("gate")
        return v

    def ref(host, name, sid):
        LOG.append(["ref", host, name])
        v = io.get("ref", {}).get(host, ["", ""])
        if v == "raise":
            raise boom("ref")
        return tuple(v)

    def head(host, name, path, mx, budget):
        LOG.append(["head", host, name, path, budget])
        v = heads.pop(0) if heads else True
        if v == "raise":
            raise boom("head")
        return ("", False, v)

    def mn():
        LOG.append(["mono"])
        return mono.pop(0) if mono else 0.0

    diags = []
    projects = {project["name"]: sw.Project(**project)} if project else {}
    rets = []
    with mock.patch.object(ws, "_cwd_resolver", resolver), mock.patch.object(ws, "_remote_files_gate", gate), \
            mock.patch.object(ws, "_remote_ref", ref), mock.patch.object(ws, "_remote_file_head", head), \
            mock.patch.object(ws, "diag_log", lambda n, **kw: diags.append([n, kw.get("project"), kw.get("error")])), \
            mock.patch("os.path.realpath", rp), mock.patch("os.path.isfile", isf), mock.patch.object(ws.time, "monotonic", mn):
        chk = ws._ready_check_of(projects, "default")
        for op in ops:
            LOG.clear()
            diags.clear()
            v = sw.SessionView(**op["view"])
            out = chk(v, list(op["paths"]))
            rets.append({"out": out, "log": list(LOG), "diag": list(diags)})
            STATS["rc:out" if out else "rc:empty"] += 1
            STATS["rc:diag"] += bool(diags)
            STATS["rc:remote"] += any(x[0] == "gate" for x in LOG)
            STATS["rc:budget_stop"] += any(x[0] == "gate" for x in LOG) and sum(x[0] == "head" for x in LOG) < len(op["paths"]) \
                and not diags and any(x[0] == "ref" for x in LOG)
            STATS["rc:resolve"] += any(x[0] == "resolve" for x in LOG)
            STATS["rc:raise_rp"] += any(str(x).startswith("raise:") for x in rp_map.values())
    add("_ready_check_of", {"project": project, "ops": ops, "io": dict(io, realpath=rp_map, isfile=isf_map)}, rets)


def view(name="p1", host="local", cwd="", **kw):
    return dict(name=name, host=host, cwd=cwd, running=True, **kw)


for cwd in CWDS:
    for host in HOSTS[:3]:
        ready_case([{"view": view(cwd=cwd, host=host), "paths": RELS}], {"name": "p1", "host": ""}, {"resolve": ROOT})
for rv_ in [ROOT, "rel", "", "raise", os.path.join(TREE, "alias")]:
    ready_case([{"view": view(cwd=""), "paths": ["a.txt", "in"]}], {"name": "p1"}, {"resolve": rv_})
    ready_case([{"view": view(name="p1-x", cwd=""), "paths": ["a.txt"]}], None, {"resolve": rv_})
for rel in RELS:
    ready_case([{"view": view(cwd=ROOT), "paths": [rel]}], None, {"resolve": ROOT})
# uzak
for vh in HOSTS:
    for ph in ["", "hostP", "local"]:
        ready_case([{"view": view(host=vh), "paths": ["a.md", "b.md"]}], {"name": "p1", "host": ph},
                   {"resolve": ROOT, "ref": {"hostA": ["real1", "/w/p"], " hostB ": ["", "/w/"], "hostB": ["", "/w/"], "hostP": ["", "/"],
                                             "local": ["r", "/l"]}, "heads": [True, False]})
for g in [True, False, "raise", 0, 1]:
    for rf in [["", ""], ["", "/w"], ["rn", "/w//"], "raise", ["x", ""]]:
        ready_case([{"view": view(host="hostA"), "paths": ["x", "y/z", ""]}], None,
                   {"resolve": ROOT, "gate": {"hostA": g}, "ref": {"hostA": rf}, "heads": [True, "raise", False]})
for mono in [[0, 1, 1, 4, 4, 7, 7, 9.7, 9.7, 9.8], [0, 9.8, 0, 0], [0, 3, 3, 6, 6, 9, 9, 9.79, 9.79, 9.8], [0, 9.75], [0, 9.8000001],
             [5, 2, 2, 1, 1, 0], [0, 7.2, 7.2, 9.6, 9.6, 9.79],
             [0, 9.5, 0, 0.3, 0, 0], [0, 9.75, 0, 0.049999999999999975, 0, 0]]:     # kalan TAM 0.2 (= kesilir)
    ops = [{"view": view(host="hostA"), "paths": ["a", "b", "c"]} for _ in range(3)]
    ready_case(ops, None, {"resolve": ROOT, "ref": {"hostA": ["", "/w"]}, "mono": mono, "heads": [True, False, True, True, True, False, True]})
for _ in range(500):
    n = r.randint(1, 4)
    ops = []
    for _ in range(n):
        h = r.choice(HOSTS + ["hostA"] * 3)
        ops.append({"view": view(name=r.choice(["p1", "p1-a", "q"]), host=h, cwd=r.choice(CWDS)),
                    "paths": [r.choice(RELS[:18] + ["d/", "a.txt/"]) for _ in range(r.randint(0, 5))]})
    mono, t = [], 0.0
    for _ in range(40):
        t += r.choice([0, 0.1, 0.5, 1, 2.9, 3, 3.5])
        mono.append(round(t, 3))
    ready_case(ops, r.choice([None, {"name": "p1", "host": r.choice(["", "hostP"])}, {"name": "q", "host": ""}]),
               {"resolve": r.choice([ROOT, "", "raise", "rel"]), "gate": {"hostA": r.choice([True, True, False, "raise"]), "hostP": True},
                "ref": {"hostA": r.choice([["", "/w"], ["r", "/w/"], ["", ""], "raise"]), "hostP": ["", "/p"]},
                "heads": [r.choice([True, False, True, "raise"]) for _ in range(20)], "mono": mono})


# ── _fresh_note_project ─────────────────────────────────────────────────────────────────────────────────────────────────
def fresh_case(project, docs, lang):
    LOG.clear()
    diags = []

    def doc(projects, name, fname):
        LOG.append(["doc", name, fname])
        v = docs.get(fname, "")
        if v == "raise":
            raise boom(fname)
        return v
    p = sw.Project(**project)
    with mock.patch.object(ws, "_doc_text_of", doc), mock.patch.object(ws, "diag_log", lambda n, **kw: diags.append([n, kw.get("project"), kw.get("error")])):
        got = ws._fresh_note_project({p.name: p}, p, lang)
    STATS["fn:same" if got is p else "fn:copy"] += 1
    STATS["fn:diag"] += bool(diags)
    STATS["fn:noread"] += not LOG
    add("_fresh_note_project", {"project": project, "docs": docs, "lang": lang},
        {"project": dataclasses.asdict(got), "same": got is p, "log": list(LOG), "diag": diags})


W = "rapor tablosunu güncelle ve yayımla bugün"
NOTES = ["", f"sıradaki: {W}", f"Sıradaki iş: {W}\nbaşka", f"next: {W}", f"SIRADAKI: {W}", "notta yok", "a\nsiradaki adım: Y\nb", f"next step： {W}"]
TODOS = ["", f"- [x] {W}", f"- [ ] {W}", "- [x] Y", "raise", "- [X] RAPOR TABLOSUNU güncelle yayımla"]
for notes in NOTES:
    for host in ["", "hostA"]:
        for todo in TODOS:
            for done in ["", f"- [x] {W}", "raise"]:
                for lang in ["tr", "en"]:
                    fresh_case({"name": "p", "host": host, "notes": notes}, {"TODO.md": todo, "DONE.md": done}, lang)
for _ in range(150):
    fresh_case({"name": "p", "notes": r.choice(NOTES), "only_task": r.random() < 0.2}, {"TODO.md": r.choice(TODOS), "DONE.md": r.choice(TODOS)},
               r.choice(["tr", "en"]))


# ── sorular ─────────────────────────────────────────────────────────────────────────────────────────────────────────────
PROJS = ["a", "b", "c", "", "ç"]


def rq(i):
    st = r.choice(["open", "open", "answered", "answered", "closed", "wait"])
    return dict(id=f"q{i}", text="t", project=r.choice(PROJS), status=st, created_at=r.choice([0, 0, -1, 5, 100.5, 1e9, 99, 99.5, 100]),
                delivered_at=r.choice([0, 0, 1]), undeliverable=r.choice(["", "", "x"]), source=r.choice(["", "", "tbd-file:x", "tbd-filex", "steward"]))


def qcase(qs):
    def lq(paths=None):
        LOG.append(["load_questions"])
        if qs == "raise":
            raise boom("q")
        return [sw.Question(**q) for q in qs]
    LOG.clear()
    with mock.patch.object(sw, "load_questions", lq):
        f = ws._has_question_of("P")
        got = {p: f(p) for p in PROJS + ["zz"]}
    STATS["hq:all" if qs == "raise" else "hq:set"] += 1
    STATS["hq:any_true"] += qs != "raise" and any(got.values())
    add("_has_question_of", {"questions": qs, "probe": PROJS + ["zz"]}, got)


qcase("raise")
qcase([])
for src in ["", "tbd-file:p"]:
    for st in ["open", "answered", "closed"]:
        for dl in [0, 1]:
            for und in ["", "x"]:
                qcase([dict(id="q1", text="t", created_at=0, project="a", status=st, delivered_at=dl, undeliverable=und, source=src)])
for _ in range(1100):
    qcase([rq(i) for i in range(r.randint(0, 6))])

# ── _close_ctx ──────────────────────────────────────────────────────────────────────────────────────────────────────────
NOW = 1_000_000.0


def close_case(spec):
    calls = collections.Counter()

    def lq(paths=None):
        calls["q"] += 1
        key = "questions" if calls["q"] == 1 else "answers"
        LOG.append([key])
        v = spec[key]
        if v == "raise":
            raise boom(key)
        return [sw.Question(**q) for q in v]

    def lj(paths=None):
        LOG.append(["jobs"])
        if spec["jobs"] == "raise":
            raise boom("jobs")
        return json.loads(json.dumps(spec["jobs"]))

    def rids():
        LOG.append(["reviewer_ids"])
        if spec["reviewer_ids"] == "raise":
            raise boom("rids")
        return set(spec["reviewer_ids"])

    def lf(paths):
        LOG.append(["findings", paths])
        v = spec["findings"].get(paths, {})
        if v == "raise":
            raise boom("findings")
        return json.loads(json.dumps(v))

    def adv(cfg, strict=False):
        LOG.append(["advance"])
        if spec["advance"] == "raise":
            raise boom("advance")
        return json.loads(json.dumps(spec["advance"]))

    def rk(sid=""):
        LOG.append(["running"])
        if spec["running"] == "raise":
            raise boom("running")
        return list(spec["running"])

    def les(cfg, strict=False):
        LOG.append(["lessons"])
        if spec["lessons"] == "raise":
            raise boom("lessons")
        return [tuple(x) for x in spec["lessons"]]

    cfg = types.SimpleNamespace(review_auto_approve=spec["level"], lessons_project=spec["lessons_project"], advance_findings=True)
    LOG.clear()
    with mock.patch.object(sw, "load_questions", lq), mock.patch.object(ws.sj, "load_jobs", lj), mock.patch.object(sw, "reviewer_ids", rids), \
            mock.patch.object(sw, "paths_for", lambda i: i), mock.patch.object(ws.rv, "load_findings", lf), \
            mock.patch.object(ws, "_advance_candidates", adv), mock.patch.object(ws.web_review, "running_keys", rk), \
            mock.patch.object(ws, "_lessons", les), mock.patch.object(ws, "steward_ids", lambda: ["default", "s2"][:len(spec["states"])]), \
            mock.patch.object(sw, "load_state", lambda p: json.loads(json.dumps(spec["states"][["default", "s2"].index(p)]))), \
            mock.patch.object(ws.time, "time", lambda: NOW):
        ctx = ws._close_ctx(cfg, "P")
    out = {"open_q": sorted(ctx["open_q"]), "open_q_since": ctx["open_q_since"], "answer_pending": ctx["answer_pending"],
           "review": ctx["review"], "jobs": sorted(ctx["jobs"]),
           # sahte G/Ç istisnası (`boom-`) birebir; iç bozuk değer hatası (Rust `BadValue` iletisi Python `repr`i değil) yalnız önek
           "errors": [e if "boom-" in e else e.split(":", 1)[0] + ":<iç>" for e in ctx["errors"]]}
    if "review_stuck" in ctx:
        out["review_stuck"] = ctx["review_stuck"]
        STATS["cc:stuck"] += 1
    for e in ctx["errors"]:
        STATS["cc:err_" + e.split(":", 1)[0] + ("_int" if "boom" not in e else "")] += 1
        if "boom" not in e:
            SAMPLE.setdefault(e.split(":", 1)[0], e)
    STATS["cc:err_answers"] += spec["answers"] == "raise" and spec["questions"] != "raise"
    STATS["cc:review"] += bool(ctx["review"])
    STATS["cc:lesson_pending"] += "ders:bekliyor" in ctx["review"].values()
    STATS["cc:running"] += "review:kosuyor" in ctx["review"].values()
    STATS["cc:advance"] += "bulgu:ilerletme" in ctx["review"].values()
    STATS["cc:jobs"] += bool(ctx["jobs"])
    STATS["cc:answer"] += bool(ctx["answer_pending"])
    add("_close_ctx", spec, {"ctx": out, "log": list(LOG)})


def rjob():
    return {k: v for k, v in [("state", r.choice(["queued", "done", "failed", "", None, "weird", "running"])),
                              ("project", r.choice(["a", "", None, 7, "b"])),
                              ("delivered", r.choice([None, True, False, 1])),
                              ("attempts", r.choice([None, 0, 2, 5, "x", "3"])),
                              ("notified", r.choice([None, True, 0])), ("approval_state", r.choice([None, "pending", "approved"]))]
            if v is not None or r.random() < 0.3}


SEV = ["", "high", "P1", None, "critical"]


def rfind():
    return {k: v for k, v in [("state", r.choice(["verified", "approved", "new", "verified", 3, None])),
                              ("project", r.choice(["a", "b", "", None, 5])),
                              ("verdict_at", r.choice([None, NOW - 7201, NOW - 7200, NOW - 7199, 0, "x", str(NOW - 9000), NOW])),
                              ("severity", r.choice(SEV)), ("title", r.choice(["t", "password leak", "Parola: x", ""])),
                              ("where", r.choice(["", "src/a.py", "secret=1"]))] if v is not None or r.random() < 0.3}


def rclose():
    rids = r.choice([[], ["rv"], ["rv", "rw"], "raise"])
    findings = {}
    if rids != "raise":
        for i in rids:
            findings[i] = "raise" if r.random() < 0.05 else {f"f{j}": (rfind() if r.random() < 0.95 else "notdict") for j in range(r.randint(0, 5))}
    les = r.choice([[], [["ozet", "- ders 1"]], [["a", "- x"], ["b", "- y"]], "raise"])
    return {"questions": "raise" if r.random() < 0.05 else [rq(i) for i in range(r.randint(0, 5))],
            "answers": "raise" if r.random() < 0.05 else [rq(i) for i in range(r.randint(0, 5))],
            "jobs": "raise" if r.random() < 0.05 else [rjob() for _ in range(r.randint(0, 4))],
            "reviewer_ids": rids, "findings": findings,
            "advance": "raise" if r.random() < 0.05 else [{"project": r.choice(["a", "c", "", None])} for _ in range(r.randint(0, 2))],
            "running": "raise" if r.random() < 0.05 else [r.choice(["a|rv|x", "c", "|z", "d|", "a|b|c"]) for _ in range(r.randint(0, 2))],
            "lessons": les, "lessons_project": r.choice(["cli", "", "off", " d ", "None", "kapalı", "a"]),
            "states": r.choice([[{}], [{}, {}], [{"lessons_fail": "x"}], []]), "level": r.choice([0, 1, 2, 3, -1])}


base_close = {"questions": [], "answers": [], "jobs": [], "reviewer_ids": [], "findings": {}, "advance": [], "running": [], "lessons": [],
              "lessons_project": "", "states": [{}], "level": 0}
close_case(base_close)
for k in ["questions", "answers", "jobs", "reviewer_ids", "advance", "running", "lessons"]:
    close_case(dict(dict(base_close, lessons_project="cli", lessons=[["o", "- d"]], reviewer_ids=["rv"],
                         findings={"rv": {"f": {"state": "approved", "project": "a"}}}), **{k: "raise"}))
close_case(dict(base_close, reviewer_ids=["rv"], findings={"rv": "raise"}))
close_case(dict(base_close, lessons_project="cli", lessons=[["o", "- d"]]))
close_case(dict(base_close, lessons_project="cli", lessons=[["o", "- d"]], states=[{"lessons_fail": "x"}]))
close_case(dict(base_close, jobs=[{"state": "done", "attempts": "x", "project": "a"}]))
for _ in range(3000):
    close_case(rclose())

# ── usage_poll ──────────────────────────────────────────────────────────────────────────────────────────────────────────
MODES = ["tick", "tek", " TICK ", "Tick ", "tİck", "", None, 1, True, ["tick"], "x", "TEK", "\ttick\n", 0]
for m in MODES:
    add("usage_poll.normalize_mode", {"value": m}, usage_poll.normalize_mode(m))
    STATS["nm:" + usage_poll.normalize_mode(m)] += 1
GAPS = [0, 1, 1799.999, 1800, 1800.001, 5000, -5]
for _ in range(900):
    kinds = {n: r.choice([True, False]) for n in r.sample(["claude", "agy", "copilot", "codex", "openai"], r.randint(0, 5))}
    per_at = {n: 10000.0 - r.choice(GAPS) for n in r.sample(list(kinds) + ["zz"], r.randint(0, len(kinds) + 1))}
    got = usage_poll.due(kinds, 10000.0, per_at)
    STATS["due:some" if got else "due:none"] += 1
    add("usage_poll.due", {"kinds": kinds, "now": 10000.0, "per_at": per_at}, sorted(got))


def usage_chain(seed, ops):
    usage_poll.reset()
    usage_poll._STATE.update(json.loads(json.dumps(seed)))
    pending, rets = [], []
    for op in ops:
        if op[0] == "tick":
            _, mode, kinds, now, res = op

            def collect(only, res=res):
                if res == "raise":
                    raise boom("collect")
                return json.loads(json.dumps(res))
            ret = usage_poll.tick(mode, collect, kinds, now, spawn=pending.append)
            STATS["ut:started" if ret else "ut:skipped"] += 1
        else:
            ret = None
            if pending:
                pending.pop(0)()
                STATS["ut:run"] += 1
        st = usage_poll._STATE
        rets.append({"ret": ret, "state": json.loads(json.dumps({"at": st["at"], "providers": st["providers"], "per_at": st["per_at"], "busy": st["busy"]}))})
    add("usage_poll.tick", {"seed": seed, "ops": ops}, rets)


RES = [{"providers": {"claude": {"pct": 5}}}, {"providers": {}}, {}, None, "raise", [1], "str", {"providers": None}, {"providers": [1]},
       {"providers": {"agy": 1, "claude": 2}}, {"other": 1}, 0]
for res in RES:
    usage_chain({}, [["tick", "tick", {"claude": False}, 100.0, res], ["run"], ["tick", "tick", {"claude": False}, 200.0, res]])
usage_chain({}, [["tick", "tick", {"a": False}, 1.0, {}], ["tick", "tick", {"a": False}, 2.0, {}], ["run"], ["tick", "tek", {"a": False}, 3.0, {}]])
usage_chain({"per_at": {"agy": 0.0}}, [["tick", "tick", {"agy": True}, 1799.0, {}], ["tick", "tick", {"agy": True}, 1800.0, {}], ["run"]])
for _ in range(1200):
    seed = {"at": r.choice([0.0, 5.0]), "providers": r.choice([{}, {"x": 1}]), "per_at": {n: float(r.choice([0, 100, 2000])) for n in r.sample(["a", "b", "c"], r.randint(0, 3))},
            "busy": r.random() < 0.1}
    ops, t = [], 0.0
    for _ in range(r.randint(1, 8)):
        if r.random() < 0.35:
            ops.append(["run"])
        else:
            t += r.choice([0, 1, 900, 1800, 3000])
            ops.append(["tick", r.choice(["tick", "tick", "tek", " TICK"]), {n: r.choice([True, False]) for n in r.sample(["a", "b", "c"], r.randint(0, 3))},
                        t, r.choice(RES)])
    usage_chain(seed, ops)


def usage_tick_case(hook, mode, raises):
    LOG.clear()
    diags = []

    def tk(m, collect, kinds, now):
        LOG.append(["tick", m, kinds])
        if raises:
            raise boom("tick")
    with mock.patch.dict(ws._USAGE_HOOK, {"collect": (lambda **k: {}) if hook else None, "kinds": lambda: {"claude": False}}), \
            mock.patch.object(settings_mod, "load_settings", lambda: {} if mode == "absent" else {"usage_mode": mode}), \
            mock.patch.object(usage_poll, "tick", tk), mock.patch.object(ws, "diag_log", lambda n, **kw: diags.append([n, kw.get("error")])):
        ws.usage_tick()
    STATS["utk:called"] += bool(LOG)
    STATS["utk:diag"] += bool(diags)
    add("usage_tick", {"hook": hook, "mode": None if mode == "absent" else mode, "raises": raises}, {"called": bool(LOG), "diag": diags})


for hook in [True, False]:
    for mode in MODES[:-3] + ["absent"]:
        for raises in [False, True]:
            usage_tick_case(hook, mode, raises)


# ── _tick_round_inner ───────────────────────────────────────────────────────────────────────────────────────────────────
def round_case(spec):
    """spec: base (max_starts_total), sids, cfg {sid: [role, enabled]|"raise"}, ticks {sid: res|"raise"}, reviews {sid: res|None|"raise"},
    raises: [ad...] (cost_watch, disk_watch, cards, shutdown:<sid>, prepare, passive:<sid>, mark:<sid>, verify:<sid>, disable:<sid>)."""
    LOG.clear()
    R = set(spec["raises"])

    def maybe(key):
        if key in R:
            raise boom(key)

    def cfg_of(sid=None):
        if sid is None:
            return types.SimpleNamespace(max_starts_total=spec["base"])
        LOG.append(["config", sid])
        c = spec["cfg"].get(sid, ["", True])
        if c == "raise":
            raise boom("cfg-" + sid)
        return types.SimpleNamespace(sid=sid, role=c[0], enabled=c[1])

    def tick_once(trigger, sid, starts_left, cards):
        LOG.append(["tick_once", sid, starts_left])
        v = spec["ticks"].get(sid, {"ok": True})
        if v == "raise":
            raise boom("tick-" + sid)
        return json.loads(json.dumps(v))

    def review_tick(cfg):
        LOG.append(["review_tick", cfg.sid])
        v = spec["reviews"].get(cfg.sid)
        if v == "raise":
            raise boom("review-" + cfg.sid)
        return json.loads(json.dumps(v))

    def simple(name, keyf=lambda *a, **k: ""):
        def f(*a, **k):
            key = keyf(*a, **k)
            LOG.append([name] + ([key] if key else []))
            maybe(name + (":" + key if key else ""))
        return f

    patches = [mock.patch.object(ws, "steward_config", cfg_of), mock.patch.object(ws, "steward_ids", lambda: list(spec["sids"])),
               mock.patch.object(ws, "quota_tick", simple("quota_tick")), mock.patch.object(ws, "usage_tick", simple("usage_tick")),
               mock.patch.object(ws, "ucli_cost_watch", simple("cost_watch")), mock.patch.object(ws, "disk_watch", simple("disk_watch")),
               mock.patch.object(ws, "tick_once", tick_once), mock.patch.object(ws.web_review, "review_tick", review_tick),
               mock.patch.object(ws, "_mark_reviewer_tick", simple("mark", lambda sid: sid)),
               mock.patch.object(ws, "auto_review_verify", simple("verify", lambda cfg: cfg.sid)),
               mock.patch.object(ws.web_review, "review_disable", simple("disable", lambda cfg: cfg.sid)),
               mock.patch.object(ws, "cards_round", lambda en: (LOG.append(["cards", [c.sid for c in en]]), maybe("cards"))),
               mock.patch.object(ws, "shutdown_tick", simple("shutdown", lambda sid: sid)),
               mock.patch.object(ws, "_collect_views", lambda cfg: (LOG.append(["views"]), maybe("prepare"))),
               mock.patch.object(ws, "_ownership_index", lambda: LOG.append(["index"])),
               mock.patch.object(ws, "passive_scan", lambda sid, views=None, index=None: (LOG.append(["passive", sid]), maybe("passive:" + sid))),
               mock.patch.object(ws, "diag_log", lambda n, **kw: LOG.append(["diag", n, kw])),
               mock.patch.object(sw, "log_event", lambda n, paths=None, **kw: LOG.append(["event", n, paths, kw]))]
    for p in patches:
        p.start()
    try:
        res = ws._tick_round_inner("timer")
    finally:
        for p in reversed(patches):
            p.stop()
    STATS["tr:error"] += any(x.get("ok") is False for x in res)
    STATS["tr:reviewer"] += any(x.get("role") == "reviewer" for x in res)
    STATS["tr:passive"] += any(x[0] == "passive" for x in LOG)
    STATS["tr:budget0"] += any(x[0] == "tick_once" and x[2] == 0 for x in LOG)
    STATS["tr:int_err"] += any("int()" in str(x.get("error", "")) for x in res)
    STATS["tr:event"] += any(x[0] == "event" for x in LOG)
    add("_tick_round_inner", spec, {"results": res, "log": list(LOG)})


SIDS = ["default", "ab", "cd", "rv", "ef"]
STARTED = [0, 1, 2, 3, None, True, False, 1.9, "2", " 1 ", "x", "", [1], {}, -1, "٣", "1_0", "2.0", "a'b", 'a"b']
round_case({"base": 1, "sids": [], "cfg": {}, "ticks": {}, "reviews": {}, "raises": []})
for st in STARTED:
    round_case({"base": 2, "sids": ["default", "ab"], "cfg": {}, "ticks": {"default": {"started": st}, "ab": {"started": 1}}, "reviews": {}, "raises": []})
for rz in ["cost_watch", "disk_watch", "cards", "prepare", "passive:ab", "mark:rv", "verify:rv", "disable:rv", "shutdown:default"]:
    round_case({"base": 1, "sids": ["default", "ab", "rv", "cd"], "cfg": {"ab": ["", False], "cd": ["", False], "rv": ["reviewer", "disable" not in rz]},
                "ticks": {}, "reviews": {"rv": {"x": 1}}, "raises": [rz]})
for _ in range(2400):
    sids = r.sample(SIDS, r.randint(0, 5))
    cfg = {s: r.choice([["", True], ["", True], ["", False], ["reviewer", True], ["reviewer", False], "raise", ["steward", True]]) for s in sids}
    ticks = {s: r.choice([{"started": r.choice(STARTED[:8] + [5, -3])}, {"ok": True, "sid": "x"}, "raise", {"started": r.choice(STARTED)}]) for s in sids}
    reviews = {s: r.choice([None, {}, {"ran": 1}, "raise", {"sid": "o", "role": "q"}]) for s in sids}
    raises = [x for x in ["cost_watch", "disk_watch", "cards", "prepare"] + [f"{k}:{s}" for s in sids for k in ("passive", "mark", "verify", "disable", "shutdown")]
              if r.random() < 0.06]
    round_case({"base": r.choice([0, 1, 1, 2, 3, -1, 10]), "sids": sids, "cfg": cfg, "ticks": ticks, "reviews": reviews, "raises": raises})

# ── kapsam ──
need = ["rc:out", "rc:empty", "rc:diag", "rc:remote", "rc:budget_stop", "rc:resolve", "rc:raise_rp", "fn:same", "fn:copy", "fn:diag", "fn:noread",
        "hq:all", "hq:set", "hq:any_true", "cc:stuck", "cc:err_questions", "cc:err_answers", "cc:err_jobs", "cc:err_review", "cc:err_jobs_int",
        "cc:err_review_int", "cc:review", "cc:lesson_pending", "cc:running", "cc:advance", "cc:jobs", "cc:answer", "nm:tick", "nm:tek",
        "due:some", "due:none", "ut:started", "ut:skipped", "ut:run", "utk:called", "utk:diag", "tr:error", "tr:reviewer", "tr:passive",
        "tr:budget0", "tr:int_err", "tr:event"]
missing = [k for k in need if not STATS[k]]
if missing:
    sys.exit(f"kapsanmayan dal: {missing}\n{dict(STATS)}\n{SAMPLE}")
assert set(OUT) == set(OWN), sorted(set(OUT) ^ set(OWN))

dst = os.path.join(env.CRATE, "fixtures", "c8a")
os.makedirs(dst, exist_ok=True)
for name in OWN:
    old = os.path.join(dst, PREFIX + name + ".jsonl.gz")
    if os.path.exists(old):
        os.remove(old)
for name, rows in sorted(OUT.items()):
    with open(os.path.join(dst, PREFIX + name + ".jsonl.gz"), "wb") as raw_f, \
            gzip.GzipFile(fileobj=raw_f, mode="wb", filename="", mtime=0) as f:
        f.write("".join(x + "\n" for x in rows).encode())
print("işlev:", len(OUT), "kayıt:", sum(map(len, OUT.values())), {k: len(v) for k, v in sorted(OUT.items())})
print("dallar:", dict(sorted(STATS.items())))
