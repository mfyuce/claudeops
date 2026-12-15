"""watch.py ağ kapıları, GERÇEK Python (urllib + websockets) canlı sahte sunucuya karşı. stdin {"mode","port",...}.
ws: {"want": N} -> N öğe sonra durur; çıktı {"items": [...], "err": [detail, auth] | null}
get: -> {"frame": ..} | {"err": [detail, auth]};  post: {"body": str} -> [ok, text]"""
import json, sys, threading, urllib.error, urllib.request
sys.dont_write_bytecode = True
from claudeops.commands import watch as w
spec = json.load(sys.stdin)
port, mode = spec["port"], spec["mode"]
tok = lambda: "tok"
if mode == "ws":
    t = w.WsTransport(port, "", "s", connect=w.import_ws_connect(), read_token=tok)
    stop, items, err = threading.Event(), [], None
    try:
        for f in t.frames(stop, 0.2):
            items.append(f)
            if len(items) >= spec["want"]:
                stop.set()
    except w.TransportError as e:
        err = [e.detail, bool(e.auth)]
    print(json.dumps({"items": items, "err": err}, ensure_ascii=True))
elif mode == "get":
    t = w.RestTransport(port, "", "s", read_token=tok)
    try:
        print(json.dumps({"frame": t.fetch()}, ensure_ascii=True))
    except w.TransportError as e:
        print(json.dumps({"err": [e.detail, bool(e.auth)]}, ensure_ascii=True))
else:
    req = urllib.request.Request(f"http://127.0.0.1:{port}/api/term/resize", data=spec["body"].encode(), method="POST",
                                 headers={"Authorization": "Bearer tok", "Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=w.HTTP_TIMEOUT_SECONDS) as resp:
            out = [True, resp.read().decode()]
    except urllib.error.HTTPError as e:
        e.close(); out = [False, f"http {e.code}"]
    except (urllib.error.URLError, OSError, TimeoutError) as e:
        out = [False, str(getattr(e, "reason", None) or e)]
    print(json.dumps(out, ensure_ascii=True))
