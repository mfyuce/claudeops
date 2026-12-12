import json
import sys
from types import SimpleNamespace as N
from urllib.parse import parse_qs

# Kehanet: GERÇEK `web_agents.handle_get` (+ gerçek `ucli_agents`, `ucli_client`, `ucli_ask`, `ucli_cost`, `review`,
# `settings`). Yalnız ağ/ikili/saat yamalı: `ucli_provider._live_models` (Evren canlı liste), `session_cap_refusal`
# (`--help` ikili yoklaması), `time.time`, `ops.sessions`. Dosyalar (ayar, defter, günlükler) çağıran tarafından
# HOME/CLAUDEOPS_DIR altına yazılmıştır; bu betik yalnız okur.
from claudeops.commands import web_agents as wa
from claudeops.providers import ucli_provider as up

spec = json.loads(sys.stdin.read())
up._live_models = lambda: list(spec.get("live_models") or [])
up.session_cap_refusal = lambda service, model: (spec.get("blocks") or {}).get(f"{service}|{model}", "")
wa.time = N(time=lambda: spec["now"])


def _sessions():
    if spec.get("sessions_error"):
        raise OSError("scan failed")
    return [N(name=n) for n in spec.get("running") or []]


ops = N(sessions=_sessions)
c = spec.get("caller") or ["human", ""]
caller = (c[0], c[1])
try:
    body, status = wa.handle_get(spec["path"], parse_qs(spec.get("query") or ""), caller, ops)
    print(json.dumps({"s": status, "b": json.dumps(body)}))
except Exception as e:  # yakalanmayan istisna: sunucuda 500/kesik yanıt
    print(json.dumps({"raised": e.__class__.__name__}))
