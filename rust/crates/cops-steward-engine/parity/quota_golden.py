#!/usr/bin/env python3
"""C8d dilim 31: `fixtures/quota_golden.json` = Python kota bekçisi `_quota_poll/_quota_stop/_quota_reopen_check/_quota_idle_alarm/quota_tick` durum makinesinin (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/quota_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="quota-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "labels.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out





import types as _t, threading  # noqa: E402
from claudeops import steward_quota as sq  # noqa: E402
import claudeops.settings as settings_mod  # noqa: E402

USAGE = [None]
CFG = {"mode": "manual", "manual_limit": 90, "shutdown_limit": 93, "final_limit": 96, "poll_minutes": 1}
EN = {"default": True, "b": True, "u": True, "rev": True, "z": False}
ROLE = {"default": "steward", "b": "steward", "u": "steward", "rev": "reviewer", "z": "steward"}
SC = {"u"}
CALLS = []
IDLE = [(0, 0, 0)]
VIEWS = {}
mkcfg = lambda sid: sw.Config(mode="act", sid=sid, lang="tr", brain_name="degnekci" if sid == "default" else "br" + sid, enabled=EN[sid],
                              role=ROLE[sid], brain_cli="ucli" if sid in SC else "claude")
ws.quota_read_usage = lambda: USAGE[0]
ws.quota_config = lambda: dict(CFG)
ws.steward_ids = lambda: ["default", "b", "u", "rev", "z"]
ws.steward_config = lambda sid="default": mkcfg(sid)
ws.shutdown_start = lambda sid="default", **kw: CALLS.append(["shutdown_start", sid])
ws.notify_phone = lambda text, **kw: CALLS.append(["notify", text])
ws._collect_views = lambda cfg: VIEWS.get(cfg.sid, [])
ws._world = lambda sid="default", cfg=None, starts_left=None, index=None: _t.SimpleNamespace(session_class=lambda name, bp=None: "own" if name.startswith("p") else "adhoc")
ws._ownership_index = lambda fresh=False: {}
ws._apply = lambda a, cfg, projects, world, **kw: (CALLS.append(["stop", cfg.sid, a.name, a.reason]), {"ok": True})[1]
ws._ctx = lambda sid="default": _t.SimpleNamespace(paths=sw.paths_for(sid))
sw.load_projects = lambda paths=None: {}
def _save_settings(patch):
    CALLS.append(["save_settings", patch])
    sid = "default" if "steward" in patch else next(iter(patch["stewards"]))
    EN[sid] = True
settings_mod.save_settings = _save_settings
ws.find_sessions = lambda **kw: []
# bosta alarm girdileri: dogrudan taklit
def fake_idle(u, now=None):
    pass
V = lambda name, cli="claude", waiting="", host="local": sw.SessionView(name=name, running=True, cli=cli, waiting_for=waiting, host=host)
sw.SessionView  # noqa
ws._quota_idle_inputs = None
import claudeops.commands.web_steward as _w  # noqa: E402
SEED = snap()
T = 1700000000.0
cases = []
sync = lambda target=None, name=None, daemon=None: _t.SimpleNamespace(start=lambda: target())
ws.threading = _t.SimpleNamespace(Thread=sync, Lock=threading.Lock)
orig_scan = ws._scan_todo
ws._scan_todo = lambda projs, name, *a, **k: (0, 0)


def idle(en, running, openp):
    IDLE[0] = (en, running, openp)
    # `_quota_idle_alarm` hesabini kontrol et: aktif+acik TODO'lu proje sayisi icin load_projects/_scan_todo taklit
    ws.find_sessions = lambda **kw: [_t.SimpleNamespace(cli="claude") for _ in range(running)]
    projs = {f"x{i}": _t.SimpleNamespace(phase="planned") for i in range(openp)}
    sw.load_projects = lambda paths=None: dict(projs) if paths is not None and getattr(paths, "root", None) is not None and str(paths.root).endswith("steward") else {}
    ws._scan_todo = lambda p, name, *a, **k: (1, 0)


def case(name, now, usage=None, cfg=None, tick=False, restart=False, en=None, views=None, idle_in=None, human_off=()):
    NOW[0] = now
    del CALLS[:]
    for hs in human_off:
        ws._mark_human_off(hs)
    CFG.clear(); CFG.update(cfg or {"mode": "manual", "manual_limit": 90, "shutdown_limit": 93, "final_limit": 96, "poll_minutes": 1})
    USAGE[0] = usage
    en_in = dict(en) if en else None
    if en:
        EN.update(en)
    VIEWS.clear(); VIEWS.update(views or {})
    if idle_in is not None:
        idle(*idle_in)
    else:
        idle(1, 1, 0)
    if restart:
        ws._QUOTA.update(at=0.0, busy=False, usage=None, decision=None, stopped=False, level=0, closed=[], closed_at=0.0, ok_polls=0,
                         idle_alarm_at=0.0)
        ws._QUOTA.pop("loaded", None)
    if tick:
        ws.quota_tick(now)
    else:
        ws._quota_poll()
    q = open(ws.QUOTA_FILE).read() if os.path.exists(ws.QUOTA_FILE) else ""
    cases.append({"name": name, "now": now, "usage": (None if usage is None else dataclasses.asdict(usage)), "cfg": dict(CFG), "tick": tick,
                  "restart": restart, "en": en_in, "human_off": list(human_off), "views": {k: [dataclasses.asdict(v) for v in vs] for k, vs in (views or {}).items()},
                  "idle": [sum(1 for sid in ws.steward_ids() if EN[sid]), IDLE[0][1], IDLE[0][2]], "calls": [list(c) for c in CALLS], "quota": q.replace(STEW, "<STEW>"),
                  "logs": snap()["log.jsonl"], "level": ws._QUOTA.get("level"), "ok_polls": ws._QUOTA.get("ok_polls"),
                  "closed": list(ws._QUOTA.get("closed") or []), "closed_at": ws._QUOTA.get("closed_at"),
                  "idle_alarm_at": ws._QUOTA.get("idle_alarm_at"), "blocking": ws.quota_blocking(), "files": {}})


U = lambda w, **kw: sq.Usage(week_pct=w, **kw)
case("mode_off_tick_clears", T, usage=U(50.0), cfg={"mode": "off"}, tick=True)
case("manual_ok", T + 10, usage=U(50.0, session_pct=5.0))
case("usage_unreadable_noop", T + 20, usage=None)
case("shutdown_closes_enabled_not_reviewer_not_scoped", T + 30, usage=U(94.0), views={"default": [V("pa")], "b": [V("pb")]})
case("same_level_no_repeat", T + 40, usage=U(94.5))
case("hard_stop_with_waiting_skip", T + 50, usage=U(97.0), views={"default": [V("pa"), V("pa2", waiting="permission"), V("zz")],
                                                                 "b": [V("pb", host="ulak_31", waiting="plan")]})
case("back_to_ok_first_poll_not_ready", T + 60, usage=U(40.0))
case("ok_second_poll_gap_short_not_ready", T + 70, usage=U(40.0))
case("ok_polls_after_30min_reopen_cold", T + 30 + 1900, usage=U(40.0), en={"default": False, "b": False})
case("idle_alarm_fires", T + 5000, usage=U(30.0), idle_in=(0, 0, 2))
case("idle_alarm_within_6h_silent", T + 5100, usage=U(30.0), idle_in=(0, 0, 2))
case("idle_alarm_after_6h", T + 5000 + 22000, usage=U(30.0), idle_in=(0, 0, 2))
case("restart_restore_keeps_level_no_repeat_stop", T + 30000, usage=U(94.0), cfg=None, tick=True, restart=True)
# P2-08/P2-12: insanın kapattığı kimlik açılmaz; kip kapanınca bayat liste unutulur; taze drain kararı geri yüklenir, bayatı değil
T2 = T + 100000
ALL_ON = {"default": True, "b": True}
case("human_off_setup_ok", T2, usage=U(40.0), en=ALL_ON)
case("human_off_quota_closes_again", T2 + 10, usage=U(94.0), human_off=["default"])
case("human_off_b_after_close", T2 + 20, usage=U(40.0), en={"default": False, "b": False}, human_off=["b"])
case("human_off_b_stays_closed", T2 + 10 + 1900, usage=U(40.0))
case("mode_off_forget_setup", T2 + 3000, usage=U(94.0), en=ALL_ON)
case("mode_off_forgets_closed_after_restart", T2 + 3100, cfg={"mode": "off"}, tick=True, restart=True, en={"default": False, "b": False})
case("mode_on_again_does_not_reopen", T2 + 9000, usage=U(40.0), restart=True)
case("mode_on_again_second_poll", T2 + 9100, usage=U(40.0))
case("drain_saved", T2 + 9200, usage=U(91.0), tick=True)
case("drain_restored_when_unreadable", T2 + 9300, tick=True, restart=True)
case("mode_off_drops_fresh_decision", T2 + 9250, cfg={"mode": "off"}, tick=True, restart=True)
case("drain_saved_again", T2 + 9260, usage=U(91.0), tick=True, restart=True)
case("drain_too_old_not_restored", T2 + 9260 + 3600, tick=True, restart=True)
case("drain_old_but_long_poll_restored", T2 + 9260 + 3700, tick=True, restart=True,
     cfg={"mode": "manual", "manual_limit": 90, "shutdown_limit": 93, "final_limit": 96, "poll_minutes": 60})
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:18], [x[0] for x in c["calls"]]) for c in cases])
