"""watch.Screen + watch.Viewer GERÇEK Python. stdin: senaryo -> her adımın yazdığı çıktı + durum özeti."""
import json, sys
sys.dont_write_bytecode = True
from claudeops.commands import watch as w
from claudeops import tmux_backend
spec = json.load(sys.stdin)
class Out:
    def __init__(self): self.buf = []
    def write(self, d): self.buf.append(d)
    def flush(self): pass
out = Out()
size = [spec["cols"], spec["rows"]]
now = [0.0]
screen = w.Screen(out, spec["title"], size_fn=lambda: tuple(size), bracketed_paste=spec["bp"])
v = w.Viewer("h", "s", screen, resize=spec["resize"], clock=lambda: now[0])
calls = []
if spec.get("follow"):
    class F:
        def observe(self, win, exp): calls.append([list(win), list(exp)])
    v.follow = F()
res = []
for op in spec["ops"]:
    if "t" in op: now[0] = op["t"]
    k = op["op"]
    if k == "frame": v.apply_frame(op["frame"])
    elif k == "fresh": v.confirm_fresh()
    elif k == "fail": v.apply_failure(op["detail"], severe=op["severe"])
    elif k == "dismiss": v.dismiss_popup()
    elif k == "retry": v.set_retry_in(op["v"])
    elif k == "override": v.set_body_override(op["lines"])
    elif k == "set": setattr(v, op["field"], op["value"])
    elif k == "overlay":
        ov = op["v"]
        v.overlay = None if ov is None else (lambda cols, ov=ov: tuple(ov))
    elif k == "size": size[0], size[1] = op["cols"], op["rows"]
    elif k == "enter": screen.enter()
    elif k == "leave": screen.leave()
    elif k == "render": v.render()
    elif k == "status": out.buf.append("\x00".join(v.status()))
    elif k == "popup_visible": out.buf.append(str(v.popup_visible()))
    res.append("".join(out.buf)); out.buf.clear()
print(json.dumps({"out": res, "calls": calls, "hl": tmux_backend.HISTORY_LIMIT}, ensure_ascii=True))
