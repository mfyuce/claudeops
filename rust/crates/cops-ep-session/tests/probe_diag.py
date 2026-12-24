# W76 kehaneti: gerçek `web._diag_ask` (+ gerçek `_generate_new_chat_name`, `_all_known_names`, `record_instance`, `forget_instance`,
# `ucli_cost.refusal`); yan etkili her şey yamalı (spawn_session, kilit, bekleme, tanılama, `_diag_status`, `diag_log_tail`).
# `prelude`: sys, json, os (parity testi ekler). Gerçek süreç/tmux/ağ YOK; `CLAUDEOPS_DIR` geçici. Çağrı günlüğü `probe_resume.py` biçimi.
import contextlib
import datetime as _dt
from types import SimpleNamespace as N
from claudeops import instances as _inst
from claudeops.commands import web as w
log = []
spec = json.loads(sys.stdin.read())
K = spec.get("knobs") or {}
def _mk(rows):
    return [N(name=a, base=b, pid=p, cwd=c, cli=cli, model="m", sid="", effort="medium") for a, b, p, c, cli in rows]
S = _mk(spec["running"])
w.find_sessions = lambda **kw: S
for n in spec.get("seed") or []:
    _inst.record_instance(n, blueprint=None, cwd="/tmp", cli="claude", model="m", permission_mode="auto", effort="medium", origin="diag")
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
    if K.get("spawn_err"):
        raise ValueError("kota yok")
    return "new"
w.spawn_session = _spawn
w._wait_stable = lambda name, timeout=0, stable_for=0: (log.append(f"wait_stable|{name}"), not K.get("nowait"))[1]
w._defers_first_prompt = lambda c: c == "claude" and not K.get("no_tmux")
def _first(name, cli, text, timeout):
    log.append(f"first_prompt|{name}|{cli}|{json.dumps(text, ensure_ascii=False)}|{timeout:g}")
    return K.get("send_fail") or ""
w._send_first_prompt = _first
w.diag_log = lambda event, **k: log.append("diag|" + event + "".join(f"|{a}={k[a]}" for a in sorted(k)))
w.detect_display = lambda: ":0"
w.REPO_DIR = spec["repo_dir"]
w.get_provider = lambda c: N(cli=c, permission_modes=lambda: ["pm-" + c, "other"])
w.default_model_for = lambda p: "dm-" + p.cli
w.default_effort_for = lambda p: "eff-" + p.cli
st = spec["status"]
w._diag_status = lambda live=None: {"web_pid": st["web_pid"], "web_uptime_seconds": st["web_uptime_seconds"],
                                    "gt": st.get("gt"), "windowless": st.get("windowless")}
w.diag_log_tail = lambda n: spec["tail"][-n:] if n > 0 else []
class _D(_dt.date):
    @classmethod
    def today(cls):
        return cls(2026, 12, 6)
w.datetime = N(date=_D, datetime=_dt.datetime, timedelta=_dt.timedelta, timezone=_dt.timezone, time=_dt.time)
data = spec["body"]; lang = spec["lang"]
# --- do_POST dağıtımı (web.py `/api/diag/ask`), bire bir ---
r = w._diag_ask(cli=str(data.get("cli", "")), extra_question=str(data.get("extra_question", "")), lang=lang)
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
