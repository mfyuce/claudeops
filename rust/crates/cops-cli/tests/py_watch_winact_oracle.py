"""window_actions GERÇEK Python. stdin {"mode": ...}."""
import json, sys, urllib.error
sys.dont_write_bytecode = True
from claudeops import window_actions as wa
spec = json.load(sys.stdin)
mode = spec["mode"]
if mode == "paths":
    print(json.dumps([wa.ActionLock(h, n, directory=b).path for b, h, n in spec["cases"]], ensure_ascii=True)); sys.exit()
if mode == "lockprobe":
    l = wa.ActionLock("h", "n", directory=None) if False else wa.ActionLock.__new__(wa.ActionLock)
    l.path, l._fd = spec["path"], None
    try:
        l.acquire(); r = "ok"
    except wa.ActionBusy:
        r = "busy"
    l.release(); print(json.dumps(r)); sys.exit()
if mode == "helpers":
    out = {"spawn": [wa.spawn_fields(st, row, h) for st, row, h in spec["spawn"]],
           "find": [wa.find_row(st, h, n) for st, h, n in spec["find"]],
           "model": [wa._plausible_model(m) for m in spec["models"]],
           "target": [], "newname": []}
    for h, n in spec["targets"]:
        try: wa.check_target(h, n); out["target"].append("")
        except ValueError as e: out["target"].append(str(e))
    for n in spec["newnames"]:
        try: wa.check_new_name(n); out["newname"].append("")
        except ValueError as e: out["newname"].append(str(e))
    out["pre"] = [wa.preflight(wa.BY_ID[a], row, h, n) for a, row, h, n in spec["pre"]]
    print(json.dumps(out, ensure_ascii=True)); sys.exit()
if mode == "client":
    log = []; replies = list(spec["replies"])
    class Resp:
        def __init__(s, b): s.b = b
        def __enter__(s): return s
        def __exit__(s, *a): return False
        def read(s): return s.b
    def urlopen(req, timeout=None):
        log.append([req.get_method(), req.full_url, req.get_header("Authorization"), req.get_header("Content-type"),
                    req.data.decode() if req.data is not None else None, timeout])
        r = replies.pop(0)
        if "http" in r: raise urllib.error.HTTPError(req.full_url, r["http"], "x", {}, None)
        if "urlerr" in r: raise urllib.error.URLError(r["urlerr"])
        if "oserr" in r: raise OSError(r["oserr"])
        return Resp(r["body"].encode())
    def tok():
        if spec.get("token", "tok") is None: raise OSError("") if spec.get("tokerr") == "empty" else Exception("x")
        return spec.get("token", "tok")
    from claudeops.commands.watch import TransportError
    def tok2():
        t = spec.get("token", "tok")
        if t is None: raise TransportError(spec.get("tokdetail", "tokensiz"), auth=True)
        return t
    c = wa.PanelClient(8765, tok2, urlopen=urlopen)
    out = []
    for op in spec["ops"]:
        try: out.append(["ok", c.get(op[1]) if op[0] == "get" else c.post(op[1], op[2])])
        except wa.PanelError as e: out.append(["err", e.detail, e.auth])
    print(json.dumps({"out": out, "log": log}, ensure_ascii=True)); sys.exit()
# run: spec["cases"] = [{action,h,n,status,posts,new_name?}, ...]
res = []
for case in spec["cases"]:
    calls = []; steps = []
    posts = list(case["posts"])
    class Fake:
        def get(self, path, timeout=None):
            calls.append(["get", path])
            s = case["status"]
            if isinstance(s, dict) and "panel_err" in s: raise wa.PanelError(s["panel_err"])
            return s
        def post(self, path, payload, timeout=None):
            calls.append(["post", path, payload])
            r = posts.pop(0)
            if "panel_err" in r: raise wa.PanelError(r["panel_err"])
            return r
    r = wa.run_action(Fake(), case["action"], case["h"], case["n"], on_step=steps.append, new_name=case.get("new_name", ""))
    res.append({"ok": r.ok, "message": r.message, "name": r.name, "steps": steps, "calls": calls})
print(json.dumps(res, ensure_ascii=True))
