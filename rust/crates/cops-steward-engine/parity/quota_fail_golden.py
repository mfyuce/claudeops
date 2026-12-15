#!/usr/bin/env python3
"""B3: `fixtures/quota_fail_golden.json` = `shutdown_start(sid)` BAŞARISIZ/olağandışı durumlarında Python'un GERÇEK davranışı
(`src/realports_quota.rs::shutdown_start` -> `ShutdownOutcome`, `src/quotaguard.rs` `stop` kolu):
  * `direct`: bozma uygulandıktan sonra `web_steward.shutdown_start("beta")` doğrudan: `ok` (sözlük döndü) ya da `raised` (istisna);
  * `poll`  : aynı bozma `shutdown_start("beta")` çağrısının HEMEN öncesinde uygulanıp GERÇEK `_quota_poll()` (sert kapanma, `final_limit`)
              koşulur: `_quota_stop` her kimliği `try/except Exception` ile işler (`diag_log("steward_quota_stop_failed")`, o kimliğin geri açma
              listesi/`closed_at`/sert durdurması ATLANIR, sıradaki kimlik sürer). Kaydedilen: eylem çağrıları, `_QUOTA`, `quota.json`, dosyalar,
              `steward_quota_*` tanı olayları. `strict`: Rust'ın da `beta` belgelerini yazdığı (Python ile bayt bayt eşit) senaryolar.
Python'un yalnız `_collect_views`, `_apply`, `notify_phone`, `_cwd_resolver`, saat ve `diag_log` kaydı taklit; ayar/durum/kilit GERÇEK.
Kullanım (oracle = main `py/`): `git archive main py | tar -x -C <scratch>; ORACLE_PY=<scratch>/py PYTHONHASHSEED=0 python3 parity/quota_fail_golden.py`."""
import json, os, shutil, sys, tempfile, time as _time, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
if os.environ.get("ORACLE_PY"):
    env.PY = os.path.abspath(os.environ["ORACLE_PY"])
env.isolate()
from claudeops import steward as sw  # noqa: E402
from claudeops import settings as settings_mod  # noqa: E402
from claudeops import usage_state  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/quota_fail_golden.json")
STATE = os.environ["CLAUDEOPS_DIR"]
NOW = [1_765_000_000.0]


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = usage_state.time = Clock()
CALLS, DIAG = [], []
VIEWS = {"beta": [{"name": "b1", "running": True, "cli": "claude", "waiting_for": "", "host": "local"},
                  {"name": "degnekci_beta", "running": True, "cli": "claude", "waiting_for": "", "host": "local"}],
         "delta": [{"name": "d1", "running": True, "cli": "claude", "waiting_for": "", "host": "local"}]}
ws._collect_views = lambda cfg: [sw.SessionView(**v) for v in VIEWS.get(cfg.sid, [])]
ws._apply = lambda a, cfg, projects, world, **kw: (CALLS.append(["stop", cfg.sid, a.name, a.reason]), {"ok": True})[1]
ws.notify_phone = lambda text, **kw: CALLS.append(["notify", text])
ws.diag_log = lambda ev, **kw: DIAG.append([ev, kw.get("sid")])
ws.find_sessions = lambda **kw: []
ws._cwd_resolver = lambda: (lambda n: "")

WEEK = 97
USAGE = json.dumps({"at": NOW[0] - 30, "source": "t", "providers": {"claude": {"available": True, "ok_at": NOW[0] - 30, "entries": [
    {"label": "Current week (all models)", "percent": str(WEEK), "detail": "Resets Dec 18, 1pm (Europe/Istanbul)"}]}}})
SETTINGS = {
    "steward": {"enabled": "off"},
    "stewards": {"beta": {"enabled": "on"}, "delta": {"enabled": "on"}, "rev": {"enabled": "on", "role": "reviewer"}},
    "steward_quota": {"mode": "manual", "manual_limit": 90, "shutdown_limit": 93, "final_limit": 96, "poll_minutes": 1}}


def seed_world():
    shutil.rmtree(STATE, ignore_errors=True)
    os.makedirs(STATE)
    settings_mod.save_settings(SETTINGS)
    sw.upsert_project("b1", paths=sw.paths_for("beta"), phase="planned")
    sw.upsert_project("d1", paths=sw.paths_for("delta"), phase="planned")
    open(os.path.join(STATE, "usage_state.json"), "w").write(USAGE)
    ws._QUOTA.update(at=0.0, busy=False, usage=None, decision=None, stopped=False, level=0, closed=[], closed_at=0.0, ok_polls=0, idle_alarm_at=0.0)
    del CALLS[:]
    del DIAG[:]


def files(root):
    out = {}
    for dp, _dn, fns in os.walk(root):
        for f in fns:
            p = os.path.join(dp, f)
            out[os.path.relpath(p, root)] = open(p, encoding="utf-8", errors="replace").read()
    return out


def inject(spec):
    k = spec["k"]
    if k == "none" or k == "invalid_sid":
        return
    sid = spec.get("sid", "beta")
    root = sw.paths_for(sid).root
    if k == "write":
        os.makedirs(root, exist_ok=True)
        open(os.path.join(root, spec["file"]), "w").write(spec["text"])
    elif k == "root_file":
        shutil.rmtree(root)
        open(root, "w").write("x")
    elif k == "settings_dir":
        os.remove(os.path.join(STATE, "settings.json"))
        os.makedirs(os.path.join(STATE, "settings.json"))
    elif k == "settings_corrupt":
        open(os.path.join(STATE, "settings.json"), "w").write("{bad")
    elif k == "drop_steward":
        d = json.load(open(os.path.join(STATE, "settings.json")))
        d["stewards"].pop(sid)
        open(os.path.join(STATE, "settings.json"), "w").write(json.dumps(d))
    else:
        raise SystemExit(k)


W = lambda text, f="state.json": {"k": "write", "sid": "beta", "file": f, "text": text}
SCEN = [
    # (ad, bozma, strict, poll)
    ("control_none", {"k": "none"}, True, True),
    ("shutdown_running", W(json.dumps({"shutdown": {"started": 1, "items": {}}})), True, True),
    ("shutdown_done_restarts", W(json.dumps({"shutdown": {"done": True, "started": 1}})), True, True),
    ("shutdown_zero_falsy", W(json.dumps({"shutdown": 0})), True, True),
    ("shutdown_empty_str_falsy", W(json.dumps({"shutdown": ""})), True, True),
    ("shutdown_null", W(json.dumps({"shutdown": None})), True, True),
    ("shutdown_str_truthy_raises", W(json.dumps({"shutdown": "x"})), False, True),
    ("shutdown_list_truthy_raises", W(json.dumps({"shutdown": [1]})), False, True),
    ("shutdown_int_truthy_raises", W(json.dumps({"shutdown": 5})), False, True),
    ("shutdown_true_raises", W(json.dumps({"shutdown": True})), False, True),
    ("state_corrupt_json", W("{bad"), False, True),
    ("state_is_list", W("[1]"), False, True),
    ("state_is_str", W('"x"'), False, True),
    ("state_empty_file", W(""), False, True),
    ("root_is_file_raises", {"k": "root_file", "sid": "beta"}, False, True),
    ("ghost_steward_dropped", {"k": "drop_steward", "sid": "beta"}, False, True),
    ("settings_is_dir", {"k": "settings_dir"}, False, False),
    ("settings_corrupt", {"k": "settings_corrupt"}, False, False),
    ("invalid_sid_direct", {"k": "invalid_sid"}, False, False),
]

cases = []
for name, spec, strict, do_poll in SCEN:
    rec = {"name": name, "inj": spec, "strict": strict}
    # poll (günlük tekilleştirmesi süreç belleğinde: kontrol senaryosunun poll'u İLK iş olmalı)
    if do_poll:
        seed_world()
        if name == "control_none":
            rec["seed"] = {k: v.replace(STATE, "<STATE>") for k, v in files(STATE).items()}
        real = ws.shutdown_start

        def wrapped(sid="default", _real=real, _spec=spec, **kw):
            if sid == "beta":
                inject(_spec)
            return _real(sid, **kw)
        ws.shutdown_start = wrapped
        try:
            ws._quota_poll()
        finally:
            ws.shutdown_start = real
        fs = {k: v.replace(STATE, "<STATE>") for k, v in files(os.path.join(STATE, "steward")).items()
              if k.endswith(("state.json", "log.jsonl", "quota.json"))}
        rec["poll"] = {"calls": [list(c) for c in CALLS], "diag": [d for d in DIAG if d[0].startswith("steward_quota")],
                       "q": {k: (list(v) if isinstance(v, list) else v) for k, v in ((k, ws._QUOTA.get(k)) for k in ("level", "ok_polls", "closed", "closed_at", "stopped"))},
                       "files": fs}
        sp = os.path.join(STATE, "settings.json")
        try:
            rec["poll"]["settings"] = json.load(open(sp))
        except Exception:     # noqa: BLE001
            rec["poll"]["settings"] = None
    # direct
    seed_world()
    inject(spec)
    sid = "Bad Sid!" if spec["k"] == "invalid_sid" else "beta"
    try:
        r = ws.shutdown_start(sid)
        rec["direct"] = {"cls": "ok", "exc": "", "ret_ok": bool(isinstance(r, dict) and r.get("ok"))}
    except BaseException as e:      # noqa: BLE001
        rec["direct"] = {"cls": "raised", "exc": type(e).__name__, "ret_ok": False}
    cases.append(rec)
control = next(c for c in cases if c["name"] == "control_none")
json.dump({"usage": USAGE, "settings": SETTINGS, "seed": control.pop("seed"), "now": NOW[0], "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:22], c["direct"]["cls"], c.get("poll", {}).get("diag")) for c in cases])
