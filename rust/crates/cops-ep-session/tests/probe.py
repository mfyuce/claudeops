import contextlib
from types import SimpleNamespace as N
import sys
import contextlib
from types import SimpleNamespace as N
from claudeops.commands import web as w
log = []
spec = json.loads(sys.stdin.read())
S = [N(name=a, base=b, pid=p, cwd=c, cli=cli, model="m", sid="", effort="medium") for a, b, p, c, cli in spec["running"]]
w.find_sessions = lambda **kw: S
w._shared_find_sessions = lambda since: S
w.guard_lock = lambda timeout=None: contextlib.nullcontext()
w.spawn_session = lambda **kw: (log.append("spawn|" + "|".join(f"{k}={kw[k]}" for k in sorted(kw))), "new")[1]
w.kill_session_and_parent = lambda pid, grace=None, name=None: (log.append(f"kill|pid={pid}|name={name}"), "killed")[1]
w._wait_stable = lambda name, timeout=0, stable_for=0: True
w._died_within = lambda name, secs: False
w.trust_dialog.handle = lambda *a, **k: "none"
w.web_agents.parent_closed = lambda n, ops: log.append(f"parent_closed|{n}")
w.ucli_cost.release = lambda n: None
w.diag_log = lambda *a, **k: None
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
w.open_dialog_reason = lambda cli, cwd, sid, pid: "session:x" if pid == 777 else ""
w.apply_handover_downgrades = lambda *a, **k: N(blocked="")
w.tmux_send_keys = lambda name, payload, settle_delay=0: (log.append(f"send|{name}|{payload}"), True)[1]
w.tmux_submit_pending = lambda n, p: True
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
