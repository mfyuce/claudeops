# W99 kehaneti: gerçek `web._snapshot_resume` (+ gerçek `_start`, `_register_project`, `record_instance`, roster yazımı); yan etkili
# her şey yamalı (spawn_session, kill, kilit, bekleme, güven diyaloğu, tanılama). Çağrı günlüğü `probe.py` ile aynı biçimde.
# `prelude`: sys, json, os (parity testi ekler). Gerçek süreç/tmux/ağ YOK; `CLAUDEOPS_DIR` geçici.
import contextlib
from types import SimpleNamespace as N
from claudeops.commands import web as w
log = []
spec = json.loads(sys.stdin.read())
K = spec.get("knobs") or {}
def _mk(rows):
    return [N(name=a, base=b, pid=p, cwd=c, cli=cli, model="m", sid="", effort="medium") for a, b, p, c, cli in rows]
S = _mk(spec["running"])
_next_pid = [5000]
w.find_sessions = lambda **kw: S
w._shared_find_sessions = lambda since: S
@contextlib.contextmanager
def _traced_lock(timeout=None):
    if K.get("lock_err"):
        raise TimeoutError(K["lock_err"])
    log.append(f"lock|{float(timeout):g}")
    try:
        yield
    finally:
        log.append("unlock")
w.guard_lock = _traced_lock
def _spawn(**kw):
    log.append("spawn|" + "|".join(f"{k}={kw[k]}" for k in sorted(kw)))
    if kw["name"] in (K.get("spawn_err") or []):
        raise ValueError("kota yok")
    _next_pid[0] += 1
    S.append(N(name=kw["name"], base=kw["name"], pid=_next_pid[0], cwd=kw["cwd"], cli=kw["cli"], model="m", sid="", effort="medium"))
    return "new"
w.spawn_session = _spawn
w._wait_stable = lambda name, timeout=0, stable_for=0: (log.append(f"wait_stable|{name}"), name not in (K.get("nowait") or []))[1]
w._died_within = lambda name, secs: (log.append(f"died_within|{name}"), name in (K.get("died") or []))[1]
w.trust_dialog.handle = lambda name, registered=False, **k: (log.append(f"trust|{name}|{registered}"), (K.get("trust") or {}).get(name, "none"))[1]
w.web_agents.parent_closed = lambda n, ops: log.append(f"parent_closed|{n}")
w.ucli_cost.release = lambda n: log.append(f"release|{n}")
_DIAG_WL = ("start_refused",)
w.diag_log = lambda event, **k: log.append(f"diag|{event}") if event in _DIAG_WL else None
w.inst_mod.mark_started = lambda name, cli, model, permission_mode, effort, **kw: log.append(f"mark_started|{name}|{cli}|{model}|{permission_mode}|{effort}")
w.detect_display = lambda: ":0"
w.default_model_for = lambda p: "dm"
w.default_effort_for = lambda p: "medium"
w.time.sleep = lambda s: None
data = spec["body"]; lang = spec["lang"]
# --- do_POST dağıtımı (web.py `/api/snapshot/resume`), bire bir ---
saved_at = data.get("saved_at")
try:
    saved_at = float(saved_at) if saved_at is not None else None
except (TypeError, ValueError):
    r = {"ok": False, "error": "saved_at must be a number"}
else:
    r = w._snapshot_resume(saved_at=saved_at, hidden=bool(data.get("hidden", False)), lang=lang, port=8765)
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
