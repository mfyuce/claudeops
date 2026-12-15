#!/usr/bin/env python3
"""B3: `fixtures/realports_quota_golden.json` = (1) `zoneinfo` ofsetleri (TZif okuyucusu `realports_tz.rs` için), (2) `quota_read_usage()` kararı
(`usage_state.json` ve sahte `claude -p /usage` betiği; argv/cwd/ortam kaydı), (3) `_quota_poll()` zincirinin GERÇEK dosya sonucu
(`steward_ids/steward_config/_world/shutdown_start/save_settings/_scan_todo` GERÇEK; yalnız `_collect_views`, `_apply`, `find_sessions`,
`notify_phone`, `_cwd_resolver` ve saat taklit). Rust `tests/realports_quota_parity.rs` aynı tohum + adımları `RealQuotaPorts` + `QuotaGuard` ile koşar.

Kullanım (oracle = main `py/`): `git archive main py | tar -x -C <scratch>; ORACLE_PY=<scratch>/py PYTHONHASHSEED=0 python3 -I parity/realports_quota_golden.py`."""
import dataclasses, datetime, json, os, shutil, site, stat, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
ENVDIR = env.isolate()
if os.environ.get("ORACLE_PY"):
    sys.path.insert(0, os.environ["ORACLE_PY"])
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from zoneinfo import ZoneInfo  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import settings as settings_mod  # noqa: E402
from claudeops import usage_state  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/realports_quota_golden.json")
STATE = os.environ["CLAUDEOPS_DIR"]
os.makedirs(STATE, exist_ok=True)
NOW = [1700000000.0]


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = usage_state.time = Clock()
os.environ["CLAUDE_REAL_TEST_VAR"] = "must-not-leak"

# ── (1) TZif ofsetleri ──────────────────────────────────────────────────────────────────────────────────────────────────
ZONES = ["Europe/Istanbul", "America/New_York", "Europe/London", "Europe/Dublin", "Australia/Sydney", "Asia/Kolkata", "America/Sao_Paulo",
         "UTC", "Etc/GMT+3", "Pacific/Auckland", "America/St_Johns", "Africa/Casablanca", "Asia/Tehran", "America/Santiago", "Europe/Moscow"]


def off(z, ts):
    return int(datetime.datetime.fromtimestamp(ts, ZoneInfo(z)).utcoffset().total_seconds())


def sample_ts():
    out = set()
    t = -2208988800   # 1900
    while t < 4_102_444_800:   # 2100
        out.add(t)
        t += 86400 * (300 if t < 1_420_070_400 else (23 if t < 2_366_841_600 else 90))
    return sorted(out)


def transitions(z, lo, hi):
    """Günlük tarama + ikili aramayla geçiş anları."""
    res = []
    t = lo
    prev = off(z, t)
    while t < hi:
        n = t + 86400
        o = off(z, n)
        if o != prev:
            a, b = t, n
            while b - a > 1:
                m = (a + b) // 2
                if off(z, m) == prev:
                    a = m
                else:
                    b = m
            res.append(b)
        prev, t = o, n
    return res


tz = []
base = sample_ts()
for z in ZONES:
    pts = set(base)
    for tr in transitions(z, 1_700_000_000 - 86400 * 400, 2_500_000_000):
        pts.update([tr - 1, tr, tr + 1])
    tz.append({"zone": z, "offs": [[t, off(z, t)] for t in sorted(pts)]})
bad_names = ["../etc/passwd", "/etc/passwd", "Nope/Zone", "", "a//b", "Europe/..", "Europe\\Istanbul"]

# ── (2) kullanım okuma ──────────────────────────────────────────────────────────────────────────────────────────────────
BIN = tempfile.mkdtemp(prefix="rpq-bin-")
LOG = os.path.join(BIN, "claude.log")
SCRIPT = os.path.join(BIN, "claude")
OUTTXT = os.path.join(BIN, "out.txt")
SCRIPT_BODY = f"""#!/bin/sh
{{ echo "ARGV: $*"; echo "CWD: $(pwd)"; echo "LEAK: ${{CLAUDE_REAL_TEST_VAR:-none}}"; }} >> '{LOG}'
cat '{OUTTXT}'
exit ${{FAKE_EXIT:-0}}
"""
PATHV = BIN + ":/usr/bin:/bin"


def put_script(present):
    if present:
        open(SCRIPT, "w").write(SCRIPT_BODY)
        os.chmod(SCRIPT, 0o755)
    elif os.path.exists(SCRIPT):
        os.remove(SCRIPT)


def entries(week=None, fable=None, session=None, reset="Resets Dec 18, 1pm (Europe/Istanbul)"):
    out = []
    if session is not None:
        out.append({"label": "Current session", "percent": str(session), "detail": "Resets 5pm (Europe/Istanbul)"})
    if week is not None:
        out.append({"label": "Current week (all models)", "percent": str(week), "detail": reset})
    if fable is not None:
        out.append({"label": "Current week (Fable)", "percent": str(fable), "detail": reset})
    return out


def state_file(now, claude=None, other=None, at=None):
    provs = {}
    if claude is not None:
        provs["claude"] = claude
    if other is not None:
        provs["agy"] = other
    return json.dumps({"at": now if at is None else at, "source": "t", "providers": provs})


def usage_case(name, now, state=None, out_text=None, script=True, raw_state=None, exit_code=None):
    NOW[0] = now
    sp = os.path.join(STATE, "usage_state.json")
    if os.path.exists(sp):
        os.remove(sp)
    if raw_state is not None:
        open(sp, "w").write(raw_state)
    elif state is not None:
        open(sp, "w").write(state)
    put_script(script)
    open(LOG, "w").close()
    open(OUTTXT, "w").write(out_text or "")
    os.environ["PATH"] = PATHV
    os.environ.pop("FAKE_EXIT", None)
    if exit_code is not None:
        os.environ["FAKE_EXIT"] = str(exit_code)
    u = ws.quota_read_usage()
    log = open(LOG).read().replace(STATE, "$STATE")
    return {"name": name, "now": now, "state": raw_state if raw_state is not None else state, "out_text": out_text, "script": script,
            "exit_code": exit_code, "usage": None if u is None else dataclasses.asdict(u), "script_log": log}


T = 1_765_000_000.0   # 2025-12-06
RESET_OK = "Resets Dec 18, 1pm (Europe/Istanbul)"
TXT = ("Current session: 12% used · resets 5pm (Europe/Istanbul)\nCurrent week (all models): 96% used · resets Dec 18, 1pm (Europe/Istanbul)\n"
       "Current week (Fable): 40% used · resets Dec 18, 1pm (Europe/Istanbul)\n")
fresh = lambda **kw: json.dumps({"at": T - 30, "source": "t", "providers": {"claude": {"available": True, "ok_at": T - 30,
                                                                                         "entries": entries(**kw)}}})
usage_cases = [
    usage_case("state_fresh", T, state=fresh(week=71, fable=10, session=3), out_text=TXT),
    usage_case("state_fresh_no_script", T, state=fresh(week=71, session=3), script=False),
    usage_case("state_stale_falls_to_cmd", T, state=json.dumps({"at": T - 900, "source": "t", "providers": {"claude": {
        "available": True, "ok_at": T - 900, "entries": entries(week=71)}}}), out_text=TXT),
    usage_case("state_unavailable_falls_to_cmd", T, state=json.dumps({"at": T, "providers": {"claude": {
        "available": False, "ok_at": T - 30, "entries": entries(week=71)}}}), out_text=TXT),
    usage_case("state_no_ok_at_is_stale", T, state=json.dumps({"at": T, "providers": {"claude": {
        "available": True, "entries": entries(week=71)}}}), out_text=TXT),
    usage_case("state_missing_cmd", T, out_text=TXT),
    usage_case("state_missing_cmd_no_week_line", T, out_text="no usage here\n"),
    usage_case("state_missing_no_script", T, script=False),
    usage_case("state_corrupt_json", T, raw_state="{not json", out_text=TXT),
    usage_case("state_not_object", T, raw_state="[1,2]", out_text=TXT),
    usage_case("state_providers_not_dict", T, raw_state=json.dumps({"at": T, "providers": [1]}), out_text=TXT),
    usage_case("state_other_provider_bad_ok_at", T, raw_state=json.dumps({"at": T, "providers": {
        "agy": {"available": True, "ok_at": "abc"}, "claude": {"available": True, "ok_at": T - 5, "entries": entries(week=55)}}}), out_text=TXT),
    usage_case("state_other_provider_ok", T, raw_state=json.dumps({"at": T, "providers": {
        "agy": {"available": True, "ok_at": T - 1}, "claude": {"available": True, "ok_at": T - 5, "entries": entries(week=55)}}}), out_text=TXT),
    usage_case("state_bad_zone_entry", T, state=json.dumps({"at": T, "providers": {"claude": {"available": True, "ok_at": T - 5, "entries": entries(
        week=60, reset="Resets Dec 18, 1pm (Nope/Zone)")}}}), out_text=TXT),
    usage_case("state_entries_none", T, state=json.dumps({"at": T, "providers": {"claude": {"available": True, "ok_at": T - 5}}}), out_text=TXT),
    usage_case("cmd_nonzero_exit_still_parsed", T, out_text=TXT, exit_code=3),
    usage_case("cmd_zone_unknown_reset_none", T, out_text="Current week (all models): 80% used · resets Dec 18, 1pm (Nope/Zone)\n"),
    usage_case("cmd_year_rollover", 1_766_900_000.0, out_text="Current week (all models): 50% used · resets Jan 2, 9am (America/New_York)\n"),
    usage_case("cmd_dst_zone", T + 86400 * 200, out_text="Current week (all models): 50% used · resets Aug 2, 9am (Australia/Sydney)\n"),
    usage_case("cmd_no_reset", T, out_text="Current week (all models): 12.5% used\nCurrent session: 4% used\n"),
]

# ── (3) _quota_poll zinciri ─────────────────────────────────────────────────────────────────────────────────────────────
for p in (os.path.join(STATE, "usage_state.json"),):
    if os.path.exists(p):
        os.remove(p)
put_script(False)
ROOT = tempfile.mkdtemp(prefix="rpq-root-")
settings_mod.save_settings({
    "steward": {"enabled": "on"},
    "stewards": {"alpha": {"enabled": "on", "brain_cli": "ucli"}, "beta": {"enabled": "on"}, "rev": {"enabled": "on", "role": "reviewer"},
                 "gamma": {"enabled": "off"}},
    "steward_quota": {"mode": "manual", "manual_limit": 90, "shutdown_limit": 93, "final_limit": 96, "poll_minutes": 1},
})
CWDS = {}
for n in ("p1", "p2", "a1", "b1", "g1"):
    CWDS[n] = os.path.join(ROOT, n)
    os.makedirs(CWDS[n])
open(os.path.join(CWDS["p1"], "TODO.md"), "w").write("# t\n- [ ] acik is bir\n- [ ] acik is iki\n")
open(os.path.join(CWDS["a1"], "TODO.md"), "w").write("# t\n- [x] bitti\n")
open(os.path.join(CWDS["b1"], "TODO.md"), "w").write("# t\n- [ ] b acik\n")
open(os.path.join(CWDS["p2"], "TODO.md"), "w").write("# t\n- [ ] paused projede acik is (sayilmaz)\n")
for sid, names in (("default", ["p1", "p2"]), ("alpha", ["a1"]), ("beta", ["b1"]), ("gamma", ["g1"])):
    for n in names:
        sw.upsert_project(n, paths=sw.paths_for(sid), phase="planned" if n != "p2" else "paused")
inst = {n: {"cwd": c} for n, c in CWDS.items()}
open(os.path.join(STATE, "instances.json"), "w").write(json.dumps({"version": 1, "instances": inst}))
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))

CALLS = []
VIEWS = {}
RUNNING = [0]
ws._collect_views = lambda cfg: [sw.SessionView(**v) for v in VIEWS.get(cfg.sid, [])]
ws._apply = lambda a, cfg, projects, world, **kw: (CALLS.append(["stop", cfg.sid, a.name, a.reason]), {"ok": True})[1]
ws.notify_phone = lambda text, **kw: CALLS.append(["notify", text])
ws.find_sessions = lambda **kw: [types.SimpleNamespace(cli="claude") for _ in range(RUNNING[0])]
sync = lambda target=None, name=None, daemon=None: types.SimpleNamespace(start=lambda: target())

V = lambda name, cli="claude", waiting="", host="local", running=True: {"name": name, "running": running, "cli": cli, "waiting_for": waiting, "host": host}


def collect():
    out = {}
    for dp, _dn, fns in os.walk(os.path.join(STATE, "steward")):
        for f in fns:
            if f in ("state.json", "log.jsonl", "quota.json"):
                p = os.path.join(dp, f)
                out[os.path.relpath(p, STATE)] = open(p, encoding="utf-8").read().replace(STATE, "<STATE>")
    return out


def settings_now():
    return json.load(open(os.path.join(STATE, "settings.json")))


SEED = {}
for dp, _dn, fns in os.walk(STATE):
    for f in fns:
        p = os.path.join(dp, f)
        SEED[os.path.relpath(p, STATE)] = open(p, encoding="utf-8").read().replace(ROOT, "<ROOT>")
SEED["__todos__"] = {n: open(os.path.join(c, "TODO.md")).read() for n, c in CWDS.items() if os.path.exists(os.path.join(c, "TODO.md"))}

steps = []


def step(name, now, week=None, fable=None, session=None, views=None, running=0, patch=None, state_usage=True, cmd_text=None):
    NOW[0] = now
    del CALLS[:]
    sp = os.path.join(STATE, "usage_state.json")
    if os.path.exists(sp):
        os.remove(sp)
    st = None
    if week is not None and state_usage:
        st = fresh_at(now, week=week, fable=fable, session=session)
        open(sp, "w").write(st)
    put_script(cmd_text is not None)
    open(OUTTXT, "w").write(cmd_text or "")
    os.environ["PATH"] = PATHV
    VIEWS.clear()
    VIEWS.update(views or {})
    RUNNING[0] = running
    if patch:
        settings_mod.save_settings(patch)
    ws._quota_poll()
    steps.append({"name": name, "now": now, "state": st, "cmd_text": cmd_text, "views": dict(views or {}), "running": running, "patch": patch,
                  "calls": [list(c) for c in CALLS], "files": collect(), "settings": settings_now(),
                  "q": {k: (list(v) if isinstance(v, list) else v) for k, v in ((k, ws._QUOTA.get(k)) for k in ("level", "ok_polls", "closed", "closed_at", "idle_alarm_at", "stopped"))}})


def fresh_at(now, **kw):
    return json.dumps({"at": now - 30, "source": "t", "providers": {"claude": {"available": True, "ok_at": now - 30, "entries": entries(**kw)}}})


S0 = 1_765_000_000.0
step("usage_unreadable_noop", S0)
step("manual_ok", S0 + 10, week=50, session=5)
step("shutdown_94", S0 + 30, week=94, views={"default": [V("p1")], "beta": [V("b1")], "alpha": [V("a1")]})
step("same_level_no_repeat", S0 + 40, week=94.5)
step("hard_97", S0 + 50, week=97, views={
    "default": [V("p1"), V("p120261215", waiting="permission"), V("zz"), V("degnekci"), V("p2", running=False)],
    "beta": [V("b1", host="ulak_31", waiting="plan"), V("degnekci_beta")],
    "alpha": [V("a1"), V("a1u", cli="ucli"), V("degnekci_alpha"), V("a120261215", cli="claude", waiting="input")]})
step("back_to_ok_first_poll", S0 + 60, week=40)
step("ok_second_poll_gap_short", S0 + 70, week=40)
step("ok_after_30min_reopen_cold", S0 + 30 + 1900, week=40)
step("disable_all_for_idle", S0 + 40000, week=30, patch={"steward": {"enabled": "off"}, "stewards": {"alpha": {"enabled": "off"}, "beta": {"enabled": "off"}}},
     running=0)
step("idle_alarm_within_6h_silent", S0 + 40100, week=30, running=0)
step("idle_alarm_after_6h", S0 + 40000 + 22000, week=30, running=0)
step("cmd_path_hard", S0 + 80000, state_usage=False, cmd_text=TXT,
     patch={"steward": {"enabled": "on"}, "stewards": {"beta": {"enabled": "on"}}},
     views={"default": [V("p1"), V("p120261215", waiting="permission"), V("zz"), V("degnekci"), V("p2", running=False)],
            "beta": [V("b1", host="ulak_31", waiting="plan"), V("degnekci_beta"), V("b120261215")]})

shutil.rmtree(ROOT, ignore_errors=True)
shutil.rmtree(BIN, ignore_errors=True)
json.dump({"tz": tz, "bad_names": bad_names, "script_body": SCRIPT_BODY.replace(BIN, "$BIN"),
           "usage_cases": usage_cases, "seed": SEED, "steps": steps}, open(OUT, "w"), ensure_ascii=False, separators=(",", ":"))
print("ok tz", sum(len(z["offs"]) for z in tz), "usage", len(usage_cases), "steps", len(steps), [(s["name"][:14], [c[0] for c in s["calls"]]) for s in steps])
