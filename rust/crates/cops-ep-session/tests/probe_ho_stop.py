# "devir + kapat" kehaneti: gerçek `web._ho_stop_fail/_remote_stop_row/_stop_with_handover/_remote_stop_with_handover/_ho_stop_begin/
# _ho_stop_run/_ho_stop_status` + gerçek `turns.wait_for_reply` döngüsü + gerçek `web_steward._remote_named_rows`; dış dünya yamalı
# (sanal saat, `_handover`, `_stop`, `human_stop_with_ho`, `_find_running_for_action`, sağlayıcı olguları, uzak host vekili ve
# bekleme, tanılama, K5 olayı, `threading.Thread`). Gerçek süreç/tmux/ağ YOK. `prelude`: sys, json, os (parity testi ekler).
# Girdi (stdin) = vektörün `spec`i (Rust tarafındaki sahte de AYNI spec'i yorumlar). Çıktı: {out, log, jobs, queued, t}.
import builtins
import copy
import threading as _th
from types import SimpleNamespace as N
from claudeops import authz, turns
from claudeops.commands import web as w
log = []
spec = json.loads(sys.stdin.read())
R = spec["remote"]
st = N(waiting=False, t=0.0)
cnt = {}
QUEUE = []


def nxt(key, lst):
    i = cnt.get(key, 0)
    cnt[key] = i + 1
    return lst[min(i, len(lst) - 1)]


def val(x):
    if isinstance(x, dict) and "raise" in x:
        ty, _, msg = x["raise"].partition(": ")
        raise getattr(builtins, ty)(msg)
    return x


def _sleep(s):
    if not st.waiting:
        log.append(f"sleep|{s:g}")
    st.t = st.t + s


VC = N(time=lambda: 1700000000.0 + st.t, monotonic=lambda: 5000.0 + st.t, sleep=_sleep)
w.time = VC
turns.time = VC


def _diag(event, **k):
    log.append("diag|" + event + "".join(f"|{a}={k[a]}" for a in sorted(k)))


w.diag_log = _diag
turns.diag_log = _diag


class Prov:
    def __init__(self, cli):
        self.cli = cli

    def has_conversation(self):
        log.append(f"has_conversation|{self.cli}")
        return val(spec["has_conv"].get(self.cli, True))

    def last_exchange(self, cwd, sid):
        if not st.waiting:
            log.append(f"last_exchange|{cwd}|{sid}")
            return val(copy.deepcopy(spec["baseline"]))
        cur = copy.deepcopy(spec["baseline"])
        for t, ex in spec["exchanges"]:
            if t <= st.t:
                cur = ex
        return val(copy.deepcopy(cur))

    def reply_marker(self, cwd, sid):
        if not st.waiting:
            log.append(f"reply_marker|{cwd}|{sid}")
            return spec.get("marker")
        cur = spec.get("marker")
        for t, m in spec.get("markers") or []:
            if t <= st.t:
                cur = m
        return cur

    def snapshot_for_live_sid(self, cwd):
        log.append(f"snapshot_for_live_sid|{cwd}")
        return "SNAP" if spec["live_snapshot"] else None

    def busy_status_pattern(self):
        log.append(f"busy_pattern|{self.cli}")
        return spec["pattern"]

    def discover_live_sid(self, cwd, snap):
        log.append(f"discover|{cwd}")
        return spec["discover"]


w.get_provider = lambda cli: Prov(cli)


def _mkproc(d):
    return N(name=d["name"], pid=d["pid"], cli=d["cli"], cwd=d["cwd"], sid=d["sid"])


def _find(name, cli=None):
    log.append(f"find|{name}")
    f = val(spec["find"])
    return f["kind"], [_mkproc(p) for p in f["procs"]]


w._find_running_for_action = _find


def _tmux(pid):
    log.append(f"tmux_backed|{pid}")
    return val(spec["tmux_backed"])


w.is_tmux_backed = _tmux
turns.is_busy_now = lambda name, pattern: st.t < spec["busy_until"]
_real_wait = turns.wait_for_reply


def _wait(s, provider, baseline, live_snapshot=None, *, timeout, poll, stable_polls, require_marker, cancel, push_check=None, baseline_marker=None, **extra):
    log.append(f"wait|{s.name}|timeout={timeout:g}|poll={poll:g}|stable={stable_polls}|marker={require_marker}|live={live_snapshot is not None}|cancel={cancel}|base={baseline_marker}")
    st.waiting = True
    try:
        r = _real_wait(s, provider, baseline, live_snapshot, timeout=timeout, poll=poll, stable_polls=stable_polls,
                       require_marker=require_marker, cancel=cancel, push_check=push_check, baseline_marker=baseline_marker, **extra)
    finally:
        st.waiting = False
    log.append(f"wait_done|{s.name}|{r!r}|t={st.t:.3f}")
    return r


turns.wait_for_reply = _wait


def _handover(name, lang="tr", exact=False, extra=""):
    log.append(f"handover|{name}|{lang}|exact={exact}")
    return val(copy.deepcopy(nxt("handover", spec["handover"])))


w._handover = _handover


def _stop(name, lang="tr", exact=False):
    log.append(f"stop|{name}|{lang}|exact={exact}")
    return val(copy.deepcopy(nxt("stop", spec["stop"])))


w._stop = _stop


def _human(name, sid="default"):
    log.append(f"human_stop|{name}")
    return val(copy.deepcopy(spec["human_stop"]))


w.web_steward.human_stop_with_ho = _human


def _rrow(host, name, rt=None):
    log.append(f"remote_running_row|{host}|{name}")
    fresh, row = val(nxt("rr", R["running_row"]))
    return fresh, copy.deepcopy(row)


w.web_steward._remote_running_row = _rrow


def _rrows(host, rt=None):
    log.append(f"remote_rows|{host}")
    return copy.deepcopy(val(nxt("rows", R["rows"])))


w.web_steward._remote_rows = _rrows


def _fetch(host, name, sid, snap, provider):
    log.append(f"fetch_exchange|{host}|{name}|{provider.cli}")
    return val(copy.deepcopy(spec["baseline"]))


w.web_orch._fetch_exchange = _fetch


def _proxy(path, host, body):
    log.append(f"proxy|{path}|{host}|{json.dumps(body, sort_keys=True, ensure_ascii=False)}")
    return val(copy.deepcopy(nxt("proxy" + path, R["proxy"][path]))), 200


w.web_hosts.proxy_action = _proxy


def _rwait(host, name, provider, baseline, *, timeout, poll, stable_polls, require_marker, cancel, push_check):
    log.append(f"wait_remote|{host}|{name}|{provider.cli}|{json.dumps(baseline, sort_keys=True, ensure_ascii=False)}|timeout={timeout:g}|poll={poll:g}"
               f"|stable={stable_polls}|marker={require_marker}|cancel={cancel.is_set()}|push={push_check}")
    r = val(nxt("wait", R["wait"]))
    st.t = st.t + (R["wait_advance"] if r is not None else timeout)
    return r


w.web_orch._wait_for_reply_remote = _rwait
authz.bind_principal = lambda p: log.append(f"bind|{p}")
authz.emit_event = lambda path, host, name, p: log.append(f"emit|{path}|{host}|{name}|{p}")
w.web_ws.notify_status_changed = lambda: log.append("notify")


class FakeThread:
    def __init__(self, target=None, args=(), daemon=None, name=None):
        self.t, self.a, self.d, self.n = target, args, daemon, name

    def start(self):
        key, host, name, lang, exact, principal = self.a
        log.append(f"thread|{self.n}|{key}|{host}|{name}|{lang}|exact={exact}|principal={principal}|daemon={self.d}")
        QUEUE.append((self.t, self.a))


w.threading = N(Thread=FakeThread, Event=_th.Event, Lock=_th.Lock)
out = []
for s in spec["steps"]:
    op = s["op"]
    r = None
    try:
        if op == "begin":
            r = w._ho_stop_begin(s["host"], s["name"], s.get("lang", "tr"), exact=s.get("exact", False), principal=s.get("principal"))
        elif op == "run":
            target, args = QUEUE.pop(0)
            target(*args)
        elif op == "run_direct":
            w._ho_stop_run(s["host"] + ":" + s["name"], s["host"], s["name"], s.get("lang", "tr"), s.get("exact", False), s.get("principal"))
        elif op == "status":
            r = w._ho_stop_status(s["host"], s["name"])
        elif op == "advance":
            st.t = st.t + s["secs"]
        elif op == "local":
            r = w._stop_with_handover(s["name"], s.get("lang", "tr"), s.get("timeout", 900.0), s.get("exact", False))
        elif op == "remote":
            r = w._remote_stop_with_handover(s["host"], s["name"], s.get("lang", "tr"), s.get("timeout", 900.0))
        elif op == "row":
            code, row = w._remote_stop_row(s["host"], s["name"])
            r = [code, row]
        elif op == "fail":
            r = w._ho_stop_fail(s.get("lang", "tr"), s["why"], s["code"])
        else:
            raise SystemExit("bilinmeyen op " + op)
    except Exception as e:      # noqa: BLE001  (doğrudan çağrıda istisna yukarı çıkar: kayıt)
        r = {"raised": repr(e)}
    out.append(r)
print(json.dumps({"out": out, "log": log, "jobs": copy.deepcopy(w._HO_STOP_JOBS), "queued": len(QUEUE), "t": st.t}, ensure_ascii=False))
