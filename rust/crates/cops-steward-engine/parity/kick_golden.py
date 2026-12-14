#!/usr/bin/env python3
"""C8d dilim 23: `fixtures/kick_golden.json` = Python `_kick_delivery` KARARININ (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/kick_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="kick-")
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

TICKS = []
ws.tick_once = lambda trigger, sid="default", **kw: TICKS.append((trigger, sid)) or {}
cases = []


def case(name, now, jobs, mode="act", enabled=True):
    sj._save_jobs(jobs, None)
    cfg = sw.Config(mode=mode, enabled=enabled, **{"sid": "default", "lang": "tr", "brain_name": "degnekci"})
    n0 = len(TICKS)
    ret = ws._kick_delivery(cfg, now)
    assert ret == (len(TICKS) > n0)
    cases.append({"name": name, "now": now, "jobs": jobs, "mode": mode, "enabled": enabled, "ret": ret})


DONE1 = {"id": 1, "service": "varaka", "project": "p1", "kind": "embed", "state": "done", "delivered": False, "requester": "p1"}
DONE2 = {"id": 2, "service": "varaka", "project": "p1", "kind": "embed", "state": "failed", "delivered": False, "requester": "p1"}
APPR = {"id": 3, "service": "varaka", "project": "p2", "kind": "embed", "state": "awaiting_approval", "requester": "p2"}
SENT = {"id": 4, "service": "varaka", "project": "p1", "kind": "embed", "state": "done", "delivered": True, "requester": "p1"}
T = 1700000000.0
case("no_pending_pops", T, [SENT])
case("first_kick", T + 1, [DONE1, APPR, SENT])
case("within_gap", T + 5, [DONE1, APPR, SENT])
case("second_kick", T + 20, [DONE1, APPR, SENT])
for i in range(4):
    case(f"kick_{i + 3}", T + 40 + 20 * i, [DONE1, APPR, SENT])
case("cap_reached_all", T + 200, [DONE1, APPR, SENT])
case("new_job_resets_for_it", T + 220, [DONE1, APPR, SENT, DONE2])
case("observe_never", T + 400, [DONE2], mode="observe")
case("disabled_never", T + 401, [DONE2], enabled=False)
case("empty_pending_clears_then_kicks_again", T + 500, [SENT])
case("after_clear_counts_restart", T + 520, [DONE1])
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [c["ret"] for c in cases])
