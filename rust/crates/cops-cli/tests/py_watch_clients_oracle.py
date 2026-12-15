"""watch.py InputSender / HistoryClient / ActionRunner GERÇEK Python (sahte urlopen/kilit/eylem). stdin {"mode", ...}."""
import json, sys, threading, time, urllib.error
sys.dont_write_bytecode = True
from types import SimpleNamespace as NS
from claudeops.commands import watch as w
from claudeops import window_actions as wa
spec = json.load(sys.stdin)
mode = spec["mode"]
log = []
w.diag_log = lambda *a, **k: None

def wait_for(cond, what):
    t0 = time.time()
    while not cond():
        if time.time() - t0 > 10: raise SystemExit(f"zaman aşımı: {what}")
        time.sleep(0.002)

def tok():
    t = spec.get("token", "tok")
    if t is None: raise w.TransportError("tokensiz", auth=True)
    return t

class Resp:
    def __init__(s, b): s.b = b
    def __enter__(s): return s
    def __exit__(s, *a): return False
    def read(s): return s.b

gate = threading.Event()
if not spec.get("gate"): gate.set()
calls = [0]
replies = list(spec.get("replies", []))
def fake_open(req, timeout=None):
    entry = ["call", req.full_url, req.get_header("Authorization"), req.get_header("Content-type"),
             req.data.decode() if req.data is not None else None, timeout, req.get_method()]
    log.append(entry); calls[0] += 1
    gate.wait(10)
    r = replies.pop(0) if replies else {"body": json.dumps({"ok": True})}
    if "http" in r: raise urllib.error.HTTPError(req.full_url, r["http"], "x", {}, None)
    if "urlerr" in r: raise urllib.error.URLError(r["urlerr"])
    if "oserr" in r: raise OSError(r["oserr"])
    return Resp(r["body"].encode())

out = []
if mode == "sender":
    n = [0]
    def uuid4():
        n[0] += 1; return NS(hex=f"id{n[0]:04d}")
    w.uuid.uuid4 = uuid4
    s = w.InputSender(8765, spec["host"], spec["session"], read_token=tok, urlopen=fake_open)
    for op in spec["ops"]:
        k = op[0]
        if k == "submit":
            try: out.append(s.submit(op[1], op[2]))
            except ValueError as e: out.append("ValueError")
        elif k == "wait_idle": wait_for(lambda: s.inflight() == 0, "idle"); out.append(None)
        elif k == "take": out.append([list(x) for x in s.take_results()])
        elif k == "inflight": out.append(s.inflight())
        elif k == "release": gate.set(); out.append(None)
        elif k == "wait_calls": wait_for(lambda: calls[0] >= op[1], "calls"); out.append(None)
        elif k == "close": s.close(op[1]); out.append(None)
elif mode == "history":
    h = w.HistoryClient(8765, spec["host"], spec["session"], read_token=tok, urlopen=fake_open)
    for op in spec["ops"]:
        k = op[0]
        if k == "request": h.request(op[1], op[2]); out.append(None)
        elif k == "wait_calls": wait_for(lambda: calls[0] >= op[1], "calls"); out.append(None)
        elif k == "release": gate.set(); out.append(None)
        elif k == "wait_idle": wait_for(lambda: not h.busy(), "idle"); out.append(None)
        elif k == "busy": out.append(h.busy())
        elif k == "take": out.append([[a, b, p, e] for a, b, p, e in h.take_results()])
        elif k == "close": h.close(); out.append(None)
else:
    runs = list(spec["runs"]); locks = list(spec["locks"])
    rgate = threading.Event()
    class Lock:
        def __init__(s, behaviour): s.b = behaviour
        def acquire(s):
            log.append(["acquire", s.b])
            if s.b == "busy": raise wa.ActionBusy("bu oturumda başka bir pencere eylemi sürüyor")
            if s.b == "other": raise KeyError("x")
        def release(s): log.append(["release"])
    def lock_factory(host, name):
        log.append(["lock", host, name]); return Lock(locks.pop(0))
    def run(client, action_id, host, session, on_step=None, **kw):
        r = runs.pop(0)
        log.append(["run", action_id, host, session]); calls[0] += 1
        for st in r.get("steps", []): on_step(st)
        if r.get("gate"): rgate.wait(10)
        if r.get("raise"): raise type(r["raise"], (Exception,), {})("x")
        ok, msg = r["result"]; return wa.Result(ok, msg)
    a = w.ActionRunner(8765, spec["host"], spec["session"], read_token_fn=lambda: "t", run=run, lock_factory=lock_factory)
    for op in spec["ops"]:
        k = op[0]
        if k == "start": out.append(a.start(op[1]))
        elif k == "wait_calls": wait_for(lambda: calls[0] >= op[1], "calls"); out.append(None)
        elif k == "wait_steps":   # son adım metni beklenen olana dek
            wait_for(lambda: a.progress()[1] == op[1], "step"); out.append(None)
        elif k == "progress": out.append(list(a.progress()))
        elif k == "busy": out.append(a.busy())
        elif k == "release": rgate.set(); out.append(None)
        elif k == "wait_idle": wait_for(lambda: not a.busy(), "idle"); out.append(None)
        elif k == "take":
            d = a.take_result(); out.append(None if d is None else [d[0], d[1].ok, d[1].message])
        elif k == "close":
            t0 = time.time(); a.close(op[1]); out.append(None)
print(json.dumps({"out": out, "log": log}, ensure_ascii=True))
