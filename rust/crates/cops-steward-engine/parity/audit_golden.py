#!/usr/bin/env python3
"""C8d dilim 22: `fixtures/audit_golden.json` = Python `_audit_fable_rule` + `_audit_upper_main` denetimlerinin (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/audit_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="audit-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out




def sv(name, running=True, **kw):
    return sw.SessionView(name=name, running=running, **kw)


from claudeops import model_usage as mu  # noqa: E402

USAGE = [None]
mu.summary = lambda: USAGE[0]
ws._main_default_model = lambda: "claude-sonnet-5-5"
SEED = snap()
SEED_N = N[0]
cfgd = {"sid": "default", "lang": "tr", "brain_name": "degnekci"}
cases = []


def case(name, now, views=(), usage=None, warn=True):
    NOW[0] = now
    USAGE[0] = usage
    cfg = sw.Config(mode="act", **dict(cfgd, upper_main_warn=warn))
    projects = sw.load_projects(None)
    world = ws._world("default", cfg, None, ws._ownership_index())
    ws._audit_fable_rule("default", None)
    ws._audit_upper_main(cfg, list(views), projects, world, None)
    cases.append({"name": name, "now": now, "usage": usage, "warn": warn, "views": [dataclasses.asdict(v) for v in views],
                  "files": snap()})


T = 1700000000.0
OPUS = dict(live_model="claude-opus-5-5", live_effort="medium", started_at=T - 100.0)
SON = dict(live_model="claude-sonnet-5-5", live_effort="medium", started_at=T - 90.0)
case("flag_p1_only", T, [sv("p1", **OPUS), sv("p2", **SON)], usage={"fable_agents": 3, "window_minutes": 60, "fable_top": [{"label": "a"}, {"label": "b"}, {"label": "c"}, {"label": "d"}]})
case("same_again_and_fable_deduped", T + 60, [sv("p1", **OPUS), sv("p2", **SON)], usage={"fable_agents": 3, "window_minutes": 60, "fable_top": []})
case("effort_changed_renotifies_fable_after_10min", T + 700, [sv("p1", **dict(OPUS, live_effort="max")), sv("p2", **SON)], usage={"fable_agents": "2", "window_minutes": 60})
case("process_restart_renotifies", T + 800, [sv("p1", **dict(OPUS, live_effort="max", started_at=T + 500.0)), sv("p2", **SON)], usage={"fable_agents": 1})
case("known_ok_clears_record", T + 900, [sv("p1", **SON), sv("p2", **SON)], usage={})
case("unknown_live_keeps_record", T + 1000, [sv("p1", **OPUS), sv("p2")], usage=None)
case("blank_live_keeps_prev_model", T + 1100, [sv("p1", live_model="", live_effort="max", started_at=T - 100.0)], usage=None)
case("host_variant_and_warn_off", T + 1200, [sv("p2", **dict(OPUS, host="ulak_31"))], usage=None, warn=False)
case("host_variant_warn_on", T + 1300, [sv("p2", **dict(OPUS, host="ulak_31"))], usage=None)
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"cfg": cfgd, "seed": SEED, "seed_n": SEED_N, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
