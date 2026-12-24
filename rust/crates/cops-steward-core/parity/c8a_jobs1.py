#!/usr/bin/env python3
"""C8a dilimi `jobs1`: `py/claudeops/steward_jobs.py` saf kısmının İLK yarısının (kayıt, uzak yanıt, iletim, yoklama
zamanlaması) beklenen çıktıları GERÇEK Python'dan.

Girdiler burada yazılır: elle kenar durumları (boş girdi, eksik anahtar, yanlış tipli alan; eşikler:
`DELIVER_MAX_ATTEMPTS`, `JOB_POLL_SECONDS`/`JOB_POLL_FAST_SECONDS` sınırı, `SUMMARY_CHARS`/`ERROR_CHARS`/500/48/80
kırpmaları, 10 çıktı; `created_at` sıralaması: eşit anahtar, -0.0, sonsuz, Unicode rakam; tembel sıralama ve
`pending_stage`), Python testlerinin (`test_steward_jobs`, `test_steward_audit_p9`, `test_tmux_send_raw_semicolon`)
sahneleri, tohumlu rastgele sahneler ve GERÇEK `save_record`/`update_records`/`mark_delivered`/`mark_attempt` ile
kayıtları tick'ten tick'e taşıyan zincirler (yalıtılmış durum dizininde). Çıktı
`fixtures/c8a/steward_jobs.<işlev>.jsonl.gz` (satır biçimi `harness::Case`; Python istisnası `{"__error__": sınıf,
"msg": ileti}`). İkinci yarı (`jobs2`) aynı öneki kullanacağı için YALNIZ bu üreticinin işlevlerinin dosyaları silinip
yeniden yazılır (`OWN`). Ağ ve `~/.claude` yok (`env.isolate`).

Taşınmayan (üretici kullanmaz): `created_at` anahtarı NaN olan iki ya da daha çok işin sıralanması (Python sonucu timsort'un
karşılaştırma sırasına bağlı; Rust `BadValue`), i64 dışı tam sayılar ve 9.2e18 üstü ondalıklar (`int()`/`str()`).
Kullanım: `python3 -I parity/c8a_jobs1.py`.
"""
import collections, dataclasses, gzip, json, os, random, sys

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
env.isolate()
from claudeops import steward as sw, steward_jobs as sj  # noqa: E402

PREFIX = "steward_jobs."
NOW = 1_800_000_000.0
OWN = ["consts", "find_job", "is_open", "is_known_state", "new_record", "job_view", "_approval_state", "apply_remote",
       "requester_mismatch", "pending_stage", "plan_job_deliveries", "build_job_message", "job_interval", "due_jobs"]
LIMIT = {"find_job": 2500, "is_open": 800, "is_known_state": 300, "new_record": 600, "job_view": 2500,
         "_approval_state": 1500, "apply_remote": 5000, "requester_mismatch": 800, "pending_stage": 4000,
         "plan_job_deliveries": 6000, "build_job_message": 4000, "job_interval": 500, "due_jobs": 4000}
OUT, SEEN, STATS = {}, set(), collections.Counter()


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
    assert name in OWN, name
    before = json.loads(json.dumps(enc(args), allow_nan=False))
    try:
        ret = fn()
    except Exception as e:  # noqa: BLE001
        ret = {"__error__": type(e).__name__, "msg": str(e)}
    line = json.dumps({"args": before, "ret": enc(ret), "now": NOW}, ensure_ascii=False, separators=(",", ":"),
                      allow_nan=False)
    rows = OUT.setdefault(name, [])
    if line not in SEEN and len(rows) < LIMIT.get(name, 10 ** 9):
        SEEN.add(line)
        rows.append(line)
    return ret


def err(r):
    return isinstance(r, dict) and "__error__" in r


# ── sarmalar: çağrı + vektör + dal sayımı ──
def find(jobs, job_id, service=None):
    args = {"jobs": jobs, "job_id": job_id}
    if service is not None:
        args["service"] = service
    r = add("find_job", args, lambda: sj.find_job(jobs, job_id) if service is None else sj.find_job(jobs, job_id, service))
    STATS["find:" + ("hit" if r is not None else "miss")] += 1
    return r


def opened(job):
    r = add("is_open", {"job": job}, lambda: sj.is_open(job))
    STATS["open:" + str(r)] += 1


def known(state):
    r = add("is_known_state", {"state": state}, lambda: sj.is_known_state(state))
    STATS["known:" + str(r)] += 1


def newrec(service, rid, project, kind, state, key, now):
    args = {"service": service, "remote_id": rid, "project": project, "kind": kind, "state": state, "idem_key": key,
            "now": now}
    add("new_record", args, lambda: sj.new_record(service, rid, project, kind, state, key, now))
    STATS["new_record"] += 1


def view_of(j):
    r = add("job_view", {"j": j}, lambda: sj.job_view(j))
    STATS["view:" + ("note" if "note" in r else "plain")] += 1


def appr(remote):
    r = add("_approval_state", {"remote": remote}, lambda: sj._approval_state(remote))
    STATS["appr:" + ("set" if r else "empty")] += 1


def apply(rec, remote, now=NOW):
    r = add("apply_remote", {"rec": rec, "remote": remote, "now": now}, lambda: sj.apply_remote(rec, remote, now))
    STATS["apply:state_change"] += "updated_at" in r
    STATS["apply:same_state"] += "state" in r and "updated_at" not in r
    STATS["apply:artifacts"] += "artifacts" in r
    STATS["apply:position"] += "position" in r
    res = remote.get("result")
    if isinstance(res, dict) and res and not str(res.get("summary") or ""):
        STATS["apply:summary_json"] += 1
    elif "result_summary" in r:
        STATS["apply:summary_str"] += 1
    return r


def mism(rec, remote):
    r = add("requester_mismatch", {"rec": rec, "remote": remote}, lambda: sj.requester_mismatch(rec, remote))
    STATS["mism:" + str(r)] += 1
    return r


def stage(job):
    r = add("pending_stage", {"job": job}, lambda: sj.pending_stage(job))
    STATS["stage:" + ("error" if err(r) else (r or "none"))] += 1
    return r


def plan(views, jobs, state=None, planned=(), projects=None, world=None, limit=3, now=NOW, omit_limit=False):
    projects = PROJ if projects is None else projects
    state = {} if state is None else state
    planned = list(planned)
    args = {"views": views, "projects": projects, "jobs": jobs, "planned": planned, "state": state, "now": now,
            "world": world}
    if not omit_limit:
        args["limit"] = limit
    ret = add("plan_job_deliveries", args,
              lambda: sj.plan_job_deliveries(views, projects, jobs, planned, state, now, world)
              if omit_limit else sj.plan_job_deliveries(views, projects, jobs, planned, state, now, world, limit))
    if err(ret):
        STATS["plan:error"] += 1
    elif ret[0]:
        STATS["plan:sent"] += 1
        STATS["plan:multi"] += len(ret[0]) > 1
        STATS["plan:approval"] += any(a.payload["stage"] == "approval" for a in ret[0])
    else:
        STATS["plan:none"] += 1
    return ret


def msg(job, stg, lang=None):
    args = {"job": job, "stage": stg}
    if lang is not None:
        args["lang"] = lang
    r = add("build_job_message", args,
            lambda: sj.build_job_message(job, stg) if lang is None else sj.build_job_message(job, stg, lang))
    if err(r):
        STATS["msg:error"] += 1
    else:
        STATS["msg:" + ("approval" if stg == "approval" else "result")] += 1
        STATS["msg:artifacts"] += "/artifacts/" in r


def interval_of(j):
    r = add("job_interval", {"j": j}, lambda: sj.job_interval(j))
    STATS["interval:" + ("slow" if r == sj.JOB_POLL_SECONDS else "fast")] += 1


def due(jobs, now, interval=None, force=None):
    args = {"jobs": jobs, "now": now}
    kw = {}
    if interval is not None:
        args["interval"] = kw["interval"] = interval
    if force is not None:
        args["force"] = kw["force"] = force
    r = add("due_jobs", args, lambda: sj.due_jobs(jobs, now, **kw))
    STATS["due:" + ("error" if err(r) else ("some" if r else "none"))] += 1
    return r


P = sw.Project
PROJ = {"mkt": P(name="mkt"), "kitap": P(name="kitap"), "5": P(name="5")}


def view(name="mkt", **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0, last_activity=NOW - 600)
    base.update(kw)
    return sw.SessionView(name=name, **base)


def job(jid=100, project="mkt", state="done", **kw):
    return dict({"id": jid, "service": "varaka", "project": project, "requester": project, "kind": "noop",
                 "state": state, "created_at": NOW - 100, "last_polled": 0.0, "delivered": False,
                 "idempotency_key": "k", "result_summary": "", "notified": [], "attempts": 0}, **kw)


add("consts", {}, lambda: {
    "OPEN_STATES": list(sj.OPEN_STATES), "RETRYABLE_STATES": list(sj.RETRYABLE_STATES),
    "TERMINAL_STATES": list(sj.TERMINAL_STATES), "JOB_POLL_SECONDS": sj.JOB_POLL_SECONDS,
    "JOB_POLL_FAST_SECONDS": sj.JOB_POLL_FAST_SECONDS, "POLL_MAX_PER_RUN": sj.POLL_MAX_PER_RUN,
    "HTTP_TIMEOUT": sj.HTTP_TIMEOUT, "SUBMIT_TIMEOUT": sj.SUBMIT_TIMEOUT, "SUMMARY_CHARS": sj.SUMMARY_CHARS,
    "ERROR_CHARS": sj.ERROR_CHARS, "MAX_FILES": sj.MAX_FILES, "BACKOFF_BASE": sj.BACKOFF_BASE,
    "BACKOFF_MAX": sj.BACKOFF_MAX, "DELIVER_MAX_ATTEMPTS": sj.DELIVER_MAX_ATTEMPTS, "DEFAULT_SERVICE": sj.DEFAULT_SERVICE})

# ── find_job ──
FJOBS = [{"id": 5, "service": "varaka"}, {"id": "5", "service": "other"}, {"id": 5.0, "service": "varaka"},
         {"service": "varaka"}, {"id": None}, {"id": True, "service": 5}, {"id": [1, "a"]}, {"id": {"a": 1}},
         {"id": "ç", "service": "VARAKA"}, {"id": 1e16}, {"id": -0.0}, {"id": "None", "service": "varaka"},
         {"id": "True"}, {"id": 17, "service": "varaka"}, {"id": 17, "service": "other"}, {}]
IDS = [5, "5", 5.0, "5.0", None, "None", True, "True", [1, "a"], "[1, 'a']", {"a": 1}, "{'a': 1}", "ç", 1e16, "1e+16",
       -0.0, "-0.0", 0, "x", 17, "17", 1, False]
for jid in IDS:
    for svc in (None, "", "varaka", "other", "VARAKA", "5"):
        find(FJOBS, jid, svc)
        find(FJOBS[::-1], jid, svc)
find([], 5)
find([], 5, "varaka")
find([{"id": 5}], 5, "varaka")

# ── is_open / is_known_state / job_interval ──
STATES = [None, "", "done", "failed", "cancelled", "lost", "awaiting_approval", "queued", "running", "paused", "retrying",
          "DONE", " done", "done ", 0, 1, True, False, [], ["done"], {}, {"a": 1}, 1.5, "ç", "awaiting_approval "]
for s in STATES:
    opened({"state": s})
    opened({"state": s, "delivered": True})
    known(s)
    interval_of({"state": s})
    interval_of({"state": s, "last_polled": 5})
opened({})
interval_of({})

# ── new_record ──
for rid in (100, "abc", 1.5, None, True, [1], {"a": 1}, 0, "", -0.0, 1e16):
    for state in ("queued", "awaiting_approval", "done", ""):
        newrec("varaka", rid, "mkt", "embed", state, "cops:default:mkt:abc", NOW)
for now in (0.0, -1.0, 1.5, NOW, 1e16):
    newrec("", 7, "", "", "", "", now)
    newrec("other", 7, "ç proje", "sql_readonly", "running", "k:r1", now)

# ── job_view ──
EMPTYISH = [None, "", [], 0, 0.0, False, {}, " ", [None], [""], [[]], "x", 5, True, {"a": 1}, [1, 2]]
for v in EMPTYISH:
    for k in ("id", "state", "artifacts", "result_summary", "position", "error", "wait_reason", "approval_state"):
        view_of({k: v})
    view_of({k: v for k in ("id", "service", "project", "kind", "created_at", "last_polled", "delivered",
                            "idempotency_key", "error_code")})
for s in STATES:
    view_of(job(state=s))
    view_of(job(state=s, artifacts=["a.json"], approval_state="pending", position=0, wait_reason="slot", error="e",
                error_code="c", extra="x", open="eski", note="eski", notified=["awaiting_approval"], attempts=3))
view_of({})
view_of({"open": True, "note": "x", "requester": "mkt", "notified": [1]})

# ── _approval_state ──
APPR = [{}, {"approval_state": "pending"}, {"approval_state": ""}, {"approval_state": 0, "approval": "x"},
        {"approval": {"state": "approved"}}, {"approval": {"approval_state": "rejected"}},
        {"approval": {"state": "", "approval_state": "y"}}, {"approval": {"state": 0, "approval_state": 0}},
        {"approval": {}}, {"approval": []}, {"approval": [1]}, {"approval": "raw"}, {"approval": 5}, {"approval": True},
        {"approval": False}, {"approval_state": "a", "approval": {"state": "b"}}, {"approval_state": [1, 2]},
        {"approval_state": {"k": "v"}}, {"approval": {"state": {"nested": 1}}}, {"approval_state": 1.5},
        {"approval": None}, {"approval_state": None, "approval": {"state": None, "approval_state": "z"}},
        {"approval_state": True}, {"approval": {"state": [None]}}, {"approval_state": "ç\nx"}]
for r in APPR:
    appr(r)

# ── apply_remote ──
RECS = [{"state": "queued"}, {"state": "done"}, {}, {"state": 5}, {"state": "5"},
        {"id": 1, "service": "varaka", "state": "awaiting_approval", "attempts": sj.DELIVER_MAX_ATTEMPTS, "notified": []},
        {"state": "True"}, {"state": "['a']"}, {"state": None}]
REMOTES = [{}, {"state": "done"}, {"state": "queued"}, {"state": ""}, {"state": None}, {"state": 0}, {"state": 5},
           {"state": True}, {"state": ["a"]}, {"state": {"a": 1}}, {"state": "yeni_durum"}, {"state": "awaiting_approval"},
           {"state": 1.5}, {"state": "5"}, {"state": False}]
RESULTS = [{"summary": "ok"}, {"summary": ""}, {"summary": "", "files": [1, 2.5, None, True, "é\n\"\\", {"x": -0.0}]}, {},
           {"summary": 0, "n": 1e16}, {"summary": "x" * 5000}, {"a": "ç" * 600}, "metin", "", 0, 7, [1, 2], [], True,
           None, {"summary": ["l"]}, {"summary": {"k": 1}}, {"\x01ctl": "\t\b\f\x1f\x7f\u2028"},
           {"summary": None, "files": [], "n": 0.0001, "big": 123456789012345678}, {"s": "😀" * 300}, 1.5,
           "y" * 2500, {"summary": "ğ" * 2001}, {"nested": {"a": [{"b": None}]}, "t": False}]
for rec in RECS:
    for rm in REMOTES:
        apply(rec, rm)
for res in RESULTS:
    apply({"state": "queued"}, {"state": "done", "result": res})
    apply({}, {"result": res})
for ec in ("x" * 100, "E" * 48, 5, True, [1], "", None, 0, {"a": 1}, "ç" * 49):
    apply({"state": "running"}, {"state": "failed", "error_code": ec, "error": ec})
for e in ("e" * 500, "e" * 400, "ğ" * 401, {"a": 1}, 1.5, False):
    apply({"state": "running"}, {"error": e})
ARTS = [[{"name": "a.json"}, "b", 5, None, {"x": 1}, ["n"], {"name": None}, {"name": 5}], [f"f{i}" for i in range(12)],
        [{"name": f"r{i}.sql"} for i in range(11)], [], "str", {"name": "x"}, 5, None, [""], [{"name": ""}],
        [1.5, True, False, {"name": {"k": "v"}}], [{"name": "ç"}] * 10]
for a in ARTS:
    apply({"state": "running"}, {"state": "done", "artifacts": a})
for pos in (0, None, 3, "x", [], False, 1.5, {}):
    apply({"state": "queued"}, {"state": "queued", "position": pos})
    apply({"state": "queued"}, {"position": pos, "wait_reason": pos})
for wr in ("w" * 200, "", 0, 5, "ç" * 81, ["slot"], True):
    apply({"state": "queued"}, {"wait_reason": wr})
for r in APPR:
    apply({"state": "awaiting_approval"}, dict(r, state="awaiting_approval"))
apply({"state": "done"}, {"state": "done", "result": {"summary": "s"}, "error_code": "c", "error": "e",
                          "approval_state": "approved", "artifacts": ["a"], "position": 1, "wait_reason": "w",
                          "requester": "x", "bilinmeyen": 1})
for t in (0.0, -1.0, 1e16, NOW + 0.5):
    apply({"state": "queued"}, {"state": "running"}, t)

# ── requester_mismatch ──
for rr in ("mkt", None, "", 5, "MKT", ["mkt"]):
    rec = {} if rr is None else {"requester": rr}
    for mr in ("mkt", "baskasi", "", None, 5, ["mkt"], True, "MKT", "missing"):
        mism(rec, {} if mr == "missing" else {"requester": mr})

# ── pending_stage ──
# test_tmux_send_raw_semicolon / test_steward_audit_p9 sahneleri
R = {"id": 1, "service": "varaka", "state": "awaiting_approval", "attempts": sj.DELIVER_MAX_ATTEMPTS, "notified": []}
stage(R)
R2 = dict(R)
R2.update(apply(R, {"state": "done"}, 100.0))
stage(R2)
apply(R2, {"state": "done"}, 101.0)
for st in ("running", "done", "queued", "paused", "retrying"):
    stage(sj.new_record("varaka", 17, "mkt", "noop", st, "idem", NOW))
DELIV = [True, False, 1, 0, "x", "", [], [0], None, {}, {"a": 1}, 0.5]
ATT = [None, 0, 4, 5, 6, "5", " 4 ", "4.0", "abc", 4.9, 5.0, True, [1], {}, {"a": 1}, -1, "٥", "inf", "", "1_0", 0.0,
       [], "nan", 4.999]
NOTI = [None, [], ["awaiting_approval"], ["x"], "awaiting_approval", "xawaiting_approvalx", "awaiting", "",
        {"awaiting_approval": 1}, {"x": 1}, {}, 0, 5, True, 1.5, False, [["awaiting_approval"]], [None],
        ["AWAITING_APPROVAL"], ["awaiting_approval", 5]]
PSTATES = list(sj.TERMINAL_STATES) + ["awaiting_approval", "queued", "running", "", None, 5, ["done"], {"done": 1},
                                      "Done", "paused"]
for d in DELIV:
    for a in ATT:
        stage({"delivered": d, "attempts": a, "state": "done"})
        stage({"delivered": d, "attempts": a, "state": "awaiting_approval", "notified": 5})
for a in ATT:
    for s in PSTATES:
        stage({"attempts": a, "state": s})
for n in NOTI:
    for s in ("awaiting_approval", "done", "queued", None):
        stage({"state": s, "notified": n})
        stage({"state": s, "notified": n, "attempts": "abc"})
stage({})

# ── build_job_message ──
MSTATES = ["done", "failed", "cancelled", "lost", "queued", "", None, 5, True, 1.5, ["x"], {"a": 1}, {}, [],
           "awaiting_approval", "ç", 0]
MARTS = [["a", "b"], ["a"] * 12, [], "abcdefghijklmn", "ab", [1], ["a", None], {"a": 1}, {}, 5, True, 0,
         [{"name": "x"}], ["ç", "😀"], None, "", [""], ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", 5]]
SUMS = ["ok", "x" * 2500, 5, ["a"], "", None, "çok\nsatır", {"k": "v"}, True, 0]
ERRS = [("E", ""), ("", "msg"), ("E", "msg"), (5, None), (None, None), (0, "m"), ([1], {"a": 1}), ("gate_regression",
        "fark var"), (True, False), ("", "")]
IDS_M = [100, "abc", None, 1.5, True, [1], "", 0]
KINDS = ["embed", "", None, 0, ["k"], "sql_readonly"]
SVCS = ["varaka", "", None, "other", 5]
LANGS = [None, "tr", "en", "EN", "", "de"]
for s in MSTATES:
    for stg in ("approval", "result", "", "x"):
        for lang in (None, "en"):
            msg({"id": 7, "kind": "embed", "state": s}, stg, lang)
for a in MARTS:
    for stg in ("result", "approval"):
        msg(job(state="done", artifacts=a), stg)
        msg(job(state="failed", artifacts=a, error="e"), stg, "en")
for sm in SUMS:
    msg(job(result_summary=sm), "result")
    msg(job(result_summary=sm), "result", "en")
for ec, e in ERRS:
    msg(job(state="failed", error_code=ec, error=e), "result")
    msg(job(state="failed", error_code=ec, error=e), "result", "en")
for jid in IDS_M:
    for k in KINDS:
        for svc in SVCS:
            j = {"state": "done", "kind": k, "service": svc}
            if jid is not None:
                j["id"] = jid
            msg(j, "result")
            msg(j, "approval", "en")
for lang in LANGS:
    msg(job(state="lost", artifacts=["a"], result_summary="s", error_code="not_found"), "result", lang)
    msg(job(state="awaiting_approval", kind="embed"), "approval", lang)
msg({}, "result")
msg({}, "approval")

# ── due_jobs ──
# test_steward_jobs.TestPoll.test_due_interval_is_per_state_and_finished_counted
J_RUN = {"id": 1, "state": "running", "last_polled": 100.0}
J_APPR = {"id": 2, "state": "awaiting_approval", "last_polled": 100.0}
due([J_RUN, J_APPR], 106.0)
due([J_RUN, J_APPR], 146.0)
due([J_RUN, J_APPR], 106.0, interval=60)
due([], NOW)
due([], NOW, 5, True)
LPS = [100.0, None, 0, "100", "abc", [1], True, "nan", "inf", "-inf", "1_000", "", {}, {"a": 1}, 100, -0.0, "١٠٠", 1e16]
DSTATES = ["running", "awaiting_approval", "queued", "done", "", None, "paused", 5]
for lp in LPS:
    for s in DSTATES:
        for now in (100.0, 104.9, 105.0, 106.0, 144.9, 145.0, 146.0, NOW):
            due([{"id": 1, "state": s, "last_polled": lp}], now)
        for iv in (0, 60, 5.0, -1, 0.5):
            due([{"id": 1, "state": s, "last_polled": lp}], 150.0, iv)
        due([{"id": 1, "state": s, "last_polled": lp}], 100.0, None, True)
        due([{"id": 1, "state": s, "last_polled": lp}], 100.0, 60, True)
        due([{"id": 1, "state": s, "last_polled": lp}], 100.0, None, False)
due([{"state": "running"}, {"state": "done", "last_polled": "abc"}, {"state": "queued", "last_polled": "abc"}], 200.0)
due([{"state": "running", "last_polled": 1}, {"state": "queued", "last_polled": [1]}], 200.0, None, True)

# ── plan_job_deliveries: test_steward_jobs.TestDeliver sahneleri + kenarlar ──
V = view
plan([V()], [job()])
plan([V()], [job()], omit_limit=True)
plan([V()], [])
plan([], [], {"last_directive_at": 5})
plan([V()], [job(state="awaiting_approval")])
plan([V()], [job(state="awaiting_approval", notified=["awaiting_approval"])])
plan([V()], [job(state="running")])
plan([V()], [job(delivered=True)])
plan([V()], [job(attempts=sj.DELIVER_MAX_ATTEMPTS)])
for v in (V(busy=True), V(subagent_active=True), V(subagent_unknown=True), V(running=False), V(busy=None),
          V(subagent_active=True, shell_only_stale=True), V(subagent_unknown=True, shell_only_stale=True),
          V("mkt_1", blueprint="mkt"), V("mkt-2"), V("degnekci")):
    plan([v], [job()])
plan([], [job()])
plan([V()], [job()], planned=[sw.Action("directive", "mkt", "x", {})])
plan([V()], [job()], planned=[sw.Action("directive", "kitap", "x", {})])
for proj in ("yok", "", None, 5, "5", "MKT", ["mkt"], {"a": 1}, True):
    plan([V(), V("5"), V("True")], [job(project=proj)], projects=dict(PROJ, **{"True": P(name="True")}))
for jid in (100, None, "x", [1], 1.5):
    for svc in ("varaka", None, 5):
        j = job(service=svc)
        if jid is None:
            del j["id"]
        else:
            j["id"] = jid
        plan([V()], [j])
# sıralama ve limit
VM = [V("mkt"), V("kitap"), V("5")]
CREATED = [3, 1, 2, 1, None, -0.0, 0, "inf", "-inf", "1_000", True, " 2 ", "١", 1e16, 2.5, "", False]
JM = [job(100 + i, project=["mkt", "kitap", "5"][i % 3], created_at=c) for i, c in enumerate(CREATED)]
for limit in (-1, 0, 1, 2, 3, 9):
    plan(VM, JM, limit=limit)
    plan(VM, JM[::-1], limit=limit)
    plan(VM, [job(i, created_at=c) for i, c in enumerate(CREATED)], limit=limit)
    plan(VM, [job(1, created_at=1), job(2, created_at=1, project="kitap"), job(3, created_at=0, project="kitap")],
         limit=limit)
# tek NaN anahtarı (karşılaştırma yok) ve sıralanmayan limit
plan(VM, [job(created_at="nan")])
plan(VM, [job(created_at="nan"), job(2, created_at="nan")], limit=0)
plan(VM, [job(created_at="nan"), job(2, created_at=1)], limit=-1)
# bozuk anahtar: limit > 0'da hata, limit <= 0'da okunmaz
for bad in ([1], "abc", {"a": 1}, "1.2.3", "1,5"):
    for limit in (0, 1, 3):
        plan(VM, [job(created_at=1), job(2, created_at=bad)], limit=limit)
        plan(VM, [job(created_at=bad)], limit=limit)
# tembel pending_stage: limit'e ulaşılınca sonraki bozuk kayıt okunmaz
BADJ = job(200, project="x", created_at=NOW, attempts="abc")
for limit in (1, 2):
    plan(VM, [job(1, created_at=1), BADJ], limit=limit)
    plan([V(busy=True), V("kitap")], [job(1, created_at=1), BADJ], limit=limit)
    plan(VM, [job(1, created_at=1), job(2, project="kitap", created_at=2), BADJ], limit=limit)
    plan(VM, [BADJ, job(1, created_at=NOW + 1)], limit=limit)
plan(VM, [job(1, created_at=1, notified=5, state="awaiting_approval")], limit=1)
plan(VM, [job(1, created_at=1, project="mkt"), job(2, created_at=2, project="mkt"), job(3, created_at=3, project="kitap")],
     limit=9)
# last_directive_at
for lda in (5, "ab", [1], {"x": 1}, None, 0, "", [], True, {"mkt": "q"}):
    plan([V()], [job()], {"last_directive_at": lda})
    plan([], [job()], {"last_directive_at": lda})
    plan([V()], [job(state="running")], {"last_directive_at": lda})
# faz/dünya: sahiplik süzgeci (test_only_the_owner_delivers)
for ph in ("paused", "done", "planned", ""):
    plan([V()], [job()], projects={"mkt": P(name="mkt", phase=ph)})
plan([V()], [job()], projects={})
for world in (sw.World(), sw.World(owners={"mkt": "default"}), sw.World(sid="kitap", owners={"mkt": "default"}),
              sw.World(owners={"mkt": "default"}, conflicts=frozenset({"mkt"})),
              sw.World(owners={"mkt": "default"}, owned={"mkt": "mkt-2"}),
              sw.World(owners={"mkt": "default"}, owned={"mkt": "mkt"}),
              sw.World(owners={"mkt": "default"}, brains={"mkt": "default"}),
              sw.World(owners={"mkt": "default"}, services={"mkt": {"match": "exact"}})):
    for v in (V(), V("mkt-2", blueprint="mkt"), V("mkt-2")):
        plan([v], [job()], world=world)

# ── tohumlu rastgele sahneler ──
RSTATES = ["done", "failed", "cancelled", "lost", "awaiting_approval", "queued", "running", "paused", "", None, 5]
RPROJ = ["mkt", "mkt", "kitap", "5", "yok", "", None]
RVIEWS = ["mkt", "mkt-2", "kitap", "5", "yok", "degnekci"]
RCREATED = [NOW - 100, NOW - 50, NOW - 50, NOW, None, 0, "inf", "1_000", True, -0.0, 1.5]
RCREATED_BAD = [[1], "abc", {"a": 1}]
RATT = [0, 0, 0, 1, 4, 5, 6, None, "3", True]
RATT_BAD = ["abc", [1], "4.5"]
RNOTI = [[], [], ["awaiting_approval"], None, "awaiting_approval", {"awaiting_approval": 1}, ["x"]]
RNOTI_BAD = [5, True, 1.5]


def rnd_job(r, i):
    j = {"id": r.choice([100 + i, 100 + i, str(100 + i), None, 100 + i + 0.5]), "service": r.choice(["varaka"] * 4 + ["other", None, ""]),
         "project": r.choice(RPROJ), "kind": r.choice(KINDS), "state": r.choice(RSTATES),
         "created_at": r.choice(RCREATED), "last_polled": r.choice([0.0, NOW - 3, NOW - 6, NOW - 50, None, "abc" if r.random() < 0.05 else 1]),
         "delivered": r.random() < 0.2, "notified": r.choice(RNOTI), "attempts": r.choice(RATT)}
    if r.random() < 0.3:
        j["result_summary"] = r.choice(SUMS)
    if r.random() < 0.3:
        j["error_code"], j["error"] = r.choice(ERRS)
    if r.random() < 0.3:
        j["artifacts"] = r.choice(MARTS)
    if r.random() < 0.02:
        j["created_at"] = r.choice(RCREATED_BAD)
    if r.random() < 0.02:
        j["attempts"] = r.choice(RATT_BAD)
    if r.random() < 0.02:
        j["notified"] = r.choice(RNOTI_BAD)
    for k in [k for k in list(j) if r.random() < 0.04]:
        del j[k]
    return j


def rnd_remote(r, j=None):
    rm = {}
    if r.random() < 0.85:
        rm["state"] = r.choice(["done", "failed", "cancelled", "awaiting_approval", "queued", "running", "paused", "",
                                None] + ([j.get("state")] * 3 if j else []))
    if r.random() < 0.5:
        rm["result"] = r.choice(RESULTS)
    if r.random() < 0.2:
        rm["error_code"] = r.choice(["c", "x" * 60, 5, ""])
    if r.random() < 0.2:
        rm["error"] = r.choice(["e", "e" * 450, None])
    if r.random() < 0.3:
        rm.update(r.choice(APPR))
    if r.random() < 0.3:
        rm["artifacts"] = r.choice(ARTS)
    if r.random() < 0.2:
        rm["position"] = r.choice([0, 1, None, "x"])
    if r.random() < 0.2:
        rm["wait_reason"] = r.choice(["slot", "", "w" * 90])
    if r.random() < 0.15:
        rm["requester"] = r.choice(["mkt", "baskasi", "", None, (j or {}).get("requester")])
    return rm


def rnd_view(r):
    return sw.SessionView(name=r.choice(RVIEWS), running=r.random() < 0.9, cwd="/w", cli=r.choice(["claude"] * 5 + ["ucli"]),
                          busy=r.choice([False] * 6 + [True, None]), tmux=True, started_at=1.0, last_activity=NOW - 600,
                          subagent_active=r.random() < 0.08, subagent_unknown=r.random() < 0.06,
                          shell_only_stale=r.random() < 0.3, blueprint=r.choice([None] * 4 + ["", "mkt", "kitap"]))


def rnd_projects(r):
    return {n: P(name=n, phase=r.choice(["planned"] * 4 + ["paused", "done"])) for n in ("mkt", "kitap", "5")
            if r.random() < 0.85}


def rnd_world(r):
    if r.random() < 0.6:
        return None
    sid = r.choice(["default", "kitap"])
    other = "kitap" if sid == "default" else "default"
    return sw.World(sid=sid, owners={n: r.choice([sid, sid, sid, other, ""]) for n in ("mkt", "kitap", "5") if r.random() < 0.9},
                    conflicts=frozenset(n for n in ("mkt",) if r.random() < 0.08), brains={"degnekci": sid},
                    owned={n: r.choice(["", n, n + "-2"]) for n in ("mkt",) if r.random() < 0.2})


def rnd_state(r):
    st = {}
    if r.random() < 0.4:
        st["last_directive_at"] = {r.choice(["mkt", "x"]): NOW - 10}
    if r.random() < 0.03:
        st["last_directive_at"] = r.choice([5, "ab", [1], True])
    if r.random() < 0.2:
        st["x"] = 1
    return st


r = random.Random(808_080)
for _ in range(2500):
    jobs = [rnd_job(r, i) for i in range(r.choice([0, 1, 1, 2, 3, 5, 8]))]
    ret = plan([rnd_view(r) for _ in range(r.choice([0, 1, 1, 2, 3]))], jobs, rnd_state(r),
               [] if r.random() < 0.85 else [sw.Action("directive", r.choice(RVIEWS))], rnd_projects(r), rnd_world(r),
               r.choice([1, 1, 3, 3, 0, 2, 9]))
    if not err(ret):
        for a in ret[0]:
            j = find(jobs, a.payload["job_id"], a.payload["service"] or "")
            if j is not None:
                msg(j, a.payload["stage"], r.choice([None, "tr", "en"]))
    for j in jobs[:2]:
        stage(j)
        view_of(j)
        opened(j)
        rm = rnd_remote(r, j)
        if not mism(j, rm):
            upd = apply(j, rm, NOW + r.choice([0, 1, 50]))
            j2 = dict(j, **upd)
            stage(j2)
            msg(j2, r.choice(["result", "approval"]), r.choice([None, "en"]))
        appr(rm)
    due(jobs, NOW + r.choice([0, 4, 5, 6, 44, 45, 46, 1000]), r.choice([None, None, None, 0, 60]),
        r.choice([None, None, False, True]))
    if jobs:
        find(jobs, r.choice(jobs).get("id"), r.choice(["", "varaka", "other"]))


# ── zincirler: GERÇEK kayıt G/Ç'si ile işler tick'ten tick'e taşınır (yalıtılmış durum dizini) ──
def chain(seed, steps=10):
    cr = random.Random(seed)
    paths = sw.paths_for("default")
    sj._save_jobs([], paths)
    state, t = {}, NOW
    for k in range(cr.choice([1, 2, 3, 4])):
        sj.save_record(sj.new_record(cr.choice(["varaka", "varaka", "other"]), 100 + k, cr.choice(["mkt", "kitap", "yok"]),
                                     cr.choice(["noop", "embed"]), cr.choice(["awaiting_approval", "queued", "running"]),
                                     f"k{k}", t + cr.choice([0, 0, 5, -5])), paths)
    projects = {"mkt": P(name="mkt"), "kitap": P(name="kitap")}
    views = [V("mkt"), V("kitap")]
    for _ in range(steps):
        t += cr.choice([1, 5, 6, 30, 46, 300])
        jobs = sj.load_jobs(paths)
        got = due(jobs, t, None, cr.random() < 0.1)
        updates = {}
        for j in ([] if err(got) else got):
            rm = rnd_remote(cr, j)
            if mism(j, rm):
                updates[(str(j.get("service")), str(j.get("id")))] = {"last_polled": t}
                continue
            updates[(str(j.get("service")), str(j.get("id")))] = apply(j, rm, t)
        sj.update_records(updates, paths)
        jobs = sj.load_jobs(paths)
        for v in views:
            v.busy = cr.random() < 0.2
        ret = plan(views, jobs, state, projects=projects, limit=cr.choice([1, 2, 3]), now=t)
        for j in jobs:
            stage(j)
            view_of(j)
        if err(ret):
            continue
        state = ret[1]
        for a in ret[0]:
            j = find(jobs, a.payload["job_id"], a.payload["service"])
            if j is not None:
                msg(j, a.payload["stage"], cr.choice(["tr", "en"]))
            if cr.random() < 0.7:
                sj.mark_delivered(a.payload["job_id"], a.payload["service"], a.payload["stage"], t, paths)
            else:
                sj.mark_attempt(a.payload["job_id"], a.payload["service"], paths)


for seed in range(40):
    chain(seed)

# NP-9: artifact adı 120 karakter (sona eklenir: önceki rastgele akış kaymasın)
apply({"state": "running"}, {"state": "done", "artifacts": ["ç" * 119 + "xyz", {"name": "n" * 500}, "a" * 120,
                                                             {"name": "b" * 121}]})

need = ["find:hit", "find:miss", "open:True", "open:False", "known:True", "known:False", "new_record", "view:note",
        "view:plain", "appr:set", "appr:empty", "apply:state_change", "apply:same_state", "apply:artifacts",
        "apply:position", "apply:summary_json", "apply:summary_str", "mism:True", "mism:False", "stage:result",
        "stage:approval", "stage:none", "stage:error", "plan:sent", "plan:none", "plan:error", "plan:multi",
        "plan:approval", "msg:approval", "msg:result", "msg:error", "msg:artifacts", "interval:slow", "interval:fast",
        "due:some", "due:none", "due:error"]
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
