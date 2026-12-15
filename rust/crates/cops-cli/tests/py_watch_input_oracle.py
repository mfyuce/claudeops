"""watch.InputController GERÇEK Python (sahte gönderici/geçmiş/eylem/tty). stdin senaryo -> her op sonrası durum özeti."""
import json, sys
sys.dont_write_bytecode = True
from types import SimpleNamespace as NS
from claudeops.commands import watch as w
from claudeops import window_actions as wa
spec = json.load(sys.stdin)
if spec.get("mode") == "table":
    print(json.dumps({"actions": [[a.id, a.key, a.label, a.short, a.confirm, a.does] for a in wa.ACTIONS],
                      "consts": [w.TICK_SECONDS, w.INPUT_TICK_SECONDS, w.KEYS_MODE_SECONDS, w.ACTION_MODE_SECONDS,
                                 w.ACTION_CONFIRM_SECONDS, w.ACTION_RESULT_SECONDS, w.RAW_CONFIRM_SECONDS,
                                 w.RAW_IDLE_LOCK_SECONDS, w.RAW_COUNTDOWN_SECONDS, w.FLASH_OK_SECONDS, w.FLASH_ERR_SECONDS,
                                 w.COMPOSE_MAX_CHARS, w.HISTORY_MAX_REQUEST_LINES, w.HISTORY_SHRINK_GRACE_SECONDS,
                                 w.InputController.RAW_CHUNK_CHARS, w.HTTP_TIMEOUT_SECONDS],
                      "strs": [w.RAW_EXIT_KEY, w.STYLE_INPUT, w.STYLE_RAW, w.STYLE_HISTORY, w.INPUT_HINT]}, ensure_ascii=True))
    sys.exit()
class Out:
    def write(self, d): pass
    def flush(self): pass
now = [0.0]
size = [spec["cols"], spec["rows"]]
screen = w.Screen(Out(), "t", size_fn=lambda: tuple(size), bracketed_paste=False)
v = w.Viewer(spec["host"], spec["session"], screen, resize=False, clock=lambda: now[0])
log = []
class FSender:
    def __init__(s): s.seq = 0; s.q = []
    def submit(s, kind, payload): s.seq += 1; log.append(["submit", kind, payload]); return s.seq
    def take_results(s): o, s.q = s.q, []; return o
    def close(s, wait=2.0): log.append(["s_close"])
class FHist:
    def __init__(s): s.q = []
    def request(s, a, b): log.append(["h_req", a, b])
    def take_results(s): o, s.q = s.q, []; return o
    def close(s): log.append(["h_close"])
class FActs:
    def __init__(s): s.is_busy = False; s.prog = ("", ""); s.res = None; s.start_ok = True
    def busy(s): return s.is_busy
    def progress(s): return s.prog
    def start(s, i): log.append(["a_start", i]); return s.start_ok
    def take_result(s): o, s.res = s.res, None; return o
    def close(s, wait=0): log.append(["a_close"])
class FKeys:
    def set_passthrough(s, on): log.append(["pass", on])
snd = FSender(); hist = FHist() if spec.get("history") else None
acts = FActs() if spec.get("actions") else None
keys = FKeys() if spec.get("keys") else None
c = w.InputController(v, snd, history=hist, keys=keys, actions=acts, clock=lambda: now[0])
res = []
for op in spec["ops"]:
    if "t" in op: now[0] = op["t"]
    k = op["op"]; ret = None
    if k == "handle": ret = c.handle(op["chunk"])
    elif k == "set": setattr(v, op["field"], op["value"])
    elif k == "size": size[0], size[1] = op["cols"], op["rows"]
    elif k == "sres": snd.q.extend(tuple(x) for x in op["items"])
    elif k == "hres": hist.q.extend((a, b, p, e) for a, b, p, e in op["items"])
    elif k == "ares":
        if "busy" in op: acts.is_busy = op["busy"]
        if "progress" in op: acts.prog = tuple(op["progress"])
        if "start_ok" in op: acts.start_ok = op["start_ok"]
        if "result" in op and op["result"] is not None:
            i, ok, msg = op["result"]; acts.res = (i, wa.Result(ok, msg))
    elif k == "shutdown": c.shutdown()
    b = c.bar(spec.get("bar_cols", 80))
    res.append({"ret": ret, "mode": c.mode, "buf": c.buf, "bar": list(b) if b else None, "tick": c.tick_seconds(),
                "body": v._body_override, "hidden": v.popup_hidden, "log": list(log)})
    log.clear()
print(json.dumps(res, ensure_ascii=True))
