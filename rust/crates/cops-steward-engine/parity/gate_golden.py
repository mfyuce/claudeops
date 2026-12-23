#!/usr/bin/env python3
"""C8d dilim 26: `fixtures/gate_golden.json` = Python `_target` / `_remote_denied` / `_locate` kapılarının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/gate_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="gate-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "services.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out





import types as _t  # noqa: E402
from claudeops import hosts as hosts_mod  # noqa: E402

KNOWN = set()
STATUS = {}
INST = {}
CFG = {"remote_actions": False, "role": "steward"}
hosts_mod.get_host = lambda h: {"name": h} if h in KNOWN else None
ws.hosts_mod.get_host = hosts_mod.get_host
ws._remote = _t.SimpleNamespace(status=lambda h: STATUS.get(h))
ws.inst_mod.get_instance = lambda n: INST.get(n)
ws.steward_config = lambda sid="default": sw.Config(mode="act", sid=sid, lang="tr", brain_name="degnekci",
                                                    remote_actions=CFG["remote_actions"], role=CFG["role"])
KNOWN.update({"ulak_31", "yuhem"})
sw.upsert_project("p1", phase="planned")
sw.upsert_project("p3", phase="planned", host="ulak_31")
sw.upsert_project("p4", phase="planned")
with open(os.path.join(STEW, "services.json"), "w") as f:
    json.dump({"varaka": {"url": "http://x", "match": "prefix"}, "exa": {"url": "http://y", "match": "exact"}}, f)
SEED = snap()
T = 1700000000.0
cases = []


def case(name, now, tname, actor="engine", kind="directive", host=None, sid="default", remote_actions=False, role="steward",
         fresh=(), human_fresh=(), inst=None, known=("ulak_31", "yuhem"), owned=None, owned_now=None, running=()):
    NOW[0] = now
    KNOWN.clear(); KNOWN.update(known)
    CFG.update(remote_actions=remote_actions, role=role)
    INST.clear(); INST.update(inst or {})
    STATUS.clear()
    for h in human_fresh:
        STATUS[h] = {"ok": True, "last_ok_at": now}
    cfg = ws.steward_config(sid)
    world = dataclasses.replace(ws._world(sid, cfg), owned=dict(owned or {}))
    ws._owned_of = lambda s: dict((owned or {}) if owned_now is None else owned_now)
    ws._running = lambda n: {"name": n} if n in running else None
    projects = sw.load_projects(sid) if sid == "default" else None
    rt = ws._RemoteTick(now=now, fresh=frozenset(fresh))
    res = ws._target(tname, actor, projects, kind, sid=sid, world=world, host=host, rt=rt)
    loc = ws._locate(tname, projects or {}, world)[0] if sw.valid_name(tname) else ""
    cases.append({"name": name, "now": now, "tname": tname, "actor": actor, "kind": kind, "host": host, "sid": sid,
                  "remote_actions": remote_actions, "role": role, "fresh": sorted(fresh), "human_fresh": sorted(human_fresh),
                  "inst": inst or {}, "known": sorted(known), "owned": owned or {}, "owned_now": owned_now, "running": sorted(running), "res": res, "locate": loc, "log": snap()["log.jsonl"]})


case("human_local_ok", T, "p1", actor="")
case("engine_local_project_ok", T + 1, "p1")
case("engine_derived_session_ok", T + 2, "p120261214")
case("engine_blueprint_instance_ok", T + 3, "weirdname", inst={"weirdname": {"blueprint": "p4"}})
case("engine_unknown_name_denied", T + 4, "zzz")
case("engine_brain_ok", T + 5, "degnekci")
case("human_unknown_ok_on_default", T + 6, "zzz", actor="")
case("service_prefix_denied", T + 7, "varaka-x", actor="")
case("service_exact_denied_even_prefix_no", T + 8, "exa", actor="")
case("service_exact_no_prefix_match", T + 9, "exa2", actor="")
case("reviewer_sid_denied", T + 10, "p1", sid="rev", role="reviewer")
case("remote_disabled", T + 20, "p3", remote_actions=False, fresh=["ulak_31"])
case("remote_disabled_again_dedup", T + 30, "p3", remote_actions=False, fresh=["ulak_31"])
case("remote_host_down_auto", T + 40, "p3", remote_actions=True, fresh=[], human_fresh=["ulak_31"])
case("remote_ok_auto", T + 50, "p3", remote_actions=True, fresh=["ulak_31"])
case("remote_human_fresh_ok_despite_auto_down", T + 60, "p3", actor="", remote_actions=True, fresh=[], human_fresh=["ulak_31"])
case("remote_human_stale_denied", T + 70, "p3", actor="", remote_actions=True, fresh=["ulak_31"], human_fresh=[])
case("host_mismatch_local_asked_for_remote_project", T + 80, "p3", host="local", remote_actions=True, fresh=["ulak_31"])
case("host_mismatch_remote_asked_for_local_project", T + 90, "p1", host="yuhem", remote_actions=True, fresh=["yuhem"])
case("unknown_host", T + 100, "p3", host="nohost", remote_actions=True, fresh=["ulak_31"])
case("remote_denied_logged_again_after_1h", T + 100 + 3700, "p3", remote_actions=False, fresh=["ulak_31"])
case("invalid_name_denied", T + 9000, "bad name!", actor="engine")
OWN = {"p1": "p120261214"}
case("manual_namesake_brain_denied", T + 9010, "p1", actor="brain", owned=OWN, running=["p1"])
case("manual_namesake_dedup_no_log", T + 9020, "p1", actor="brain", kind="stop", owned=OWN, running=["p1"])
case("manual_namesake_engine_denied", T + 9030, "p1", owned=OWN, running=["p1"])
case("manual_namesake_not_running_ok", T + 9040, "p1", owned=OWN)
case("manual_namesake_human_ok", T + 9050, "p1", actor="", owned=OWN, running=["p1"])
case("manual_namesake_started_this_tick_ok", T + 9060, "p1", owned=OWN, owned_now={"p1": "p1"}, running=["p1"])
case("manual_namesake_record_cleared_this_tick_denied", T + 9070, "p1", kind="handover", owned={"p1": "p1"}, owned_now={"p1": ""}, running=["p1"])
REG = {"p1": "eski-ad20261118", "p3": "uzak-ad20261118"}
case("registered_other_name_ok", T + 9100, "eski-ad20261118", owned=REG)
case("registered_other_name_foreign_blueprint", T + 9110, "eski-ad20261118", owned=REG, inst={"eski-ad20261118": {"blueprint": "p4"}})
case("registered_other_name_unregistered_denied", T + 9120, "baska-ad20261118", owned=REG)
case("registered_remote_other_name_ok", T + 9130, "uzak-ad20261118", owned=REG, remote_actions=True, fresh=["ulak_31"])
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:22], (c["res"] or {}).get("code") or ("deny" if c["res"] else "ok")) for c in cases])
