"""watch.py girdi yardımcıları, GERÇEK Python. stdin {"fn", "cases"}; parser: cases = [[ [chunk, now], ...], ...]"""
import json, sys
sys.dont_write_bytecode = True
from claudeops.commands import watch as w
spec = json.load(sys.stdin)
fn, out = spec["fn"], []
if fn == "parser":
    for feeds in spec["cases"]:
        p, r = w.KeyParser(), []
        for chunk, now in feeds:
            r.append([["p" if isinstance(t, w.Paste) else "k", str(t)] for t in p.feed(chunk, now)])
        out.append(r)
else:
    f = getattr(w, fn)
    out = [f(*a) for a in spec["cases"]]
print(json.dumps(out, ensure_ascii=True))
