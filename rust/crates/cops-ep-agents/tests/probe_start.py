import builtins
import json
import sys
from types import SimpleNamespace as N

# Kehanet (A2): GERÇEK `web_agents.handle_post("/api/agents/start")` (+ gerçek `ucli_agents`: kayıt dosyası, `reserve_child`,
# `fold_text`, `parent_caps`, `max_cost_usd`; gerçek `models_catalog`). Yamalı olanlar: saat (`wa.time`, `ag.time`), ağ/ikili
# (`ucli_provider._live_models`, `session_cap_refusal`), `ag.read_cmdline` (/proc yerine spec argv), `authz.emit_child` ve `ops`
# (sessions/name_taken/register/forget/start/stop/send). `ops` ve `emit_child` çağrı günlüğü, web.py'nin başarıda `notify`si ve
# defter dosyası çıktıdadır. Gerçek spawn/tmux/oturum YOK.
from claudeops import authz
from claudeops import ucli_agents as ag
from claudeops.commands import web_agents as wa
from claudeops.providers import ucli_provider as up

spec = json.loads(sys.stdin.read())
fake_time = N(time=lambda: spec["now"])
wa.time = fake_time
ag.time = fake_time
up._live_models = lambda: list(spec.get("live_models") or [])
up.session_cap_refusal = lambda service, model: ""
ag.read_cmdline = lambda pid: list(spec.get("argv") or [])
calls = []


def _raise(cls):
    raise getattr(builtins, cls)("x")


def _emit_child(host, parent, child):
    calls.append(["emit_child", host, parent, child])
    if spec.get("emit_raises"):
        _raise(spec["emit_raises"])


authz.emit_child = _emit_child


def _sessions():
    if spec.get("sessions_error"):
        raise OSError("scan failed")
    return [N(name=n, **v) for n, v in (spec.get("sessions") or {}).items()]


def _name_taken(name):
    calls.append(["name_taken", name])
    return name in (spec.get("taken") or [])


def _register(name, cwd, model, pm, effort):
    calls.append(["register", name, cwd, model, pm, effort])
    if spec.get("register_raises"):
        _raise(spec["register_raises"])


def _forget(name):
    calls.append(["forget", name])
    if spec.get("forget_raises"):
        raise RuntimeError("x")


def _start(name, model, permission_mode, effort, cli_opts):
    calls.append(["start", name, model, permission_mode, effort, cli_opts])
    if spec.get("start_raises"):
        _raise(spec["start_raises"])
    return dict(spec.get("start_result") or {"ok": True})


def _send(name, text):
    calls.append(["send", name, text])
    return dict(spec.get("send_result") or {"ok": True})


def _stop(name):
    calls.append(["stop", name])
    if spec.get("stop_raises"):
        raise RuntimeError("x")
    return dict(spec.get("stop_result") or {"ok": True})


ops = N(sessions=_sessions, name_taken=_name_taken, register=_register, forget=_forget, start=_start, send=_send, stop=_stop)
c = spec.get("caller") or ["human", ""]
caller = (c[0], c[1])
try:
    body, status = wa.handle_post("/api/agents/start", spec["body"], caller, ops)
    if body.get("ok"):
        calls.append(["notify"])
    try:
        with open(spec["ledger_path"]) as f:
            ledger = f.read()
    except OSError:
        ledger = None
    print(json.dumps({"s": status, "b": json.dumps(body), "calls": calls, "ledger": ledger}))
except Exception as e:  # yakalanmayan istisna: sunucuda 500/kesik yanıt
    print(json.dumps({"raised": e.__class__.__name__, "calls": calls}))
