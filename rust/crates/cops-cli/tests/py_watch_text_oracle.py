"""watch.py saf yardımcıları, GERÇEK Python işlevleri. stdin: {"fn": ad, "cases": [[arg,...],...]} -> sonuç listesi."""
import json, sys
sys.dont_write_bytecode = True
from claudeops.commands import watch as w
spec = json.load(sys.stdin)
fn = spec["fn"]
out = []
if fn == "char_width_all":
    out = [w.char_width(chr(o)) for o in range(0x110000) if not 0xD800 <= o <= 0xDFFF]
elif fn == "backoff":
    for c in spec["cases"]:
        seq = iter(c["rand"])
        b = w.Backoff(c["base"], c["cap"], rand=lambda: next(seq))
        r = []
        for op in c["ops"]:
            r.append(repr(b.next()) if op == "n" else b.reset())
        out.append(r)
else:
    f = getattr(w, fn)
    for a in spec["cases"]:
        try:
            r = f(*a)
        except ValueError as e:
            r = {"err": str(e)}
        if isinstance(r, tuple): r = list(r)
        out.append(r)
print(json.dumps(out, ensure_ascii=True))
