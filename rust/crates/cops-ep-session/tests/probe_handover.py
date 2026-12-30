# handover/compact UYGULAYICI kehaneti: gerçek `web._handover`, `web._compact` ve `handover.apply_handover_downgrades`
# (+ gerçek `prompt_cache_is_warm`, `default_handover_effort`, `_effort_step`, `_downgrade_steps`, gerçek sağlayıcı karar
# işlevleri); dış dünya yamalı (sanal saat, tmux, canlı geçişler, dismiss, transkript, ayarlar, claude_defaults, diag_log).
# Gerçek süreç/tmux/ağ/canlı dizin YOK. `prelude`: sys, json, os (parity testi ekler). Girdi (stdin) = vektörün `spec`i (Rust
# sahtesi AYNI spec'i yorumlar). Çıktı: {r, log, t}.
import builtins
import contextlib
import dataclasses
import pathlib
from types import SimpleNamespace as N
from claudeops import handover as H
from claudeops.commands import web as w
from claudeops.providers.base import _Switch

spec = json.loads(sys.stdin.read())
log = []
st = N(t=0.0)
T0 = 1700000000.0


def val(x):
    if isinstance(x, dict) and "raise" in x:
        ty, _, msg = x["raise"].partition(": ")
        raise getattr(builtins, ty)(msg)
    return x


def _sleep(s):
    log.append(f"sleep|{s:g}")
    st.t = st.t + s


VC = N(time=lambda: T0 + st.t, monotonic=lambda: 5000.0 + st.t, sleep=_sleep)
w.time = VC
H.time = VC


def _diag(event, **k):
    log.append("diag|" + event + "".join(f"|{a}={json.dumps(k[a], ensure_ascii=False)}" for a in sorted(k)))


w.diag_log = _diag
H.diag_log = _diag


class LD(dict):
    def get(self, k, d=None):
        log.append(f"setting|{k}")
        return dict.get(self, k, d)


H.load_settings = lambda: LD(spec["settings"])


@contextlib.contextmanager
def _preserved():
    log.append("preserved_begin")
    try:
        yield
    finally:
        log.append("preserved_end")


H.claude_defaults = N(preserved=_preserved)


def _live(kind):
    def f(cli, cwd, sid, fallback, pid=None):
        log.append(f"live_{kind}|{cli}|{cwd}|{sid}|{fallback}|{pid}")
        v = val(spec["live_" + kind])
        return fallback if v is None else v
    return f


H.live_or_spawn_model = _live("model")
H.live_or_spawn_effort = _live("effort")


def _sw(v):
    v = val(v)
    return None if v is None else _Switch(v)


class _P:
    def __init__(self, cli):
        self.cli = cli
        self._p = w.__dict__["_real_gp"](cli)

    def __getattr__(self, k):
        return getattr(self._p, k)

    def last_request_epoch(self, cwd, sid, pid=None):
        log.append(f"epoch|{cwd}|{sid}|{pid}")
        a = val(spec["epoch"])
        return None if a is None else T0 - a

    def apply_live_model_switch(self, name, target):
        log.append(f"model_sw|{name}|{target}")
        return _sw(spec["model_sw"])

    def apply_live_effort_switch(self, name, target):
        log.append(f"effort_sw|{name}|{target}")
        return _sw(spec["effort_sw"])

    def dismiss_stray_dialog(self, name):
        log.append(f"dismiss|{name}")
        return _sw(spec["dismiss"])


w._real_gp = w.get_provider
w.get_provider = _P


def _mk(rows):
    return [N(name=a, base=b, pid=p, cwd=c, cli=cli, model=m, sid=sid, effort=e) for a, b, p, c, cli, m, sid, e in rows]


S = _mk(spec["running"])
w.find_sessions = lambda **kw: S
w._shared_find_sessions = lambda since: S


def _tmux(pid):
    log.append(f"tmux_backed|{pid}")
    return pid not in spec["non_tmux"]


w.is_tmux_backed = _tmux


_od_n = [0]


def _od(cli, cwd, sid, pid, **kw):
    log.append(f"open_dialog|{pid}")
    _od_n[0] += 1
    later = spec.get("open_dialog_later")      # ikinci ve sonraki denetimlerin yanıtı (geçiş sırasında açılan diyalog)
    return later if later is not None and _od_n[0] > 1 else spec["open_dialog"]


w.open_dialog_reason = _od
w.HANDOVER_MSG_DEFAULT = "HO-TR"
w.HANDOVER_MSG_DEFAULT_EN = "HO-EN"


def _send(name, text, settle_delay=0.0, guard=True):
    log.append(f"send|{name}|{json.dumps(text, ensure_ascii=False)}|{settle_delay:g}")
    return spec["send"]


def _submit(name, text, tries=3, wait=1.0):
    log.append(f"submit|{name}|{json.dumps(text, ensure_ascii=False)}")
    return spec["submit"]


w.tmux_send_keys = _send
w.tmux_submit_pending = _submit


@contextlib.contextmanager
def _send_lock(name):
    log.append(f"lock|{name}")
    try:
        yield not spec.get("busy")
    finally:
        if not spec.get("busy"):
            log.append(f"unlock|{name}")


_pane = list(spec.get("pane", []))


def _pane_refusal(name, cli):
    log.append(f"pane|{name}|{cli}")
    return _pane.pop(0) if _pane else ""


w.send_lock = _send_lock
w.pane_refusal = _pane_refusal


def _jsonl(cwd, sid):
    log.append(f"jsonl|{cwd}|{sid}")
    return None if cwd in spec["nojsonl"] else pathlib.Path("/x.jsonl")


w.jsonl_path_for = _jsonl
_n = [0]


def _count(p):
    log.append(f"count|{p}")
    c = spec["counts"]
    i = min(_n[0], len(c) - 1)
    _n[0] += 1
    return c[i]


w._count_compact_summaries = _count
call = spec["call"]
a = spec["body"]
try:
    if call == "handover":
        r = w._handover(a["name"], lang=spec["lang"], exact=bool(a.get("exact")), extra=a.get("extra", ""))
    elif call == "compact":
        r = w._compact(a["name"], lang=spec["lang"])
    elif call == "downgrade":
        d = spec["direct"]
        r = dataclasses.asdict(H.apply_handover_downgrades(
            _P(d["cli"]), d["name"], d["cli"], d["cwd"], d["sid"], d["spawn_model"], d["spawn_effort"],
            pid=d["pid"], now=d["now"]))
    else:
        raise SystemExit("call?")
except Exception as e:      # noqa: BLE001  (istisna yukarı çıkar: kayıt)
    r = {"raised": repr(e)}
print(json.dumps({"r": r, "log": log, "t": st.t}, ensure_ascii=False))
