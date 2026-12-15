# W92 kehaneti: gerçek `web._snapshot_save` (+ gerçek `_live_snapshot_entries`/`_live_mirror_entries`, `snapshot.save_snapshot`,
# `statedocs`, `claude_provider.jsonl_path_for/last_assistant_*`). Yamalı olanlar: `find_sessions` (süreç taraması), `mirrors.running_mirrors`
# (süreç taraması) ve `snapshot.time.time` (sabit damga). Gerçek süreç/tmux/xwininfo/wmctrl çağrılmaz. `prelude`: sys, json, os.
from types import SimpleNamespace as N
from claudeops.commands import web as w
from claudeops import snapshot as snap_mod
spec = json.loads(sys.stdin.read())
S = [N(name=r["name"], cwd=r["cwd"], model=r.get("model"), permission_mode=r.get("permission_mode"), effort=r.get("effort"),
       cli=r["cli"], sid=r.get("sid")) for r in spec["sessions"]]
w.find_sessions = lambda **kw: S
w.mirrors.running_mirrors = lambda *a, **k: {m: [1] for m in spec["mirrors"]}
snap_mod.time = N(time=lambda: spec["now"])
r = w._snapshot_save(lang=spec["lang"])
d = os.environ["CLAUDEOPS_DIR"]
files = {}
for n in sorted(os.listdir(d)):
    if n.startswith("snapshots.json") and not n.endswith(".lock"):
        with open(os.path.join(d, n), "rb") as f:
            files[n] = f.read().decode("utf-8")
db = None
if spec["backend"] != "files":
    from claudeops.store import default_store
    db = default_store().get_doc("snapshots", None)
print(json.dumps({"r": r, "files": files, "db": db}, ensure_ascii=False))
