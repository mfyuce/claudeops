"""watch.py ContextClient + context_text_from_facts GERÇEK Python. stdin {"mode":"facts"|"client", ...}."""
import json, sys, urllib.error
sys.dont_write_bytecode = True
from types import SimpleNamespace as NS
from claudeops.commands import watch as w
spec = json.load(sys.stdin)
if spec["mode"] == "facts":
    print(json.dumps([w.context_text_from_facts(d, s) for d, s in spec["cases"]], ensure_ascii=True)); sys.exit()
now = [0.0]; log = []
replies = list(spec["replies"])
viewer = NS(context_text=spec.get("initial", ""))
class Resp:
    def __init__(s, b): s.b = b
    def __enter__(s): return s
    def __exit__(s, *a): return False
    def read(s): return s.b
def urlopen(req, timeout=None):
    log.append(["get", req.full_url, req.get_header("Authorization"), timeout])
    r = replies.pop(0)
    now[0] = r["t"]
    if "http" in r: raise urllib.error.HTTPError(req.full_url, r["http"], "x", {}, None)
    if "oserr" in r: raise OSError(r["oserr"])
    return Resp(r["body"].encode())
def tok():
    if spec.get("token", "tok") is None: raise w.TransportError("tokensiz", auth=True)
    return spec.get("token", "tok")
c = w.ContextClient(8765, spec["host"], spec["session"], viewer, read_token=tok, urlopen=urlopen, clock=lambda: now[0])
outs = []
for _ in range(len(spec["replies"])):
    c.fetch_once(); outs.append(viewer.context_text)
print(json.dumps({"outs": outs, "log": log}, ensure_ascii=True, sort_keys=True))
