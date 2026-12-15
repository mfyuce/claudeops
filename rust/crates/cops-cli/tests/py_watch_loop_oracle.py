"""watch.watch_loop / _wait_with_ticks / _DiagLogHandler, GERÇEK Python; sahte taşıyıcı, saat, uyku, tuş. stdin: senaryo."""
import json, sys, threading, logging
sys.dont_write_bytecode = True
from claudeops.commands import watch as w
spec = json.load(sys.stdin)
if spec.get("kind") == "diag":
    emitted = []
    w.diag_log = lambda event, **d: emitted.append([event, d])
    now = [0.0]
    h = w._DiagLogHandler(spec["target"], clock=lambda: now[0])
    for t, logger, level, msg, exc in spec["records"]:
        now[0] = t
        ei = None
        if exc:
            x = type(exc[0], (Exception,), {})(exc[1]); ei = (type(x), x, None)
        rec = logging.LogRecord(logger, getattr(logging, level), "f", 1, msg, None, ei)
        h.emit(rec)
    print(json.dumps(emitted, ensure_ascii=True)); sys.exit()

class Out:
    def __init__(self): self.buf = []
    def write(self, d): self.buf.append(d)
    def flush(self): pass
out = Out()
now = [0.0]; log = []
screen = w.Screen(out, "t", size_fn=lambda: (80, 24), bracketed_paste=False)
v = w.Viewer("h", "s", screen, resize=False, clock=lambda: now[0])
stop = threading.Event()
sleeps = [0]
def sleep(s):
    log.append(["sleep", s]); now[0] += s; sleeps[0] += 1
    if sleeps[0] >= spec["max_sleeps"]: stop.set()
class T:
    def __init__(self, name, calls): self.name, self.calls = name, [list(c) for c in calls]
    def frames(self, stop_, tick):
        log.append(["run", self.name, tick() if callable(tick) else tick])
        if not self.calls:
            stop.set(); return
        for ev in self.calls.pop(0):
            if stop_.is_set(): return
            now[0] += ev.get("dt", 0.0)
            k = ev["k"]
            if k == "frame": yield ev["frame"]
            elif k == "none": yield None
            elif k == "raise": raise w.TransportError(ev["detail"], auth=ev.get("auth", False))
class Keys:
    def __init__(self, chunks): self.chunks = list(chunks)
    def poll(self): return self.chunks.pop(0) if self.chunks else ""
ws = T("ws", spec["ws"]) if spec["has_ws"] else None
rest = T("rest", spec["rest"])
keys = Keys(spec["keys"]) if spec.get("keys") is not None else None
if spec.get("popup"):
    v.apply_failure("x" * 30, severe=True)
w.watch_loop(v, ws, rest, mode=spec["mode"], stop=stop, keys=keys, backoff=w.Backoff(rand=lambda: 0.5),
             clock=lambda: now[0], sleep=sleep)
print(json.dumps({"out": "".join(out.buf), "log": log, "state": [v.state, v.detail, v.severe, v.transport_name, v.retry_in],
                  "stopped": stop.is_set()}, ensure_ascii=True))
