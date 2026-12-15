# Python kehaneti (RealWireData paritesi): GERÇEK web_steward okuyucuları, geçici CLAUDEOPS_DIR üzerinde. stdin = {"names": [...]}.
import json, os, sys
from claudeops.commands import web_steward as ws
from claudeops import steward as sw
from claudeops import instances as inst_mod

names = json.load(sys.stdin)["names"]
projects = sw.load_projects("default")
world = ws._world("default")
res = ws._cwd_resolver()
out = []
for n in names:
    p = ws._project_for_session(n, projects, world)
    bp = (inst_mod.get_instance(n) or {}).get("blueprint")
    out.append({"project_of": p.name if p else None, "blueprint": bp, "cwd": res(n), "cli": ws._project_cli(n),
                "last_launch": ws._last_launch(n)})
print(json.dumps(out))
