#!/usr/bin/env python3
"""B3: `fixtures/realports_golden.json` = Python `web_steward._RemoteIO` / `_remote_rows` / `_remote_post` / `_RemoteTick` / `_probe_stale_hosts` /
`_remote_tick_done` davranışının (GERÇEK `web_hosts` vekili, GERÇEK HTTP) yerel sahte sunucuya karşı kaydı: her adımın dönüş değeri + sunucunun
gördüğü istek günlüğü. Rust `tests/realports_parity.rs` aynı adımları `RealRemoteIo` (cops-hosts vekili) ile AYNI betikli sunucuya koşar.
Ağ yalnız 127.0.0.1 (rastgele port). Taşıma hatası METNİ `unreachable:` önekinden sonra normalleştirilir (ayrıntı Python/Rust'a özgü).
Ayrıca: `fixtures/realports_golden.json` `orphan` bölümü = `periodic.orphan_summary()` TAM çıktı (bozuk durum dosyaları dahil).

Kullanım (oracle = main `py/`): `git archive main py | tar -x -C <scratch>; ORACLE_PY=<scratch>/py PYTHONHASHSEED=0 python3 -I parity/realports_golden.py`."""
import json, os, site, sys, threading, time as _time, urllib.parse, http.server

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if os.environ.get("ORACLE_PY"):
    sys.path.insert(0, os.environ["ORACLE_PY"])
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops import hosts as hosts_mod  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import periodic  # noqa: E402
from claudeops.commands import web_hosts as wh  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/realports_golden.json")
NOW = [1_700_000_000.0]


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


ws.time = wh.time = sw.time = Clock()
T = NOW[0]

# ── betikli sunucu ──────────────────────────────────────────────────────────────────────────────────────────────────────
OK = {"status": 200, "body": {"ok": True, "echo": "pong"}}
ROUTES = {
    "GET /api/ok": OK,
    "GET /api/files/read": {"status": 200, "body": {"ok": True, "text": "icerik"}},
    "GET /api/term/chat": {"status": 200, "body": {"ok": True, "last": "son"}},
    "GET /api/nf": {"status": 404, "body": {"error": "not found"}},
    "GET /api/bad502": {"status": 502, "body": {"ok": False, "error": "bad gateway"}},
    "GET /api/notjson": {"status": 200, "raw": "<html>nope</html>"},
    "GET /api/list": {"status": 200, "raw": "[1,2]"},
    "GET /api/drop": {"drop": True},
    "GET /api/slow": {"status": 200, "body": {"ok": True}, "delay": 1.5},
    "POST /api/input": {"status": 200, "body": {"ok": True, "sent": True}},
    "POST /api/refuse": {"status": 200, "body": {"ok": False, "error": "no such session"}},
    "POST /api/nf": {"status": 404, "body": {"error": "not found"}},
    "POST /api/bad503": {"status": 503, "body": {"ok": False, "error": "unavailable"}},
    "POST /api/notjson": {"status": 200, "raw": "xx"},
    "POST /api/drop": {"drop": True},
    "POST /api/slow": {"status": 200, "body": {"ok": True}, "delay": 1.5},
    "GET /api/status": {"by_token": {
        "tok-hB": {"status": 200, "body": {"sessions": [{"name": "recovered1", "running": True, "cwd": "/r"}], "closed": []}},
        "tok-hC": {"status": 500, "body": {"error": "boom"}},
        "tok-hG": {"status": 200, "body": {"sessions": [{"name": "g1", "running": True}], "closed": [{"name": "g2"}]}},
        "tok-hH": {"status": 200, "body": {"nosessions": 1}},
    }, "default": {"status": 404, "body": {"error": "x"}}},
}
LOG = []
LOCK = threading.Lock()


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"      # her yanıttan sonra bağlantıyı kapat: istemci havuzu sabit davranır

    def _serve(self, method):
        u = urllib.parse.urlsplit(self.path)
        q = {k: v[0] for k, v in urllib.parse.parse_qs(u.query, keep_blank_values=True).items()}
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n) if n else b""
        try:
            body = json.loads(raw) if raw else None
        except ValueError:
            body = "<bad-json>"
        auth = self.headers.get("Authorization") or ""
        bearer = auth[7:] if auth.startswith("Bearer ") else None
        with LOCK:
            LOG.append({"method": method, "path": u.path, "query": q, "body": body, "ctype": self.headers.get("Content-Type"), "bearer": bearer})
        spec = ROUTES.get(f"{method} {u.path}")
        if spec and "by_token" in spec:
            spec = spec["by_token"].get(q.get("token") or bearer, spec["default"])
        spec = spec or {"status": 404, "body": {"error": "no route"}}
        if spec.get("drop"):
            self.connection.close()
            return
        if spec.get("delay"):
            _time.sleep(spec["delay"])
        data = spec["raw"].encode() if "raw" in spec else json.dumps(spec["body"]).encode()
        try:
            self.send_response(spec["status"])
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        except OSError:
            pass

    def do_GET(self):
        self._serve("GET")

    def do_POST(self):
        self._serve("POST")

    def log_message(self, *a):
        pass


srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
threading.Thread(target=srv.serve_forever, daemon=True).start()
PORT = srv.server_address[1]
REC = {n: {"name": n, "base_url": f"http://127.0.0.1:{PORT}", "token": f"tok-{n}"} for n in ("hA", "hB", "hC", "hD", "hE", "hF", "hG", "hH", "hI")}
hosts_mod.get_host = lambda n: REC.get(n)
hosts_mod.load_hosts = lambda: list(REC.values())

# ── tohum ───────────────────────────────────────────────────────────────────────────────────────────────────────────────
SESS_A = [{"name": "s1", "running": True, "cwd": "/x", "cli": "claude"}, {"name": "s2", "running": False, "cwd": "/y"}, "notdict",
          {"name": "s1", "running": True, "cwd": "/z"}]
SEEDS = {
    "hA": {"kind": "ok", "at": T - 5, "sessions": SESS_A, "closed": [{"name": "c1", "cwd": "/c"}]},
    "hB": {"kind": "ok", "at": T - 300, "sessions": [{"name": "old", "running": True}], "closed": []},          # bayat (300 sn)
    "hC": {"kind": "stale_error", "at": T - 20, "error": "connection refused", "sessions": [{"name": "c9", "running": True}], "closed": []},
    "hD": {"kind": "never"},
    "hE": {"kind": "fail_first", "error": "http 500", "at": T - 3},
    "hF": {"kind": "ok", "at": T - 1, "sessions": [{"name": "f1", "running": True}], "closed": []},
    "hG": {"kind": "ok", "at": T - 400, "sessions": [{"name": "oldg", "running": True}], "closed": []},          # bayat
    "hH": {"kind": "ok", "at": T - 400, "sessions": [], "closed": []},                                          # bayat, probe yanıtı bozuk
    "hI": {"kind": "ok", "at": T - 2, "sessions": [{"name": "i1", "running": True}], "closed": []},
}
for h, s in SEEDS.items():
    if s["kind"] == "never":
        continue
    NOW[0] = s["at"]
    if s["kind"] == "ok":
        wh._record_poll_result(h, {"ok": True, "sessions": s["sessions"], "closed": s["closed"]})
    elif s["kind"] == "stale_error":
        wh._record_poll_result(h, {"ok": True, "sessions": s["sessions"], "closed": s["closed"]})
        for i in range(5):
            NOW[0] = s["at"] + 1 + i
            wh._record_poll_result(h, {"ok": False, "error": s["error"]})
        # `last_ok_at` s["at"]te kalır
    elif s["kind"] == "fail_first":
        wh._record_poll_result(h, {"ok": False, "error": s["error"]})
NOW[0] = T

SEED_VALUES = {0.0} | {float(s["at"]) for s in SEEDS.values() if "at" in s}


def norm_err(v):
    """Taşıma hatası ayrıntısını sabitle (Python/Rust iletileri farklıdır)."""
    if isinstance(v, dict) and isinstance(v.get("error"), str) and " unreachable:" in v["error"]:
        v = dict(v)
        v["error"] = v["error"].split(" unreachable:")[0] + " unreachable: <x>"
    return v


def norm_status(st):
    if st is None:
        return None
    lo = st.get("last_ok_at", 0.0)
    err = st.get("error")
    if isinstance(err, str) and (err.startswith("http ") or err == "unexpected response shape"):
        err = "<fetch-error>"      # cops-hosts durum kodunu ÖNCE denetler (`http 500`), Python önce gövde biçimini: bilinen ileti farkı
    return {"ok": bool(st.get("ok")), "error": err, "sessions": [r.get("name") if isinstance(r, dict) else "<?>" for r in (st.get("sessions") or [])],
            "closed": [r.get("name") if isinstance(r, dict) else "<?>" for r in (st.get("closed") or [])],
            "last_ok_at": lo if lo in SEED_VALUES else "recent"}


def norm_rows(rows):
    return None if rows is None else [r.get("name") for r in rows]


# ── Python karşılığı (RemoteIo anlamı) ──────────────────────────────────────────────────────────────────────────────────
class PyIO:
    def __init__(self):
        self.rt = None
        self.events = []
        sw.log_event = lambda ev, **kw: self.events.append([ev, {k: v for k, v in kw.items() if k != "paths"}])

    def begin_tick(self, hosts, now):
        self.rt = ws._remote_snapshot(hosts, now)

    def end_tick(self):
        self.events.clear()
        ws._remote_tick_done(self.rt, "default")
        out = [list(e) for e in self.events]
        self.rt = None
        return out

    def rows(self, host):
        return ws._remote_rows(host, self.rt)

    def status_any(self, host):
        return ws._remote.status(host)

    def status_fresh(self, host):
        st = ws._remote.status(host)
        return st if ws._host_fresh(st) and not ws._backing_off(host, ws.time.time()) else None

    def get(self, host, path, params, timeout):
        return ws._remote.get(path, host, params, timeout=timeout)

    def post(self, host, path, body, timeout):
        return ws._remote.post(path, host, dict(body), timeout=timeout)

    def remote_post(self, host, path, body, timeout):
        return ws._remote_post(host, path, dict(body), timeout, self.rt)

    def probe(self):
        ws._RECOVERED_DOWN.clear()
        rec = ws._probe_stale_hosts(self.rt)
        return {"recovered": rec, "recovered_down": sorted(ws._RECOVERED_DOWN), "fresh": sorted(self.rt.fresh)}

    def refresh(self, host):
        self.rt.refresh(host)

    def fresh(self):
        return sorted(self.rt.fresh) if self.rt else []

    def host_rows(self, hosts, now):
        out = []
        for h in sorted({x for x in hosts if x}):
            st = ws._remote.status(h)
            out.append({"name": h, "ok": bool(ws._host_fresh(st, now) and not ws._backing_off(h, now)),
                        "polled_ok": bool(st and st.get("ok")), "backoff": ws._backing_off(h, now)})
        return out


io = PyIO()
ALL = ["hA", "hB", "hC", "hD", "hE", "hF", "hG", "hH", "hI", "hX"]
ops = []


def op(kind, now=None, **kw):
    ops.append({"op": kind, "now": T if now is None else now, **kw})


def run(o):
    NOW[0] = o["now"]
    k = o["op"]
    if k == "status_any":
        return {h: norm_status(io.status_any(h)) for h in ALL}
    if k == "status_fresh":
        return {h: norm_status(io.status_fresh(h)) for h in ALL}
    if k == "rows":
        return {h: norm_rows(io.rows(h)) for h in ALL}
    if k == "begin_tick":
        io.begin_tick(o["hosts"], o["now"])
        return {"fresh": io.fresh()}
    if k == "end_tick":
        return io.end_tick()
    if k == "get":
        body, status = io.get(o["host"], o["path"], o["params"], o["timeout"])
        return [norm_err(body), status]
    if k == "post":
        body, status = io.post(o["host"], o["path"], o["body"], o["timeout"])
        return [norm_err(body), status]
    if k == "remote_post":
        return norm_err(io.remote_post(o["host"], o["path"], o["body"], o["timeout"]))
    if k == "probe":
        return io.probe()
    if k == "refresh":
        io.refresh(o["host"])
        return {"fresh": io.fresh()}
    if k == "host_rows":
        return io.host_rows(o["hosts"], o["now"])
    if k == "clear_log":
        return None
    raise AssertionError(k)


def S(name):
    ops.append({"op": "mark", "name": name})


# ── senaryo ─────────────────────────────────────────────────────────────────────────────────────────────────────────────
op("status_any")
op("status_fresh")
op("rows")
op("host_rows", hosts=ALL)
for h in ("hA", "hF"):
    op("get", host=h, path="/api/ok", params={"a": "1", "n": 7, "host": "zz", "z": "çğ ü&="}, timeout=3.0)
op("get", host="hA", path="/api/files/read", params={"name": "s1", "path": "/x/TODO.md"}, timeout=2.5)
op("get", host="hX", path="/api/ok", params={}, timeout=2.0)
op("get", host="hA", path="/api/nf", params={}, timeout=2.0)
op("get", host="hA", path="/api/bad502", params={}, timeout=2.0)
op("get", host="hA", path="/api/notjson", params={}, timeout=2.0)
op("get", host="hA", path="/api/list", params={}, timeout=2.0)
op("get", host="hA", path="/api/drop", params={}, timeout=2.0)
op("get", host="hA", path="/api/slow", params={}, timeout=0.4)
op("post", host="hA", path="/api/input", body={"name": "s1", "text": "devam", "enter": True}, timeout=3.0)
op("post", host="hF", path="/api/refuse", body={"name": "s1"}, timeout=3.0)
op("post", host="hA", path="/api/nf", body={"a": 1}, timeout=3.0)
op("post", host="hA", path="/api/bad503", body={"a": 1}, timeout=3.0)
op("post", host="hA", path="/api/notjson", body={}, timeout=3.0)
op("post", host="hA", path="/api/drop", body={}, timeout=3.0)
op("post", host="hA", path="/api/slow", body={}, timeout=0.4)
op("post", host="hX", path="/api/input", body={}, timeout=3.0)
# tick: görüntü + engelleme + devre kesici
op("begin_tick", hosts=["hA", "hB", "hC", "hD", "hE", "hF", "hX", "", "hF"])
op("rows")
op("remote_post", host="hA", path="/api/input", body={"name": "s1", "text": "x"}, timeout=3.0)
op("remote_post", host="hA", path="/api/drop", body={"name": "s1"}, timeout=3.0)
op("remote_post", host="hA", path="/api/input", body={"name": "s1", "text": "bloke"}, timeout=3.0)      # host_down: sunucuya gitmez
op("remote_post", host="hF", path="/api/nf", body={}, timeout=3.0)
op("remote_post", host="hF", path="/api/bad503", body={}, timeout=3.0)
op("remote_post", host="hF", path="/api/input", body={"name": "f1"}, timeout=3.0)
op("end_tick")
# 3 ardışık hatalı tick: geri çekilme + down olayı; sonra temiz tick: up
for i in range(3):
    op("begin_tick", now=T + 10 + i, hosts=["hA", "hF"])
    op("remote_post", now=T + 10 + i, host="hA", path="/api/drop", body={}, timeout=3.0)
    op("remote_post", now=T + 10 + i, host="hF", path="/api/input", body={}, timeout=3.0)
    op("end_tick", now=T + 10 + i)
op("status_fresh", now=T + 20)
op("rows", now=T + 20)
op("host_rows", now=T + 20, hosts=ALL)
op("begin_tick", now=T + 21, hosts=["hA", "hF", "hI"])
op("rows", now=T + 21)
op("end_tick", now=T + 21)
op("status_fresh", now=T + 700)           # geri çekilme bitti ama hA satırı bayat (last_ok_at T-5)
op("host_rows", now=T + 700, hosts=["hA", "hF", "hI"])
# probe: bayat host'lar (hB hG hH hC hE hD hX), en çok 2 yoklama/tick
op("begin_tick", now=T + 30, hosts=["hB", "hC", "hD", "hE", "hG", "hH", "hX"])
op("probe", now=T + 30)
op("rows", now=T + 30)
op("probe", now=T + 31)                    # hız sınırı: aynı host'lar tekrar yoklanmaz
op("end_tick", now=T + 31)
op("begin_tick", now=T + 32, hosts=["hB", "hG", "hH"])
op("probe", now=T + 32)
op("refresh", now=T + 32, host="hG")
op("end_tick", now=T + 32)
op("status_any", now=T + 33)
op("begin_tick", now=T + 40, hosts=["hI"])
op("remote_post", now=T + 40, host="hI", path="/api/drop", body={}, timeout=3.0)
op("end_tick", now=T + 40)
for i in range(2):
    op("begin_tick", now=T + 41 + i, hosts=["hI"])
    op("remote_post", now=T + 41 + i, host="hI", path="/api/drop", body={}, timeout=3.0)
    op("end_tick", now=T + 41 + i)
op("host_rows", now=T + 45, hosts=["hI"])

results = []
for o in ops:
    if o["op"] == "mark":
        results.append(None)
        continue
    n0 = len(LOG)
    r = run(o)
    results.append({"res": r, "log": json.loads(json.dumps(LOG[n0:]))})
    # yoklama istekleri arka planda tamamlanır: günlük sırası sabit (senkron çağrılar)

# ── orphan_summary (TAM çıktı) ─────────────────────────────────────────────────────────────────────────────────────────
ORPHANS = []
st_path = periodic.STATE_JSON


def orphan_case(name, content):
    if content is None:
        if os.path.exists(st_path):
            os.remove(st_path)
    else:
        os.makedirs(os.path.dirname(st_path), exist_ok=True)
        open(st_path, "w").write(content)
    ORPHANS.append({"name": name, "state": content, "summary": periodic.orphan_summary()})


detail = {"sockets": {"orphans": [{"p": 1}, {"p": 2}], "deleted": [], "killed": []}, "procs": [{"pid": 1}], "hogs": [{"name": "x"}, {"n": 2}, {}]}
orphan_case("full", json.dumps({"orphan_watch": {"detail": detail, "last_end": 1700000123.456, "last_ok": True}, "other": {"x": 1}}))
orphan_case("missing_file", None)
orphan_case("not_json", "{oops")
orphan_case("root_list", "[1]")
orphan_case("orphan_watch_not_dict", json.dumps({"orphan_watch": [1, 2]}))
orphan_case("detail_not_dict", json.dumps({"orphan_watch": {"detail": "x", "last_end": 5}}))
orphan_case("sockets_not_dict", json.dumps({"orphan_watch": {"detail": {"sockets": [1], "procs": "abc", "hogs": 7}}}))
orphan_case("lists_wrong_types", json.dumps({"orphan_watch": {"detail": {"sockets": {"orphans": {"a": 1}}, "procs": None, "hogs": [1]}, "last_ok": False}}))
orphan_case("empty", "{}")
orphan_case("floats", json.dumps({"orphan_watch": {"last_end": 1796572203.3721395, "last_ok": None, "detail": {}}}))

json.dump({"routes": ROUTES, "hosts": {n: {"name": n, "token": r["token"]} for n, r in REC.items()}, "seeds": SEEDS, "seed_values": sorted(SEED_VALUES),
           "ops": ops, "results": results, "orphans": ORPHANS}, open(OUT, "w"), ensure_ascii=False, separators=(",", ":"))
print("ok ops", len(ops), "orphans", len(ORPHANS), "requests", sum(len(r["log"]) for r in results if r))
srv.shutdown()
