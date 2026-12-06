import contextlib
from types import SimpleNamespace as N
import sys
import contextlib
from types import SimpleNamespace as N
from claudeops.commands import web as w
log = []
spec = json.loads(sys.stdin.read())
S = [N(name=a, base=b, pid=p, cwd=c, cli=cli, model="m", sid="", ) for a, b, p, c, cli in spec["running"]]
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
else:
    raise SystemExit("call?")
def rd(n):
    p = os.path.join(os.environ["CLAUDEOPS_DIR"], n)
    return open(p, encoding="utf-8").read() if os.path.exists(p) else None
print(json.dumps({"r": r, "calls": log, "roster": rd("roster.tsv"), "models": rd("models.tsv")}, ensure_ascii=False))
