import json
import sys
from types import SimpleNamespace as N

# Kehanet (A1): GERÇEK `web_agents.handle_post` (+ gerçek `ucli_agents`: kayıt dosyası, `fold_text`, `mark_stopped`,
# `update_child`). Yalnız saat (`wa.time`, `ag.time`) ve `ops` (send/stop/sessions) yamalı/sahte; `ops` çağrı günlüğü ve
# defter dosyası çıktıdadır. web.py'nin `notify_status_changed` çağrısı (yanıt ok ise) günlüğe ["notify"] olarak eklenir.
from claudeops.commands import web_agents as wa
from claudeops import ucli_agents as ag

spec = json.loads(sys.stdin.read())
fake_time = N(time=lambda: spec["now"])
wa.time = fake_time
ag.time = fake_time
calls = []
scans = []      # tarama sayısı: ikincisinden başlayarak `running_after` (oturum arada kapandı)


def _sessions():
    if spec.get("sessions_error"):
        raise OSError("scan failed")
    scans.append(1)
    names = spec["running_after"] if len(scans) > 1 and "running_after" in spec else spec.get("running")
    return [N(name=n) for n in names or []]


def _send(name, text):
    calls.append(["send", name, text])
    return dict(spec.get("send_result") or {"ok": True})


def _stop(name):
    calls.append(["stop", name])
    return dict(spec.get("stop_result") or {"ok": True})


ops = N(sessions=_sessions, send=_send, stop=_stop)
c = spec.get("caller") or ["human", ""]
caller = (c[0], c[1])
try:
    body, status = wa.handle_post(spec["path"], spec["body"], caller, ops)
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
