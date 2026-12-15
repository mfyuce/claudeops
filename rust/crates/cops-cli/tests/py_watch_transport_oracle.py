"""watch.py taşıyıcıları GERÇEK Python. stdin {"mode", ...}."""
import json, os, sys, threading, urllib.error
sys.dont_write_bytecode = True
from claudeops.commands import watch as w
spec = json.load(sys.stdin)
mode = spec["mode"]
def te(e): return {"detail": e.detail, "auth": e.auth}

if mode == "static":
    out = {"token": [], "q": [w._query(h, n) for h, n in spec["names"]], "wq": [w._ws_query(h, n) for h, n in spec["names"]],
           "parse": [w._parse_term_message(m) for m in spec["msgs"]], "wserr": []}
    for p in spec["paths"]:
        try: out["token"].append({"ok": w.read_token(p)})
        except w.TransportError as e: out["token"].append({"err": te(e)})
    class E(Exception): pass
    for e in spec["excs"]:
        x = type(e["type"], (Exception,), {})(e["msg"]) if e["msg"] else type(e["type"], (Exception,), {})()
        if e.get("status") is not None:
            setattr(x, "status_code", e["status"])
        out["wserr"].append(te(w._ws_error(x)))
    out["consts"] = [w.HTTP_TIMEOUT_SECONDS, w.REST_LIVE_INTERVAL_SECONDS, w.REST_WAITING_INTERVAL_SECONDS, w.WS_SILENCE_SECONDS,
                     w.WS_MAX_MESSAGE_BYTES, w.WS_POLL_INTERVAL_SECONDS, w.WS_CLOSE_TIMEOUT_SECONDS]
    print(json.dumps(out, ensure_ascii=True, sort_keys=True)); sys.exit()

now = [spec.get("t0", 0.0)]
log = []
stop = threading.Event()
limit = spec["stop_after"]
items = []
tok = spec.get("token", "tok")
def read_tok():
    if tok is None: raise w.TransportError("tokensiz", auth=True)
    return tok

if mode == "ws":
    script = list(spec["script"])
    class Conn:
        def recv(self, timeout):
            log.append(["recv", timeout])
            s = script.pop(0)
            now[0] += s.get("dt", 0.0)
            if s.get("timeout"): raise TimeoutError()
            if "err" in s:
                e = s["err"]; x = type(e["type"], (Exception,), {})(e["msg"]) if e["msg"] else type(e["type"], (Exception,), {})()
                if e.get("status") is not None: setattr(x, "status_code", e["status"])
                raise x
            return s["msg"]
        def close(self): log.append(["close"])
    def connect(url, **kw):
        log.append(["connect", url, sorted(kw.items())])
        if spec.get("connect_err"):
            e = spec["connect_err"]; x = type(e["type"], (Exception,), {})(e["msg"]) if e["msg"] else type(e["type"], (Exception,), {})()
            if e.get("status") is not None: setattr(x, "status_code", e["status"])
            raise x
        return Conn()
    t = w.WsTransport(8765, spec["host"], spec["session"], connect=connect, read_token=read_tok, clock=lambda: now[0])
else:
    replies = list(spec["replies"])
    class Resp:
        def __init__(s, b): s.b = b
        def __enter__(s): return s
        def __exit__(s, *a): return False
        def read(s): return s.b
    def urlopen(req, timeout=None):
        log.append(["get", req.full_url, req.get_header("Authorization"), timeout])
        r = replies.pop(0)
        now[0] += r.get("dt", 0.0)
        if "http" in r: raise urllib.error.HTTPError(req.full_url, r["http"], "x", {}, None)
        if "urlerr" in r: raise urllib.error.URLError(r["urlerr"])
        if "oserr" in r: raise OSError(r["oserr"])
        return Resp(r["body"].encode())
    def sleep(s): log.append(["sleep", s]); now[0] += s
    t = w.RestTransport(8765, spec["host"], spec["session"], read_token=read_tok, urlopen=urlopen, clock=lambda: now[0], sleep=sleep)

err = None
try:
    for it in t.frames(stop, spec["tick"]):
        items.append(it)
        if len(items) >= limit: stop.set()
except w.TransportError as e:
    err = te(e)
print(json.dumps({"items": items, "log": log, "err": err, "url": t.url}, ensure_ascii=True, sort_keys=True))
