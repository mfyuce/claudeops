# Python kehaneti (realports_wire paritesi): GERÇEK web_steward işlevleri, yalnız dış durum okumaları (cwd, cli, instances,
# provider resume id, jsonl yolu, proje çözümü, tarama) yamalı. stdin = {"resume","live","mme","launch"} vakaları, stdout = sonuçlar.
import json, os, re, sys, types
from claudeops.commands import web_steward as ws
from claudeops import steward as sw
from claudeops import instances as inst_mod
import claudeops.providers.claude_provider as cp

inp = json.load(sys.stdin)
ws.sw.log_event = lambda *a, **k: None
out = {"resume": [], "live": [], "mme": [], "launch": []}

for c in inp["resume"]:
    ws._cwd_resolver = lambda c=c: (lambda n: c["cwd"])
    ws._project_cli = lambda n, c=c: c["cli"]
    ws._last_launch = lambda n, c=c: c.get("last")
    ws.get_provider = lambda cli, c=c: types.SimpleNamespace(resolve_resume_id=lambda cwd, session_name="": c.get("rid"))
    cp.jsonl_path_for = lambda cwd, sid, c=c: c["path"] if sid else None
    cfg = sw.Config(ho_on_open=c["ho_on_open"], resume_max_context_tokens=c["limit"])
    lacks = ws._resume_lacks_ho("alfa", cfg)
    done = ws._resume_ho_done("alfa")
    over = ws._oversized_resume("alfa", cfg)
    # `_ensure_running` başındaki dal (web_steward.py `ho_jsonl = ...` .. `big = _oversized_resume`)
    fresh = c["fresh"]
    ho_jsonl = "" if fresh else lacks
    big = 0
    ho = False
    if ho_jsonl:
        ho = True
    elif not fresh and done:
        fresh = True
    elif not fresh:
        big = over
        if big:
            fresh = True
    out["resume"].append({"lacks": bool(lacks), "done": bool(done), "over": over,
                          "policy": {"fresh": fresh, "ho_on_open": ho, "big": int(big)}})

REG = ["alfa", "beta"]
def proj_of(n):
    for p in REG:
        if re.match(r"^%s(\d|_|$)" % p, n):
            return types.SimpleNamespace(name=p)
    return None
BP = inp["blueprints"]
for c in inp["live"]:
    scan = [types.SimpleNamespace(name=n) for n in c["scan"]]
    ws._running = lambda n, scan=scan: next((s for s in scan if s.name == n), None)
    ws._scan = lambda scan=scan: scan
    ws.sw.load_projects = lambda sid: {}
    ws._world = lambda sid: None
    ws._project_for_session = lambda n, projects, world: proj_of(n)
    inst_mod.get_instance = lambda n: ({"blueprint": BP[n]} if n in BP else None)
    out["live"].append([s.name for s in ws._live_sessions(c["target"])])

for c in inp["mme"]:
    ws._project_cli = lambda n, c=c: c["cli"]
    ws._main_default_model = lambda c=c: c["default"]
    p = sw.Project(name="alfa", phase=c["phase"], model=c["pmodel"], effort=c["peffort"])
    cfg = sw.Config(planned_model=c["planned_model"], planned_effort=c["planned_effort"],
                    planning_model=c["planning_model"], planning_effort=c["planning_effort"])
    out["mme"].append(list(ws._main_model_effort(p, cfg, "alfa1")))

for c in inp["launch"]:
    ws._project_cli = lambda n, c=c: c["cli"]
    ws._last_launch = lambda n, c=c: c.get("last")
    out["launch"].append(ws._launch_kwargs("alfa", "m", "e"))

print(json.dumps(out))
