import json
import os
import sys
from types import SimpleNamespace as N

# Kehanet (A3): GERÇEK `web_agents.parent_closed` / `_stop_children` / `reap` (+ gerçek `ucli_agents`: defter dosyası,
# `children_of`, `mark_stopped`, `is_live`, `revoke_parent`, token dosyaları, `_MISSES`). Yamalı olanlar yalnız saat
# (`wa.time`, `ag.time`), `_cost_usd` (spec haritası) ve `diag_log` (olay adları kaydedilir). `ops` sahte: sessions/stop çağrı
# günlüğü. `steps` sırayla koşar (reap iki gözlem ister); her adımın dönüşü + çağrıları + olayları, sonda defter baytı,
# token dosyası adları ve `_MISSES` çıktıdadır. Gerçek tmux/oturum/canlı dizin YOK.
from claudeops import ucli_agents as ag
from claudeops.commands import web_agents as wa

spec = json.loads(sys.stdin.read())
fake_time = N(time=lambda: spec["now"])
wa.time = fake_time
ag.time = fake_time
wa._cost_usd = lambda n: float((spec.get("cost") or {}).get(n, 0.0))
calls = []
events = []
wa.diag_log = lambda event, **kw: events.append(event)
for k, v in (spec.get("misses") or {}).items():
    wa._MISSES[k] = v


def run_step(step):
    del calls[:]
    del events[:]
    running = list(step.get("running") or [])

    def _sessions():
        calls.append(["sessions"])
        if step.get("sessions_error"):
            raise OSError("scan failed")
        return [N(name=n) for n in running]

    def _stop(name):
        calls.append(["stop", name])
        if name in (spec.get("stop_raises") or []):
            raise RuntimeError("kill failed")
        if name in (spec.get("stop_fail_dict") or []):
            return {"ok": False, "error": "kill failed"}
        if name in (spec.get("stop_not_running") or []):
            return {"ok": False, "error": "not_running"}
        return {"ok": True}

    ops = N(sessions=_sessions, stop=_stop)
    try:
        if step["op"] == "parent_closed":
            ret = wa.parent_closed(step["name"], ops)
        else:
            ret = wa.reap(ops)
        return {"ret": ret, "calls": list(calls), "events": list(events)}
    except Exception as e:  # yakalanmayan istisna (olmamalı: "asla fırlatmaz")
        return {"raised": e.__class__.__name__, "calls": list(calls)}


results = [run_step(s) for s in spec["steps"]]
try:
    with open(spec["ledger_path"]) as f:
        ledger = f.read()
except OSError:
    ledger = None
try:
    tokens = sorted(os.listdir(ag.TOKEN_DIR))
except OSError:
    tokens = []
print(json.dumps({"results": results, "ledger": ledger, "tokens": tokens, "misses": sorted([k, v] for k, v in wa._MISSES.items())}))
