#!/usr/bin/env python3
"""C8d dilim 19: `fixtures/jobpoll_golden.json` = Python `jobs_tick` (`poll_jobs` + `_notify_approvals`) adımlarının (`_maintain_owned`, `_sync_tbd_questions`,
`_check_outcomes`, bu sırayla) GERÇEK dosya sonucu: state/questions/log + bildirimler. Girdi: SessionView listesi, projelerin TOBEDECIDED.md
metinleri (gerçek dosya), `outcome_pending`. Rust `tests/tickprep_parity.rs` `run_pre_steps` ile aynı adımları koşar; her adımdan sonra üç
dosya BİREBİR eşit olmalı. Kullanım: `python3 -I parity/tickprep_golden.py`."""
import dataclasses, json, os, shutil, site, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import tbd_questions as tq  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/jobpoll_golden.json")
STEW = sw.STEWARD_DIR
N = [0]
NOW = [1700000000.0]


def token_hex(k):
    N[0] += 1
    return f"{N[0]:0{2 * k}x}"


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = Clock()
sw.secrets = types.SimpleNamespace(token_hex=token_hex)
NOTES = []
ws._notify = lambda cfg, text, click="": NOTES.append(text) or True
ROOT = tempfile.mkdtemp(prefix="jobpoll-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "jobs.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out





from claudeops import steward_jobs as sj  # noqa: E402

sj.time = ws.time
SCRIPT = {}          # yol -> ("ok", status, body) | ("err", kind, msg)
CALLS = []
SERVICES = {"varaka": {"url": "http://127.0.0.1:1", "auth": {"token_file": "/dev/null"}}}


def fake_request_json(svc, method, path, **kw):
    CALLS.append(path)
    r = SCRIPT.get(path)
    if r is None:
        raise sj.ServiceError("unreachable", "erisilemiyor (yok)")
    if r[0] == "err":
        raise sj.ServiceError(r[1], r[2])
    return r[1], r[2]


sj.request_json = fake_request_json
sj.load_services = lambda: dict(SERVICES)
ws._JOBS_BACKGROUND = False
sj.reset_backoff()
JOBS = [
    {"id": 1, "service": "varaka", "project": "p1", "kind": "embed", "state": "queued", "requester": "p1", "last_polled": 0},
    {"id": 2, "service": "varaka", "project": "p1", "kind": "embed", "state": "running", "requester": "p1", "last_polled": 0},
    {"id": 3, "service": "varaka", "project": "p2", "kind": "sql_readonly", "state": "awaiting_approval", "requester": "p2", "last_polled": 0},
    {"id": "a b/4", "service": "ghost", "project": "p1", "kind": "embed", "state": "queued", "requester": "p1", "last_polled": 0},
    {"id": 5, "service": "varaka", "project": "p1", "kind": "embed", "state": "running", "requester": "p1", "last_polled": 0},
    {"id": 6, "service": "varaka", "project": "p1", "kind": "embed", "state": "running", "requester": "p1", "last_polled": 0},
    {"id": 7, "service": "varaka", "project": "p1", "kind": "embed", "state": "running", "requester": "p1", "last_polled": 0},
    {"id": 8, "service": "varaka", "project": "p1", "kind": "embed", "state": "done", "requester": "p1", "last_polled": 0},
]
sj._save_jobs(JOBS, None)
SEED = snap()
SEED_N = N[0]
cfgd = {"sid": "default", "lang": "tr", "brain_name": "degnekci"}
cases = []


def case(name, now, script, force=False, services=None, pre_jobs=None):
    NOW[0] = now
    del NOTES[:]
    del CALLS[:]
    SCRIPT.clear()
    SCRIPT.update(script)
    SERVICES.clear()
    SERVICES.update(services if services is not None else {"varaka": {"url": "http://127.0.0.1:1", "auth": {"token_file": "/dev/null"}}})
    if pre_jobs is not None:
        sj._save_jobs(pre_jobs, None)
    pre = {"jobs.json": snap()["jobs.json"]}
    cfg = sw.Config(mode="act", **cfgd)
    ran = ws.jobs_tick(cfg, force=force)
    cases.append({"name": name, "now": now, "force": force, "services": sorted(SERVICES), "script": {k: list(v) for k, v in script.items()},
                  "pre": pre, "ran": ran, "calls": list(CALLS), "notes": list(NOTES), "files": snap()})


ok = lambda body, status=200: ("ok", status, body)
T = 1700020000.0
case("first_poll_all_kinds", T, {
    "/api/jobs/1": ok({"state": "running", "requester": "p1", "position": 2}),
    "/api/jobs/2": ok({"state": "done", "requester": "p1", "result": {"summary": "bitti"}, "artifacts": [{"name": "a.csv"}, "b"]}),
    "/api/jobs/3": ok({"state": "awaiting_approval", "approval_state": "pending"}),
    "/api/jobs/5": ok({}, 404),
    "/api/jobs/6": ok({"state": "done", "requester": "baska"}),
    "/api/jobs/7": ok({"state": "paused", "wait_reason": "x" * 100}),
})
case("not_due_no_new_approval", T + 2, {})
case("mixed_ok_and_unscripted_unreachable", T + 100, {"/api/jobs/1": ok({"state": "done"}), "/api/jobs/7": ok({"state": "queued"})})
case("service_down_then_backoff", T + 200, {}, pre_jobs=[
    {"id": 11, "service": "varaka", "project": "p1", "kind": "embed", "state": "queued", "requester": "p1", "last_polled": 0},
    {"id": 12, "service": "varaka", "project": "p1", "kind": "embed", "state": "queued", "requester": "p1", "last_polled": 0}])
case("down_within_backoff_skipped", T + 210, {"/api/jobs/11": ok({"state": "running"})})
case("down_again_after_backoff_no_relog", T + 240, {"/api/jobs/11": ("err", "unavailable", "HTTP 503")})
case("recovered_logs_once", T + 400, {"/api/jobs/11": ok({"state": "running"}), "/api/jobs/12": ok({"state": "done", "error_code": "e" * 100, "error": "h" * 500})})
case("force_ignores_interval_and_backoff", T + 401, {"/api/jobs/11": ok({"state": "done"})}, force=True)
case("unregistered_service_only_skipped", T + 500, {}, services={}, pre_jobs=[
    {"id": 21, "service": "varaka", "project": "p1", "kind": "embed", "state": "queued", "requester": "p1", "last_polled": 0}])
# P5-12: servisi olmayan 20 iş sınırı yemez; çalışan serviste sınır 20 deneme
def many(service, n, start):
    return [{"id": start + i, "service": service, "project": "p1", "kind": "embed", "state": "queued", "requester": "p1", "last_polled": 0} for i in range(n)]


case("dead_service_does_not_use_up_the_limit", T + 5000, {"/api/jobs/99": ok({"state": "done", "requester": "p1"})},
     pre_jobs=many("ghost", 20, 30) + many("varaka", 1, 99))
case("limit_counts_tried_jobs", T + 6000, {f"/api/jobs/{i}": ok({"state": "running", "requester": "p1"}) for i in range(200, 225)},
     pre_jobs=many("varaka", 25, 200))
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cfg": cfgd, "seed": SEED, "seed_n": SEED_N, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
