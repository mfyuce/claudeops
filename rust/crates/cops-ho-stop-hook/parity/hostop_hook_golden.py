#!/usr/bin/env python3
"""B15: `fixtures/hostop_hook_golden.json` = Python `web.py` GERÇEK HTTP işleyicisinin (`_Handler.do_POST` `/api/stop` `ho:true` kolu +
`_Handler.do_GET` `/api/stop/status`) yanıtları (durum kodu + gövde), iş parçacığı çağrı günlüğü (ad, kimlik, `daemon`), `_HO_STOP_JOBS` tablosu
(anahtar sırası dahil), kuyrukta kalan iş sayısı, port çağrı günlüğü ve son sanal saat. `_ho_stop_begin/_run/_status`, `_stop_with_handover`,
`_remote_stop_with_handover`, gerçek `turns.wait_for_reply` döngüsü GERÇEK; dış dünya yamalı: sanal saat, `_handover`, `_stop`,
`web_steward.human_stop_with_ho`, `_find_running_for_action`, sağlayıcı olguları, uzak host vekili/bekleme, `diag_log`, `authz.bind_principal/emit_event`,
`notify_status_changed`, `threading.Thread` (iş kuyruğa alınır, `run` adımında koşar). Gerçek süreç/tmux/ağ yok; işleyici bellekte kurulur
(`rfile`/`wfile` = BytesIO, token'lı sorgu), `_gate`/`_authorized`/`do_POST` dallanmaları gerçek.

ORACLE = MAIN: `ORACLE_PY` ile gösterilen `py/` (main'in `py/`sini çıkarmak için:
  mkdir -p $SCR/oracle && git archive main py | tar -x -C $SCR/oracle   ->   ORACLE_PY=$SCR/oracle/py).
Kullanım: `ORACLE_PY=... PYTHONHASHSEED=0 python3 -I parity/hostop_hook_golden.py` (ağ yok; durum dizini `env.isolate` ile geçici)."""
import builtins, copy, http.client, io, json, os, site, sys, threading as _th
from types import SimpleNamespace as N
from urllib.parse import urlsplit

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
if os.environ.get("ORACLE_PY"):
    env.PY = os.path.abspath(os.environ["ORACLE_PY"])
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops import authz, turns  # noqa: E402
from claudeops.commands import web as w  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/hostop_hook_golden.json")
TOKEN = "t" * 32

BASE = {
    "find": {"kind": "none", "procs": []},
    "has_conv": {},
    "tmux_backed": True,
    "baseline": {"user": "u", "assistant": "a"},
    "exchanges": [],
    "busy_until": 0,
    "pattern": None,
    "live_snapshot": False,
    "discover": None,
    "handover": [{"ok": True}],
    "stop": [{"ok": True, "result": ["killed"]}],
    "human_stop": None,
    "remote": {
        "running_row": [[True, None]],
        "rows": [None],
        "proxy": {"/api/stop": [{"ok": True, "result": ["killed"]}], "/api/handover": [{"ok": True}]},
        "wait": ["READY FOR HANDOVER"],
        "wait_advance": 3,
    },
}
PROC = {"name": "s1", "pid": 4242, "cli": "claude", "cwd": "/w/s1", "sid": "SID1"}


def spec_of(**kw):
    s = copy.deepcopy(BASE)
    for k, v in kw.items():
        if k == "remote":
            s["remote"].update(v)
        else:
            s[k] = v
    return s


# ---- yamalı dış dünya ------------------------------------------------------------------------------------------------------
log = []
SPEC = {}
cnt = {}
QUEUE = []
st = N(waiting=False, t=0.0, in_run=False)


def nxt(key, lst):
    i = cnt.get(key, 0)
    cnt[key] = i + 1
    return lst[min(i, len(lst) - 1)]


def val(x):
    if isinstance(x, dict) and "raise" in x:
        ty, _, msg = x["raise"].partition(": ")
        raise getattr(builtins, ty)(msg)
    return x


def pn(p):
    return "<legacy>" if p is authz.LEGACY else repr(p)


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
        return val(SPEC["has_conv"].get(self.cli, True))

    def last_exchange(self, cwd, sid):
        if not st.waiting:
            log.append(f"last_exchange|{cwd}|{sid}")
            return val(copy.deepcopy(SPEC["baseline"]))
        cur = copy.deepcopy(SPEC["baseline"])
        for t, ex in SPEC["exchanges"]:
            if t <= st.t:
                cur = ex
        return val(copy.deepcopy(cur))

    def reply_marker(self, cwd, sid):
        if not st.waiting:
            log.append(f"reply_marker|{cwd}|{sid}")
            return SPEC.get("marker")
        cur = SPEC.get("marker")
        for t, m in SPEC.get("markers") or []:
            if t <= st.t:
                cur = m
        return cur

    def snapshot_for_live_sid(self, cwd):
        log.append(f"snapshot_for_live_sid|{cwd}")
        return "SNAP" if SPEC["live_snapshot"] else None

    def busy_status_pattern(self):
        log.append(f"busy_pattern|{self.cli}")
        return SPEC["pattern"]

    def discover_live_sid(self, cwd, snap):
        log.append(f"discover|{cwd}")
        return SPEC["discover"]


w.get_provider = lambda cli: Prov(cli)


def _find(name, cli=None):
    log.append(f"find|{name}")
    f = val(SPEC["find"])
    return f["kind"], [N(**p) for p in f["procs"]]


w._find_running_for_action = _find


def _tmux(pid):
    log.append(f"tmux_backed|{pid}")
    return val(SPEC["tmux_backed"])


w.is_tmux_backed = _tmux
turns.is_busy_now = lambda name, pattern: st.t < SPEC["busy_until"]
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
    return val(copy.deepcopy(nxt("handover", SPEC["handover"])))


w._handover = _handover


def _stop(name, lang="tr", exact=False):
    log.append(f"stop|{name}|{lang}|exact={exact}")
    return val(copy.deepcopy(nxt("stop", SPEC["stop"])))


w._stop = _stop


def _human(name, sid="default"):
    log.append(f"human_stop|{name}")
    return val(copy.deepcopy(SPEC["human_stop"]))


w.web_steward.human_stop_with_ho = _human


def _rrow(host, name, rt=None):
    log.append(f"remote_running_row|{host}|{name}")
    fresh, row = val(nxt("rr", SPEC["remote"]["running_row"]))
    return fresh, copy.deepcopy(row)


w.web_steward._remote_running_row = _rrow


def _rrows(host, rt=None):
    log.append(f"remote_rows|{host}")
    return copy.deepcopy(val(nxt("rows", SPEC["remote"]["rows"])))


w.web_steward._remote_rows = _rrows


def _fetch(host, name, sid, snap, provider):
    log.append(f"fetch_exchange|{host}|{name}|{provider.cli}")
    return val(copy.deepcopy(SPEC["baseline"]))


w.web_orch._fetch_exchange = _fetch


def _proxy(path, host, body):
    log.append(f"proxy|{path}|{host}|{json.dumps(body, sort_keys=True, ensure_ascii=False)}")
    return val(copy.deepcopy(nxt("proxy" + path, SPEC["remote"]["proxy"][path]))), 200


w.web_hosts.proxy_action = _proxy


def _rwait(host, name, provider, baseline, *, timeout, poll, stable_polls, require_marker, cancel, push_check):
    log.append(f"wait_remote|{host}|{name}|{provider.cli}|{json.dumps(baseline, sort_keys=True, ensure_ascii=False)}|timeout={timeout:g}|poll={poll:g}"
               f"|stable={stable_polls}|marker={require_marker}|cancel={cancel.is_set()}|push={push_check}")
    r = val(nxt("wait", SPEC["remote"]["wait"]))
    st.t = st.t + (SPEC["remote"]["wait_advance"] if r is not None else timeout)
    return r


w.web_orch._wait_for_reply_remote = _rwait


def _bind(p):
    if st.in_run:
        log.append(f"bind|{pn(p) if p is not None else 'None'}")


def _emit(path, host, name, p):
    if st.in_run:
        log.append(f"emit|{path}|{host}|{name}|{pn(p) if p is not None else 'None'}")


authz.bind_principal = _bind
authz.emit_event = _emit


def _notify():
    if st.in_run:
        log.append("notify")


w.web_ws.notify_status_changed = _notify


class FakeThread:
    def __init__(self, target=None, args=(), daemon=None, name=None):
        self.t, self.a, self.d, self.n = target, args, daemon, name

    def start(self):
        key, host, name, lang, exact, principal = self.a
        log.append(f"thread|{self.n}|{key}|{host}|{name}|{lang}|exact={exact}|principal={pn(principal) if principal is not None else 'None'}|daemon={self.d}")
        QUEUE.append((self.t, self.a))


w.threading = N(Thread=FakeThread, Event=_th.Event, Lock=_th.Lock)


# ---- gerçek işleyiciyi bellekte sürme ------------------------------------------------------------------------------------------
class H(w._Handler):
    token = TOKEN

    def __init__(self):      # soket kurulumu YOK
        pass

    def log_message(self, *a):
        pass

    def log_request(self, *a):
        pass


def drive(method, target, body):
    h = H()
    q = urlsplit(target)
    h.path = q.path + "?" + (q.query + "&" if q.query else "") + "token=" + TOKEN
    h.command = method
    h.request_version = "HTTP/1.1"
    h.requestline = f"{method} {h.path} HTTP/1.1"
    h.raw_requestline = (h.requestline + "\r\n").encode()
    h.close_connection = False
    h.headers = http.client.parse_headers(io.BytesIO(f"Content-Length: {len(body)}\r\nContent-Type: application/json\r\n\r\n".encode()))
    h.rfile = io.BytesIO(body)
    h.wfile = io.BytesIO()
    h.client_address = ("127.0.0.1", 40000)
    h.server = N(server_name="x", server_port=1)
    h._body_pending = len(body)
    (h.do_POST if method == "POST" else h.do_GET)()
    raw = h.wfile.getvalue()
    head, _, payload = raw.partition(b"\r\n\r\n")
    status = int(head.split(b" ", 2)[1])
    return {"status": status, "body": json.loads(payload.decode("utf-8"))}


def run_scenario(sc):
    global SPEC
    SPEC = sc["spec"]
    log.clear()
    cnt.clear()
    QUEUE.clear()
    w._HO_STOP_JOBS.clear()
    st.t, st.waiting, st.in_run = 0.0, False, False
    out = []
    for s in sc["steps"]:
        op = s["op"]
        r = None
        if op == "post":
            if s.get("defer"):
                r = {"defer": True}
            else:
                body = json.dumps(s["body"]).encode("utf-8")
                r = drive("POST", "/api/stop", body)
        elif op == "get":
            r = drive("GET", "/api/stop/status" + ("?" + s["query"] if s.get("query") else ""), b"")
        elif op == "run":
            target, args = QUEUE.pop(0)
            st.in_run = True
            try:
                target(*args)
            finally:
                st.in_run = False
        elif op == "advance":
            st.t = st.t + s["secs"]
        else:
            raise SystemExit("bilinmeyen op " + op)
        out.append(r)
    return {"out": out, "log": list(log), "jobs": copy.deepcopy(w._HO_STOP_JOBS), "queued": len(QUEUE), "t": st.t}


# ---- senaryolar --------------------------------------------------------------------------------------------------------------
def post(**body):
    return {"op": "post", "body": body}


def get(query=""):
    return {"op": "get", "query": query}


RUN = {"op": "run"}
S = []


def sc(label, spec, steps):
    S.append({"label": label, "spec": spec, "steps": steps})


sc("force çelişkisi 400 (host/ad ne olursa olsun)", spec_of(), [
    post(name="a", ho=True, force=True),
    post(name="a", ho=True, force=True, host="node_b"),
    post(ho=True, force=True),
    get("name=a"),
])
sc("force dizge/sayı çelişki değil", spec_of(), [
    post(name="a", ho=True, force="true"),
    post(name="b", ho=True, force=1),
    post(name="c", ho=True, force=False),
    get("name=a"), get("name=b"), get("name=c"),
])
sc("yerel düz kapatma (konuşma yok): human_stop yok -> _stop", spec_of(), [
    post(name="s1", ho=True),
    get("name=s1"),
    RUN,
    get("name=s1"),
    get("name=yok"),
    get("name=s1&host=node_b"),
])
sc("aynı oturuma ikinci devir gitmez (already)", spec_of(), [
    post(name="s1", ho=True),
    post(name="s1", ho=True, lang="en"),
    post(name="s2", ho=True),
    get("name=s1"),
    RUN,
    get("name=s1"),
    post(name="s1", ho=True),
    RUN, RUN,
    get("name=s1"), get("name=s2"),
])
sc("ad yok / boş / yalnız boşluk: name required", spec_of(), [
    post(ho=True),
    post(ho=True, name=""),
    post(ho=True, name="   \t"),
    post(ho=True, name=0),
    post(ho=True, name=None),
    post(ho=True, name=[]),
])
sc("ad metin değil ama doğru: Python'a bırak", spec_of(), [
    {"op": "post", "body": {"ho": True, "name": 5}, "defer": True},
    {"op": "post", "body": {"ho": True, "name": ["x"]}, "defer": True},
    {"op": "post", "body": {"ho": True, "name": "s1", "host": 7}, "defer": True},
    {"op": "post", "body": {"ho": True, "name": "s1", "host": True}, "defer": True},
    get("name=s1"),
])
sc("ho true değil: Python'a bırak", spec_of(), [
    {"op": "post", "body": {"name": "s1"}, "defer": True},
    {"op": "post", "body": {"name": "s1", "ho": False}, "defer": True},
    {"op": "post", "body": {"name": "s1", "ho": 1}, "defer": True},
    {"op": "post", "body": {"name": "s1", "ho": "true"}, "defer": True},
    {"op": "post", "body": {"name": "s1", "force": True}, "defer": True},
    get("name=s1"),
])
sc("exact:true -> human_stop atlanır, _stop exact=True", spec_of(), [
    post(name="s1", ho=True, exact=True),
    RUN,
    get("name=s1"),
])
sc("exact dizge/sayı sayılmaz", spec_of(human_stop={"ok": True, "handover": True, "via": "engine"}), [
    post(name="s1", ho=True, exact="true"),
    post(name="s2", ho=True, exact=1),
    RUN, RUN,
    get("name=s1"), get("name=s2"),
])
sc("kayıtlı proje: human_stop_with_ho sonucu doğrudan", spec_of(human_stop={"ok": True, "handover": True, "note": "engine"}), [
    post(name="proj", ho=True),
    RUN,
    get("name=proj"),
])
sc("human_stop istisnası -> handover_failed + suggest force", spec_of(human_stop={"raise": "RuntimeError: boom"}), [
    post(name="proj", ho=True),
    RUN,
    get("name=proj"),
])
sc("host alanı: boş/boşluk = yerel, kırpılır", spec_of(), [
    post(name="s1", ho=True, host=""),
    post(name="s2", ho=True, host="  "),
    post(name="s3", ho=True, host=" local "),
    post(name="s4", ho=True, host=None),
    get("name=s1"), get("name=s2&host=local"), get("name=s3&host=%20local%20"), get("name=s4&host="),
])
sc("lang: yalnız en, başkası tr", spec_of(), [
    post(name="a", ho=True, lang="en"),
    post(name="b", ho=True, lang="EN"),
    post(name="c", ho=True, lang=["en"]),
    post(name="d", ho=True),
    RUN, RUN, RUN, RUN,
])
sc("host != local: HOST YÖNLENDİRMEDEN ÖNCE yerel iş başlar (uzak kol)", spec_of(), [
    post(name="r1", ho=True, host="node_b"),
    get("name=r1&host=node_b"),
    get("name=r1"),
    RUN,
    get("name=r1&host=node_b"),
])
sc("uzak tam devir: satır + devir + bekleme + /api/stop", spec_of(remote={
    "running_row": [[True, {"name": "r1", "running": True, "cli": "claude"}]],
    "wait": ["READY FOR HANDOVER ok"],
}), [
    post(name="r1", ho=True, host="node_b"),
    RUN,
    get("name=r1&host=node_b"),
])
sc("uzak host taze değil: handover_unreadable", spec_of(remote={
    "running_row": [[False, None]], "rows": [None],
}), [
    post(name="r1", ho=True, host="node_b", lang="en"),
    RUN,
    get("name=r1&host=node_b"),
])
sc("yerel tam devir: bekleme döngüsü + _stop", spec_of(
    find={"kind": "exact", "procs": [PROC]},
    pattern="WORKING", busy_until=4,
    exchanges=[[6, {"user": "u", "assistant": "ok READY FOR HANDOVER"}]],
), [
    post(name="s1", ho=True),
    RUN,
    get("name=s1"),
])
sc("kimliği bilinmeyen oturum: anlık görüntü + işaret devirden ÖNCE, keşif bulunca okunur; aynı cevap işaretle tanınır", spec_of(
    find={"kind": "exact", "procs": [dict(PROC, cli="codex", sid=None)]}, live_snapshot=True, discover="SID9",
    baseline={"user": "u", "assistant": "READY FOR HANDOVER"}, marker="m1", markers=[[6, "m2"]],
), [
    post(name="s1", ho=True),
    RUN,
    get("name=s1"),
])
sc("kimlik hiç bulunamaz: transkript okunmaz, oturum KAPATILMAZ", spec_of(
    find={"kind": "exact", "procs": [dict(PROC, cli="codex", sid=None)]}, live_snapshot=True,
    exchanges=[[2, {"user": "u", "assistant": "kardeşin READY FOR HANDOVER"}]],
), [
    post(name="s1", ho=True),
    RUN,
    get("name=s1"),
])
sc("yerel devir hatası: oturum KAPATILMAZ (handover_failed)", spec_of(
    find={"kind": "exact", "procs": [PROC]}, handover=[{"ok": False, "error": "no pane"}],
), [
    post(name="s1", ho=True),
    RUN,
    get("name=s1"),
])
sc("3600 sn: biten iş silinir (sınırda silinmez)", spec_of(), [
    post(name="a", ho=True), RUN,
    {"op": "advance", "secs": 3600.0},
    post(name="b", ho=True),
    get("name=a"),
    {"op": "advance", "secs": 0.5},
    RUN,
    {"op": "advance", "secs": 3601.0},
    post(name="c", ho=True),
    get("name=a"), get("name=b"), get("name=c"),
])
sc("bekleyen iş 3600 sn sonra da silinmez", spec_of(), [
    post(name="a", ho=True),
    {"op": "advance", "secs": 100000.0},
    post(name="b", ho=True),
    post(name="a", ho=True),
    get("name=a"), get("name=b"),
])
sc("durum sorgusu biçimleri", spec_of(), [
    post(name="a", ho=True), post(name="b", ho=True),
    RUN,
    get("name=a&name=b"),
    get("name=b&name=a"),
    get("name=%20a%20"),
    get("name=a&host="),
    get("name=a&host=&host=node_b"),
    get("host=local&name=a"),
    get("name="),
    get(""),
    get("name=%E4%BD%A0"),
    get("name=a;host=x"),
    get("NAME=a"),
])
sc("kimlik iş parçacığına taşınır, K5 olayı yalnız ok'ta", spec_of(
    stop=[{"ok": True, "result": ["killed"]}, {"ok": False, "error": "not_running"}],
), [
    post(name="a", ho=True), post(name="b", ho=True),
    RUN, RUN,
    get("name=a"), get("name=b"),
])

OUTPUT = {"scenarios": []}
for sc_ in S:
    sc_["expect"] = run_scenario(sc_)
    OUTPUT["scenarios"].append(sc_)
with open(OUT, "w", encoding="utf-8") as f:
    json.dump(OUTPUT, f, ensure_ascii=False, indent=1)
    f.write("\n")
print(f"{len(S)} senaryo, {sum(len(s['steps']) for s in S)} adım -> {OUT}")
