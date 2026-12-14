"""watch.SizeFollower / web._screen_locked / graphical_session.status / mirrors.focus_window GERÇEK Python işlevleri.
Kullanım: py_watch_oracle.py size|lock|focus  (girdi stdin JSON). PATH'teki sahte loginctl/wmctrl gerçek komut gibi koşar."""
import json, os, sys, urllib.error
sys.dont_write_bytecode = True
mode = sys.argv[1]
spec = json.load(sys.stdin)

if mode == "size":
    from claudeops.commands import watch
    now = [0.0]
    reqs = []
    replies = list(spec.get("replies", []))

    class Resp:
        def __init__(self, b): self.b = b
        def __enter__(self): return self
        def __exit__(self, *a): return False
        def read(self): return self.b

    def fake_urlopen(req, timeout=None):
        reqs.append({"url": req.full_url, "method": req.get_method(), "auth": req.get_header("Authorization"),
                     "ctype": req.get_header("Content-type"), "body": req.data.decode()})
        r = replies.pop(0)
        if "http" in r:
            raise urllib.error.HTTPError(req.full_url, r["http"], "x", {}, None)
        if "urlerr" in r:
            raise urllib.error.URLError(r["urlerr"])
        if "oserr" in r:
            raise OSError(r["oserr"])
        return Resp(r["body"].encode())

    tok = spec.get("token", "tok")
    def read_token():
        if tok is None:
            raise watch.TransportError("tokensiz", auth=True)
        return tok

    f = watch.SizeFollower(8765, spec.get("host", "local"), spec.get("session", "s1"), delay=spec.get("delay", 0.8),
                           read_token=read_token, urlopen=fake_urlopen, clock=lambda: now[0], start=lambda fn: fn())
    states = []
    def snap():
        states.append([f.disabled, f.sent_any, f.last_error, f._candidate, f._last_sent, f._inflight])
    for op in spec["ops"]:
        if "t" in op: now[0] = op["t"]
        if op["op"] == "observe":
            f.observe(tuple(op["window"]), tuple(op["expected"]) if op["expected"] else None)
        else:
            f.release()
        snap()
    print(json.dumps({"states": states, "reqs": reqs}, sort_keys=True))
elif mode == "lock":
    from claudeops.commands import web
    from claudeops import graphical_session as gs
    st = gs.status(user=spec["user"])
    print(json.dumps({"locked": web._screen_locked(), "ok": st["ok"], "own": st["own"], "active_user": st["active_user"],
                      "other_active": st["other_active"], "error": st.get("error")}, sort_keys=True))
else:
    from claudeops import mirrors
    print(json.dumps({"ok": mirrors.focus_window(spec["spec"], spec["display"])}))
