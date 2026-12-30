import contextlib
from types import SimpleNamespace as N
import sys
import contextlib
from types import SimpleNamespace as N
from claudeops.commands import web as w
log = []
spec = json.loads(sys.stdin.read())
K = spec.get("knobs") or {}
TRACE = bool(spec.get("trace"))     # parity_exec.rs: yan etki izi (lock/trust/bekle/release/...) EK satırlar; kapalıyken günlük biçimi DEĞİŞMEZ
def _mk(rows):
    return [N(name=a, base=b, pid=p, cwd=c, cli=cli, model="m", sid="", effort="medium") for a, b, p, c, cli in rows]
SCANS = spec.get("scans") or [spec["running"]]
S = _mk(SCANS[0])
_scan_n = [0]
def _shared(since):
    i = min(_scan_n[0], len(SCANS) - 1)
    _scan_n[0] += 1
    return _mk(SCANS[i])
w.find_sessions = lambda **kw: S
w._shared_find_sessions = _shared if TRACE else (lambda since: S)
@contextlib.contextmanager
def _traced_lock(timeout=None):
    if K.get("lock_err"):
        raise TimeoutError(K["lock_err"])
    log.append(f"lock|{float(timeout):g}")
    try:
        yield
    finally:
        log.append("unlock")
w.guard_lock = _traced_lock if TRACE else (lambda timeout=None: contextlib.nullcontext())
def _spawn(**kw):
    log.append("spawn|" + "|".join(f"{k}={kw[k]}" for k in sorted(kw)))
    on = K.get("spawn_err_on")
    if TRACE and on and (on == "all" or on == ("dry" if kw.get("dry_run") else "real")):
        raise ValueError(K.get("spawn_err_msg", "kota yok"))
    return "new"
w.spawn_session = _spawn
w.kill_session_and_parent = lambda pid, grace=None, name=None, create_time=None: (log.append(f"kill|pid={pid}|name={name}"), K.get("kill", "clean") if TRACE else "killed")[1]
w._wait_stable = (lambda name, timeout=0, stable_for=0: (log.append(f"wait_stable|{name}"), K.get("wait", True))[1]) if TRACE else (lambda name, timeout=0, stable_for=0: True)
w._died_within = (lambda name, secs: (log.append(f"died_within|{name}"), K.get("died", False))[1]) if TRACE else (lambda name, secs: False)
w.trust_dialog.handle = (lambda name, registered=False, **k: (log.append(f"trust|{name}|{registered}"), K.get("trust", "none"))[1]) if TRACE else (lambda *a, **k: "none")
w.web_agents.parent_closed = lambda n, ops: log.append(f"parent_closed|{n}")
w.ucli_cost.release = (lambda n: log.append(f"release|{n}")) if TRACE else (lambda n: None)
_DIAG_WL = ("start_refused", "adopt_preflight_refused", "adopt_refused")
w.diag_log = (lambda event, **k: log.append(f"diag|{event}") if event in _DIAG_WL else None) if TRACE else (lambda *a, **k: None)
if TRACE:
    import time as _time
    _time.sleep = lambda s: log.append(f"sleep|{float(s):g}")
    w.inst_mod.mark_started = lambda name, cli, model, permission_mode, effort, **kw: log.append(f"mark_started|{name}|{cli}|{model}|{permission_mode}|{effort}")
w.detect_display = lambda: ":0"
w.default_model_for = lambda p: "dm"
w.default_effort_for = lambda p: "medium"
import datetime as _dt, pathlib
class _D(_dt.date):
    @classmethod
    def today(cls):
        return cls(2026, 12, 6)
w.datetime = N(date=_D, datetime=_dt.datetime, timedelta=_dt.timedelta, timezone=_dt.timezone, time=_dt.time)
w.is_tmux_backed = lambda pid: pid != 999
w.tmux_host_pane = lambda pid, name, max_age=0.0: N(session="shell_x") if pid == 555 else None     # shell içinde elle açılan
w.open_dialog_reason = lambda cli, cwd, sid, pid, **kw: "session:x" if pid == 777 else ""
w.apply_handover_downgrades = lambda *a, **k: N(blocked="")
w.tmux_send_keys = lambda name, payload, settle_delay=0: (log.append(f"send|{name}|{payload}"), True)[1]
w.tmux_submit_pending = lambda n, p: True
w.send_lock = lambda name: contextlib.nullcontext(True)      # kapı parity_handover'da
w.pane_refusal = lambda name, cli: ""
w.HANDOVER_MSG_DEFAULT = "HO-TR"
w.HANDOVER_MSG_DEFAULT_EN = "HO-EN"
w.COMPACT_POLL_INTERVAL_SECONDS = 0
w.jsonl_path_for = lambda cwd, sid: None if cwd == "/nojsonl" else pathlib.Path("/x.jsonl")
_cnt = [0]
def _cs(p):
    _cnt[0] += 1
    return _cnt[0] - 1
w._count_compact_summaries = _cs
_real_gp = w.get_provider
class _P:
    def __init__(self, p): self._p = p
    def __getattr__(self, k): return getattr(self._p, k)
    def dismiss_stray_dialog(self, name): pass
w.get_provider = lambda c: _P(_real_gp(c))
a = spec["body"]; lang = spec["lang"]; c = spec["call"]
if c == "start":
    r = w._start(a["name"], model=a.get("model", ""), permission_mode=a.get("permission_mode", ""), effort=a.get("effort", ""),
                 fresh=bool(a.get("fresh")), cli=a.get("cli", ""), hidden=bool(a.get("hidden")), lang=lang)
elif c == "stop":
    r = w._stop(a["name"], lang=lang, exact=bool(a.get("exact")))
elif c == "close":
    r = w._close_project(a["name"], lang=lang)
elif c == "retire":
    r = w._retire(a["name"], lang=lang)
elif c == "handover":
    r = w._handover(a["name"], lang=lang, exact=bool(a.get("exact")), extra=a.get("extra", ""))
elif c == "compact":
    r = w._compact(a["name"], lang=lang)
elif c == "newchat":
    r = w._new_chat(a["name"], model=a.get("model", ""), permission_mode=a.get("permission_mode", ""), effort=a.get("effort", ""),
                    cli=a.get("cli", ""), lang=lang)
elif c == "adopt":
    r = w._adopt(a["old_name"], new_name=a.get("new_name", ""), model=a.get("model", ""), permission_mode=a.get("permission_mode", ""),
                 effort=a.get("effort", ""), lang=lang)
else:
    raise SystemExit("call?")
def rd(n):
    p = os.path.join(os.environ["CLAUDEOPS_DIR"], n)
    return open(p, encoding="utf-8").read() if os.path.exists(p) else None
def inst():
    t = rd("instances.json")
    if t is None:
        return None
    d = json.loads(t)
    for v in (d.get("instances") or {}).values():
        v["created_at"] = 0
    return d
print(json.dumps({"r": r, "calls": log, "roster": rd("roster.tsv"), "models": rd("models.tsv"), "instances": inst()}, ensure_ascii=False))
