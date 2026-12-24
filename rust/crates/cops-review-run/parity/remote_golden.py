#!/usr/bin/env python3
"""D9 kehaneti (docs/rs-c9.md): GERÇEK Python uzak kolu (`web_steward` uzak kapıları + `RemoteReviewDriver`, `review_remote_run.
RemoteReviewProc`, `web_review.remote_verify`/`RemoteVerifyIO`, `web_review.run_job` uzak kolu) SAHTE uzak host ile. Ağ YOK
(`_remote.status/get/post`, `web_hosts.proxy_get/proxy_action`, `_remote_ref`, `remote_projects`, `hosts_mod.get_host`, `steward_config`
yamalı), gerçek claude/agy/ucli çalışmaz. Saat ve uyku SANAL (`FakeTime`: `time.time/monotonic/sleep`). Python DEĞİŞMEZ.
Sahte host bir BELİRTİMDİR (`world`, JSON): durum önbelleği zamana göre (`status[host]` = [{from, doc}]), `get`/`post` yanıtları yola
göre kural listesi (`match` altküme eşleşmesi + `seq` sayaçlı | `by_time` | `resp`). Aynı belirtimi Rust testi (`tests/remote_parity.rs`)
kendi sahte `RemoteReviewIo`suyla yorumlar; çağrı günlüğü, olaylar ve dönüşler bire bir karşılaştırılır.
Çıktı `fixtures/remote.json`. Kullanım: `PYTHONHASHSEED=0 python3 -I parity/remote_golden.py [--check]`."""
import copy, json, os, shutil, site, subprocess, sys, threading, time as _real_time
from types import SimpleNamespace
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
TMP = env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
CHECK = "--check" in sys.argv
KEEP = {"CLAUDEOPS_DIR", "HOME", "CLAUDEOPS_EXTENSIONS", "CLAUDEOPS_DIAG_LOG", "TMUX_TMPDIR", "TZ"}
D = TMP
os.environ["LANG"] = "C.UTF-8"
os.environ["PATH"] = "/usr/bin:/bin"
for k in list(os.environ):
    if k not in KEEP and k not in ("LANG", "PATH"):
        del os.environ[k]
from claudeops import review as rv  # noqa: E402
from claudeops import review_remote_run as rrun  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

NOW0 = 1797000000.0
MONO0 = 1000.0
RUN_NOW = 1797000000.5
REP1 = "## R-1 | P2 | a.py:3 | Başlık\nGövde metni var.\n"
REP2 = ("## R-1 | P2 | a.py:3 | Başlık bir\nGövde metni var.\n\n## R-2 | P3 | b.py | İkinci bulgu\nİkinci gövde ğüşiöç.\n"
        "\n## R-3 | P1 | c.py:9 | Üçüncü bulgu\nÜçüncü gövde.\n")
PROJ = {"name": "proj", "blueprint": "proj", "running": True, "cwd": "/r/proj", "busy": False}
RVW = {"name": "rvw_proj", "running": True, "cwd": "/r/proj", "busy": False}


class FakeTime:
    """Sanal saat: `time.time` (duvar), `time.monotonic`, `time.sleep`; kalanı gerçek `time` modülüne düşer."""

    def __init__(self, now0, mono0):
        self.now0, self.mono0, self.t = now0, mono0, 0.0
        self.lock = threading.Lock()

    def time(self):
        return self.now0 + self.t

    def monotonic(self):
        return self.mono0 + self.t

    def sleep(self, s):
        with self.lock:
            self.t += float(s)

    def __getattr__(self, n):
        return getattr(_real_time, n)


def match(m, args):
    return all(k in args and args[k] == v for k, v in (m or {}).items())


class World:
    """Belirtimin Python yorumu (Rust yorumuyla AYNI anlam)."""

    def __init__(self, spec, vt):
        self.spec, self.vt = spec, vt
        self.calls, self.events, self.diag, self.builds = [], [], [], []
        self.counters = {}
        self.ref_n = 0

    # ayarlar
    def hosts(self):
        return self.spec.get("hosts", ["h1"])

    def remote_actions(self, sid):
        ra = self.spec.get("remote_actions", True)
        if isinstance(ra, dict):
            return bool(ra.get(sid, ra.get("*", True)))
        return bool(ra)

    def owner(self, project):
        return (self.spec.get("owners") or {}).get(project, "default")

    def backing(self):
        return self.spec.get("backing_off") or {}

    # durum önbelleği
    def status(self, host):
        sched = (self.spec.get("status") or {}).get(host)
        if sched is None:
            return None
        cur = None
        for e in sched:
            if e["from"] <= self.vt.t:
                cur = e
        if cur is None or cur["doc"] is None:
            return None
        doc = copy.deepcopy(cur["doc"])
        age = doc.pop("age", 0)
        doc.setdefault("ok", True)
        if "last_ok_at" not in doc:
            doc["last_ok_at"] = self.vt.time() - age
        return doc

    def pick(self, kind, path, args):
        rules = (self.spec.get(kind) or {}).get(path) or []
        for i, rule in enumerate(rules):
            if not match(rule.get("match"), args):
                continue
            if "seq" in rule:
                key = (kind, path, i)
                n = self.counters.get(key, 0)
                self.counters[key] = n + 1
                r = rule["seq"][min(n, len(rule["seq"]) - 1)]
            elif "by_time" in rule:
                r = None
                for e in rule["by_time"]:
                    if e["from"] <= self.vt.t:
                        r = e["resp"]
                if r is None:
                    r = rule["by_time"][0]["resp"]
            else:
                r = rule["resp"]
            return copy.deepcopy(r[0]), r[1]
        return ({"ok": True}, 200) if kind == "post" else ({"ok": False, "error": "no rule"}, 404)

    def remote_ref(self, host, name, sid=""):
        seq = self.spec.get("remote_ref") or [["", ""]]
        r = seq[min(self.ref_n, len(seq) - 1)]
        self.ref_n += 1
        return r[0], r[1]


class FakeRemote:
    """`ws._remote` yerine: `status/get/post` (imza `_RemoteIO` ile aynı)."""

    def __init__(self, w):
        self.w = w

    def status(self, host):
        return self.w.status(host)

    def get(self, path, host, query, timeout=None):
        self.w.calls.append({"m": "get", "host": host, "path": path, "args": dict(query), "timeout": timeout})
        return self.w.pick("get", path, dict(query))

    def post(self, path, host, body, timeout=None):
        self.w.calls.append({"m": "post", "host": host, "path": path, "args": copy.deepcopy(body), "timeout": timeout})
        return self.w.pick("post", path, body)


class FakeWH:
    """`web_hosts` yerine (RemoteVerifyIO)."""

    def __init__(self, w):
        self.w = w

    def proxy_get(self, path, host, query, dedup=True, timeout=None):
        self.w.calls.append({"m": "get", "host": host, "path": path, "args": dict(query), "timeout": timeout})
        return self.w.pick("get", path, dict(query))

    def proxy_action(self, path, host, body, timeout=None):
        self.w.calls.append({"m": "post", "host": host, "path": path, "args": copy.deepcopy(body), "timeout": timeout})
        return self.w.pick("post", path, body)


def jn(x):
    return json.loads(json.dumps(x, ensure_ascii=False))


def patches(w, vt):
    ps = [
        mock.patch.object(ws, "time", vt), mock.patch.object(ws, "_remote", FakeRemote(w)),
        mock.patch.object(ws, "_remote_sleep", vt.sleep),
        mock.patch.object(ws.hosts_mod, "get_host", lambda h: {"name": h} if h in w.hosts() else None),
        mock.patch.object(ws, "steward_config", lambda sid="default": SimpleNamespace(remote_actions=w.remote_actions(sid))),
        mock.patch.object(ws, "_remote_ref", w.remote_ref),
        mock.patch.object(wr, "remote_projects", lambda idx=None: {p: (o, None) for p, o in (w.spec.get("owners") or {}).items()}),
        mock.patch.object(sw, "log_event", lambda event, *, paths=None, **data: w.events.append(
            [event, paths if isinstance(paths, str) else "", jn(data)])),
        mock.patch.object(ws, "diag_log", lambda event, **data: w.diag.append([event, jn(data)])),
        mock.patch.object(wr.RemoteVerifyIO, "_wh", lambda self: FakeWH(w)),
    ]
    return ps


def reset_state(w, vt):
    ws._DENIED_LOGGED.clear()
    ws._HOST_HEALTH.clear()
    for h, until in w.backing().items():
        ws._HOST_HEALTH[h] = {"until": vt.now0 + until}
    with wr._SELF_VERIFY_LOCK:
        wr._SELF_VERIFY.clear()
        wr._SELF_VERIFY_RESERVED.clear()
    wr._JOBS.clear()
    wr._ACTIVE.clear()


# ── işlemler (Python) ────────────────────────────────────────────────────────────────────────────

class Ctx:
    def __init__(self, spec, w, vt):
        self.spec, self.w, self.vt = spec, w, vt
        self.drv = ws.RemoteReviewDriver(spec.get("project", "proj"), spec.get("host", "h1")) if "project" in spec else None
        self.proc = None


def build_fn(w, b):
    def build(before):
        w.builds.append(before)
        if b.get("mode") == "none":
            return None, list(b.get("written", []))
        return before + b.get("add", ""), list(b.get("written", []))
    return build


def do_op(c, op):
    k, w, vt = op["op"], c.w, c.vt
    if k == "advance":
        vt.sleep(op["secs"])
        return None
    if k == "denied":
        return ws._remote_denied(op["name"], op["actor"], op["kind"], op["sid"], op["want"], op["proj_host"])
    if k == "files_gate":
        return ws._remote_files_gate(op["host"], op["sid"])
    if k == "rows":
        return ws._remote_rows(op["host"])
    if k == "running_row":
        return list(ws._remote_running_row(op["host"], op["name"]))
    if k == "wait_closed":
        return ws._remote_wait_closed(op["host"], op["name"], op["timeout"])
    if k == "post":
        return ws._remote_post(op["host"], op["path"], op["body"], op["timeout"])
    if k == "read_full":
        return ws._remote_read_full(op["host"], op["name"], op["path"], op["budget"])
    if k == "before":
        return list(ws._remote_before(op["host"], op["name"], op["path"], op["fname"]))
    if k == "derived_of":
        return sw.derived_of(op["name"], op["key"])
    if k == "folder_of":
        return ws._remote_folder_of(op["rows"])
    if k == "host_fresh":
        return ws._host_fresh(op["st"], op["now"])
    if k == "transport":
        return ws._is_transport_error(op["host"], op["parsed"], op["status"])
    d = c.drv
    if k == "ready":
        return list(d.ready())
    if k == "cwd":
        try:
            return {"ok": d.cwd()}
        except RuntimeError as e:
            return {"err": str(e)}
    if k == "start":
        return d.start(op["model"], op["effort"])
    if k == "send":
        return d.send(op["text"])
    if k == "poll":
        return d.poll()
    if k == "read_rel":
        return d.read_rel(op["rel"])
    if k == "export":
        return d.export_file(op["fname"], build_fn(w, op["build"]), op.get("notify", ""))
    if k == "sweep":
        return d.sweep()
    if k == "stop":
        return d.stop()
    # proc
    if k == "proc":
        t = op.get("timing") or {}
        c.proc = rrun.RemoteReviewProc(d, op["model"], op["effort"], op["prompt"],
                                       lambda text: bool(wr._REPORT_HEAD_RE.search(text or "")),
                                       sleep=vt.sleep, clock=vt.monotonic, poll_seconds=t.get("poll", 1.0),
                                       min_wait=t.get("min_wait", 3.0), start_grace=t.get("grace", 5.0))
        return None
    p = c.proc
    if k == "communicate":
        try:
            out, err = p.communicate(timeout=op.get("timeout"))
            return {"done": [out, err], "rc": p.returncode}
        except subprocess.TimeoutExpired:
            return {"timeout": True, "rc": p.returncode}
    if k == "abort":
        p.abort()
        return {"rc": p.returncode}
    if k == "terminate":
        p.terminate()
        return {"rc": p.returncode}
    if k == "wait":
        return {"wait": p.wait(), "rc": p.returncode}
    if k == "rc":
        return {"rc": p.poll()}
    raise AssertionError(k)


def run_units(spec):
    vt = FakeTime(spec.get("now0", NOW0), spec.get("mono0", MONO0))
    w = World(spec, vt)
    reset_state(w, vt)
    from contextlib import ExitStack
    with ExitStack() as st:
        for p in patches(w, vt):
            st.enter_context(p)
        c = Ctx(spec, w, vt)
        res = [jn(do_op(c, op)) for op in spec["ops"]]
    return {"results": res, "calls": w.calls, "events": w.events, "diag": w.diag, "builds": w.builds, "t": vt.t}


# ── doğrulama (remote_verify) ────────────────────────────────────────────────────────────────────

def seed_findings(paths, states):
    review_file = os.path.join(D, "state", "steward", "reviews/proj/evren/glm-5.3/default/20261211144000/20261211144000.md")
    rv.add_findings(paths, "proj", review_file, rv.parse_findings(REP2))
    data = rv.load_findings(paths)
    ids = sorted(data, key=lambda k: data[k]["ref"])
    for i, st in (states or {}).items():
        data[ids[int(i)]]["state"] = st
    rv.save_findings(paths, data)
    return ids


def find_norm(x):
    if isinstance(x, dict):
        return {k: (0 if k.endswith("_at") and isinstance(v, (int, float)) else find_norm(v)) for k, v in x.items()}
    if isinstance(x, list):
        return [find_norm(v) for v in x]
    return x


def norm(x, root):
    if isinstance(x, str):
        return x.replace(root, "@ROOT@")
    if isinstance(x, list):
        return [norm(i, root) for i in x]
    if isinstance(x, dict):
        return {k: norm(v, root) for k, v in x.items()}
    return x


def vreset():
    shutil.rmtree(os.path.join(D, "state"), ignore_errors=True)


def run_verify(spec):
    vreset()
    vt = FakeTime(spec.get("now0", NOW0), spec.get("mono0", MONO0))
    w = World(spec, vt)
    reset_state(w, vt)
    paths = sw.paths_for("default")
    ids = seed_findings(paths, spec.get("states"))
    pre = norm(find_norm(rv.load_findings(paths)), D)
    cfg = sw.Config()
    cfg.lang = spec.get("lang", "tr")
    sp_txt = json.dumps(spec)
    for i, fid in enumerate(ids):
        sp_txt = sp_txt.replace("{%d}" % i, fid)
    w.spec = json.loads(sp_txt)
    rows = [] if spec.get("rows_none") else wr.verify_candidates(cfg, "proj")
    if spec.get("rows_n") is not None:
        rows = rows[:spec["rows_n"]]
    from contextlib import ExitStack
    with ExitStack() as st:
        for p in patches(w, vt):
            st.enter_context(p)
        st.enter_context(mock.patch.object(wr, "_REVIEW_BACKGROUND", False))
        ret = wr.remote_verify(cfg, spec.get("project", "proj"), spec.get("host", "h1"), rows, now=vt.time, sleep=vt.sleep,
                               background=bool(spec.get("background")))
        if spec.get("background"):
            wr._SELF_VERIFY[spec.get("project", "proj").strip()].join(60)
    fnd = rv.load_findings(paths)
    return {"ids": ids, "pre": pre,
            "ret": {k: ret.get(k) for k in ("ok", "code", "error", "project", "host", "session", "findings", "sessions")},
            "findings": norm(find_norm(fnd), D), "calls": w.calls, "events": [[e[0], e[2]] for e in w.events],
            "t": vt.t}


# ── koşu (run_job uzak kolu) ─────────────────────────────────────────────────────────────────────

def wait_pairs(paths):
    return rv.load_history(paths) if hasattr(rv, "load_history") else None


def rd(p):
    try:
        return open(p, "rb").read().decode("utf-8", "replace")
    except OSError:
        return None


def collect_tree(base):
    out = {}
    for dp, dns, fns in os.walk(base):
        dns.sort()
        rel = os.path.relpath(dp, base)
        if rel != ".":
            out[rel + "/"] = ["dir", os.stat(dp).st_mode & 0o777, None]
        for fn in sorted(fns):
            if fn.endswith(".io.jsonl") or fn.endswith(".lock") or fn in ("review_history.json", "findings.json"):
                continue
            fp = os.path.join(dp, fn)
            out[os.path.relpath(fp, base)] = ["file", os.stat(fp).st_mode & 0o777, rd(fp)]
    return out


def run_run(spec):
    import re
    vreset()
    for sub in ("proj",):
        shutil.rmtree(os.path.join(D, sub), ignore_errors=True)
        os.makedirs(os.path.join(D, sub))
    vt = FakeTime(spec.get("now0", NOW0), spec.get("mono0", MONO0))
    w = World(spec, vt)
    reset_state(w, vt)
    paths = sw.paths_for("default")
    cfg = sw.Config()
    cfg.review_slots = spec.get("slots", "evren=1")
    cfg.review_evren_autoscale = "off"
    cfg.review_timeout_minutes = spec.get("timeout_minutes", 45)
    mode = spec.get("mode", "evren")
    target = rv.ReviewTarget(mode, "glm-5.3", "glm-5.3", spec.get("effort", ""), "")
    gate = threading.Event()
    if spec.get("action") != "cancel_before":
        gate.set()
    t = spec.get("timing") or {}
    orig = rrun.RemoteReviewProc

    def factory(*a, **k):
        gate.wait(30)
        return orig(*a, sleep=vt.sleep, clock=vt.monotonic, poll_seconds=t.get("poll", 0.5), min_wait=t.get("min_wait", 1.0),
                    start_grace=t.get("grace", 2.0))
    evs = []
    res = {}
    from contextlib import ExitStack
    with ExitStack() as st:
        for p in patches(w, vt):
            st.enter_context(p)
        st.enter_context(mock.patch.object(wr, "project_head", lambda c: ""))
        st.enter_context(mock.patch.object(wr, "remote_host", lambda project, idx=None: spec.get("host", "h1")))
        st.enter_context(mock.patch.object(wr, "_REMOTE_FN", lambda project, host: ws.RemoteReviewDriver(project, host)))
        st.enter_context(mock.patch.object(rrun, "RemoteReviewProc", factory))
        wr.HEARTBEAT_SECONDS = 1000.0
        cwd = os.path.join(D, "proj")
        r = wr.run_job(paths, cfg, "proj", cwd, target, now=lambda: RUN_NOW, lang="tr")
        if r.get("ok") and spec.get("action") == "cancel_before":
            assert wr.cancel_key(r["key"]) is True
            gate.set()
        if r.get("thread") is not None:
            r["thread"].join(60)
            assert not r["thread"].is_alive(), "koşu iş parçacığı bitmedi"
    hist = rd(os.path.join(D, "state", "steward", "review_history.json"))
    fnd = rd(os.path.join(D, "state", "steward", "findings.json"))
    sd = os.path.join(D, "state", "steward")
    io = None
    for dp, _dn, fns in os.walk(sd):
        for fn in fns:
            if fn.endswith(".io.jsonl"):
                io = rd(os.path.join(dp, fn))
    iores = None
    if io is not None:
        iores = []
        for ln in io.splitlines():
            e = json.loads(ln)
            iores.append([e["ts"], e["role"], e.get("kind"), norm(re.sub(r"pid \d+", "pid @PID@", e["text"]), D)])
    tree = {k: v for k, v in (collect_tree(sd).items() if os.path.isdir(sd) else []) if v[2] is not None}
    for v in tree.values():     # `_write_lesson` GERÇEK saati yazar (sanal değil): biçim denetlenir, değer değil
        v[2] = re.sub(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} proje=", "@TS@ proje=", v[2])
    hobj = json.loads(hist) if hist else None
    if hobj:
        for b in (hobj.get("blocks") or {}).values():
            b.pop("set_at", None)
    return {
        "ret": {"ok": bool(r.get("ok")), "busy": bool(r.get("busy")), "error": norm(r.get("error"), D), "key": r.get("key"),
                "argv": r.get("argv"), "deferred": r.get("deferred")},
        "history": norm(find_norm(hobj), D) if hobj else None,
        "findings": norm(find_norm(json.loads(fnd)), D) if fnd else None,
        "tree": norm(tree, D), "io": iores, "events": w.events, "calls": w.calls, "t": vt.t,
        "after": {"jobs": sorted(wr._JOBS), "slots": wr.active_slots(), "locked": wr._REVIEW_LOCK.locked()},
    }


# ── vektörler ────────────────────────────────────────────────────────────────────────────────────

S = []


def W(rows=None, **kw):
    """Tek host (h1) için dünya belirtimi; `rows` t=0'dan itibaren sabit satırlar."""
    d = {"status": {"h1": [{"from": 0, "doc": {"ok": True, "sessions": rows if rows is not None else [PROJ]}}]}}
    d.update(kw)
    return d


def ok(body=None, st=200):
    return [body if body is not None else {"ok": True}, st]


def sc(name, kind, world, ops, **extra):
    S.append(dict(name=name, kind=kind, spec=dict(world, ops=ops, **extra)))


def U(name, world, ops, **extra):
    sc(name, "units", world, ops, **extra)


def DRV(name, world, ops, **extra):
    sc(name, "units", world, ops, project="proj", host="h1", **extra)


# G: kapılar ------------------------------------------------------------------
dn = lambda **k: dict(op="denied", name="proj", actor="human", kind="review", sid="default", want="h1", proj_host="h1", **k)  # noqa: E731
U("kapı: bilinmeyen host", W(), [dn() | {"want": "zz", "proj_host": "zz"}])
U("kapı: host uyuşmazlığı yerel istenen", W(), [dn() | {"want": "", "proj_host": "h1"}])
U("kapı: host uyuşmazlığı uzak istenen", W(), [dn() | {"want": "h1", "proj_host": ""}])
U("kapı: bilinmeyen host önce, uyuşmazlık sonra", W(), [dn() | {"want": "zz", "proj_host": "h1"}])
U("kapı: remote_actions kapalı", W(remote_actions=False), [dn()])
U("kapı: remote_actions kimlik başına", W(remote_actions={"default": True, "other": False}),
  [dn(), dn() | {"sid": "other"}, dn() | {"sid": "yok"}])
U("kapı: host bayat insan", W(rows=[PROJ], status={"h1": [{"from": 0, "doc": {"ok": True, "age": 100, "sessions": [PROJ]}}]}), [dn()])
U("kapı: host durum yok", {"status": {}}, [dn()])
U("kapı: host ok false", W(status={"h1": [{"from": 0, "doc": {"ok": False, "sessions": []}}]}), [dn()])
U("kapı: last_ok_at 0", W(status={"h1": [{"from": 0, "doc": {"ok": True, "last_ok_at": 0, "sessions": []}}]}), [dn()])
U("kapı: geri çekilmede insan geçer motor reddedilir", W(backing_off={"h1": 300}),
  [dn(), dn() | {"actor": "engine"}, dn() | {"actor": "brain", "name": "proj2"},
   {"op": "advance", "secs": 301}, dn() | {"actor": "engine"}])
U("kapı: taze host izinli", W(), [dn(), dn() | {"actor": "engine"}, dn() | {"actor": ""}])
U("kapı: red günlüğü tekrarsız", W(remote_actions=False),
  [dn(), dn(), dn() | {"actor": "engine"}, {"op": "advance", "secs": 3599}, dn(), {"op": "advance", "secs": 2}, dn(),
   dn() | {"name": "ev2"}, dn() | {"kind": "stop"}])
U("kapı: bayatlık sınırı 60 sn", W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 60, "sessions": []}},
                                                {"from": 1, "doc": {"ok": True, "age": 59, "sessions": []}}]}),
  [dn(), {"op": "advance", "secs": 1}, dn()])
U("kapı: dosya kapısı matrisi", W(hosts=["h1", "h2"], backing_off={"h2": 100},
                              status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": []}}],
                                      "h2": [{"from": 0, "doc": {"ok": True, "sessions": []}}]}),
  [{"op": "files_gate", "host": "", "sid": "default"}, {"op": "files_gate", "host": "zz", "sid": "default"},
   {"op": "files_gate", "host": "h1", "sid": "default"}, {"op": "files_gate", "host": "h2", "sid": "default"},
   {"op": "files_gate", "host": "h1", "sid": "x"}])
U("kapı: dosya kapısı remote_actions kapalı / bayat", W(remote_actions={"default": False, "ok": True},
                                                   status={"h1": [{"from": 0, "doc": {"ok": True, "age": 90, "sessions": []}}]}),
  [{"op": "files_gate", "host": "h1", "sid": "default"}, {"op": "files_gate", "host": "h1", "sid": "ok"}])
rowsq = [{"name": "a", "running": True}, "dizge", 5, None, {"name": "b", "running": False}, {"name": "c"}]
U("satırlar: yalnız nesneler", W(rows=rowsq), [{"op": "rows", "host": "h1"}])
U("satırlar: bayat/yok/geri çekilmede", W(hosts=["h1", "h2", "h3"], backing_off={"h3": 50},
                                       status={"h1": [{"from": 0, "doc": {"ok": True, "age": 99, "sessions": [PROJ]}}],
                                               "h3": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ]}}]}),
  [{"op": "rows", "host": "h1"}, {"op": "rows", "host": "h2"}, {"op": "rows", "host": "h3"}])
U("satırlar: sessions yok ya da dizi değil", W(status={"h1": [{"from": 0, "doc": {"ok": True}}]}) | {}, [{"op": "rows", "host": "h1"}])
U("satırlar: sessions sözlük", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": {"a": 1}}}]}), [{"op": "rows", "host": "h1"}])
rr = [{"name": "rvw_proj", "running": True, "busy": True}, {"name": "rvw_pro", "running": True}, {"name": "x", "running": False},
      {"name": "dup", "running": True}, {"name": "dup", "running": True}, {"name": "dead", "running": False}]
U("çalışan satır: bulunur/yok/ön ek/çift/kapalı", W(rows=rr),
  [{"op": "running_row", "host": "h1", "name": n} for n in ("rvw_proj", "rvw", "x", "dup", "dead", "yok")])
U("çalışan satır: bayat host", W(rows=rr, status={"h1": [{"from": 0, "doc": {"ok": True, "age": 61, "sessions": rr}}]}),
  [{"op": "running_row", "host": "h1", "name": "rvw_proj"}])
U("kapanma bekleme: üçüncü yoklamada kapanır", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [RVW]}},
                                                              {"from": 4, "doc": {"ok": True, "sessions": []}}]}),
  [{"op": "wait_closed", "host": "h1", "name": "rvw_proj", "timeout": 60.0}])
U("kapanma bekleme: hiç kapanmaz", W(rows=[RVW]), [{"op": "wait_closed", "host": "h1", "name": "rvw_proj", "timeout": 10.0}])
U("kapanma bekleme: host bayat doğrulanamaz", W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 200, "sessions": []}}]}),
  [{"op": "wait_closed", "host": "h1", "name": "rvw_proj", "timeout": 6.0}])
U("kapanma bekleme: zaten kapalı ve kısa süre", W(rows=[PROJ]),
  [{"op": "wait_closed", "host": "h1", "name": "rvw_proj", "timeout": 60.0},
   {"op": "wait_closed", "host": "h1", "name": "rvw_proj", "timeout": 0.5},
   {"op": "wait_closed", "host": "h1", "name": "proj_x", "timeout": 0.0}])
pp = lambda path, body, timeout=120.0: {"op": "post", "host": "h1", "path": path, "body": body, "timeout": timeout}  # noqa: E731
U("gönderim: başarılı yanıt", W(post={"/api/x": [{"resp": ok({"ok": True, "v": 1})}]}), [pp("/api/x", {"a": 1})])
U("gönderim: 404 uç yok", W(post={"/api/x": [{"resp": ok({"ok": False, "error": "e"}, 404)}]}), [pp("/api/x", {})])
U("gönderim: 502/503/504 taşıma hatası", W(post={"/api/a": [{"resp": ok({"ok": False, "error": "bad gw"}, 502)}],
                                              "/api/b": [{"resp": ok({"ok": True}, 503)}],
                                              "/api/c": [{"resp": ok({"error": "x" * 300}, 504)}]}),
  [pp("/api/a", {}), pp("/api/b", {}), pp("/api/c", {})])
U("gönderim: ulaşılamaz gövdesi 0 ve 200", W(post={"/api/a": [{"resp": ok({"ok": False, "error": "h1 unreachable: boom"}, 0)}],
                                                "/api/b": [{"resp": ok({"ok": False, "error": "h1 unreachable: x"}, 200)}],
                                                "/api/c": [{"resp": ok({"ok": False, "error": "h2 unreachable: x"}, 200)}],
                                                "/api/d": [{"resp": ok({"ok": False, "error": "h1 unreachable: x"}, 500)}]}),
  [pp("/api/a", {}), pp("/api/b", {}), pp("/api/c", {}), pp("/api/d", {})])
U("gönderim: sözlük olmayan yanıt", W(post={"/api/a": [{"resp": ok(["liste"], 200)}], "/api/b": [{"resp": ok("metin", 200)}],
                                       "/api/c": [{"resp": ok(None, 200)}]}),
  [pp("/api/a", {}), pp("/api/b", {}), pp("/api/c", {})])
rf = lambda path="/r/proj/F.md", name="proj", budget=10.0: {"op": "read_full", "host": "h1", "name": name, "path": path, "budget": budget}  # noqa: E731
U("tam okuma: başarılı/başarısız/metin değil", W(get={"/api/files/read": [
    {"match": {"path": "/a"}, "resp": ok({"ok": True, "text": "içerik\n"})},
    {"match": {"path": "/b"}, "resp": ok({"ok": False, "code": "files_not_found"}, 404)},
    {"match": {"path": "/c"}, "resp": ok({"ok": True, "text": 5})},
    {"match": {"path": "/d"}, "resp": ok({"ok": True})},
    {"match": {"path": "/e"}, "resp": ok(["x"], 200)},
    {"match": {"path": "/f"}, "resp": ok({"ok": True, "text": ""})}]}),
  [rf("/a"), rf("/b"), rf("/c"), rf("/d"), rf("/e"), rf("/f"), rf("/yok")])
bf = lambda fname, path="/r/proj/F": {"op": "before", "host": "h1", "name": "proj", "path": path, "fname": fname}  # noqa: E731
U("önceki içerik: okunur", W(get={"/api/files/read": [{"resp": ok({"ok": True, "text": "TODO\n"})}]}), [bf("TODO.md"), bf("x.md")])
U("önceki içerik: yok ve oluşturulabilir", W(get={"/api/files/read": [{"resp": ok({"ok": False, "code": "files_not_found"}, 404)}]}),
  [bf("TODO.md"), bf("TOBEDECIDED.md"), bf("DONE.md"), bf("x.md")])
U("önceki içerik: 404 kodsuz / başka kod", W(get={"/api/files/read": [
    {"match": {"path": "/n1"}, "resp": ok({"ok": False}, 404)},
    {"match": {"path": "/n2"}, "resp": ok({"ok": False, "code": "files_too_big"}, 404)},
    {"match": {"path": "/n3"}, "resp": ok({"ok": False, "error": "x"}, 200)},
    {"match": {"path": "/n4"}, "resp": ok({"ok": False, "code": "files_not_found"}, 200)},
    {"match": {"path": "/n5"}, "resp": ok(["liste"], 404)},
    {"match": {"path": "/n6"}, "resp": ok({"ok": None}, 404)}]}),
  [bf("TODO.md", f"/n{i}") for i in range(1, 7)])
names = [("proj", "proj"), ("proj", "proj20261201"), ("proj", "proj20261201_3"), ("proj", "proj_2"), ("proj", "proj2"), ("proj", "projx"),
         ("proj", "proj20261301"), ("proj", "proj20260230"), ("proj", "proj20261201_"), ("proj", "proj_"), ("proj", "proj_x"),
         ("x", "rvw_x"), ("proj", "rvw_proj"), ("", "x"), ("a", "a20261231_12"), ("a", "A"), ("a", "a20260100"), ("a", "a2026120")]
U("derived_of tablosu", {}, [{"op": "derived_of", "key": k, "name": n} for k, n in names])
fo = [
    [], [{"running": True, "cwd": "/a"}], [{"running": True, "cwd": "/a"}, {"running": True, "cwd": "/a"}],
    [{"running": True}], [{"running": False, "cwd": "/a"}, {"running": False, "cwd": "/a"}],
    [{"running": False, "cwd": "/a"}, {"running": False, "cwd": "/b"}], [{"running": False}, {"cwd": "/c"}],
    [{"running": True, "cwd": "/z"}, {"running": False, "cwd": "/y"}], [{"cwd": 5, "running": 0}],
]
U("klasör seçimi tablosu", {}, [{"op": "folder_of", "rows": r} for r in fo])
hf = [
    (None, 5.0), ({}, 5.0), ({"ok": False, "last_ok_at": 5.0}, 6.0), ({"ok": True}, 6.0), ({"ok": True, "last_ok_at": 0}, 6.0),
    ({"ok": True, "last_ok_at": 100.0}, 160.0), ({"ok": True, "last_ok_at": 100.0}, 160.5), ({"ok": 1, "last_ok_at": "1"}, 2.0),
]
U("host_fresh tablosu", {}, [{"op": "host_fresh", "st": s, "now": n} for s, n in hf])
tr = [("h1", {"ok": False, "error": "h1 unreachable: x"}, 0), ("h1", {"ok": False, "error": "h1 unreachable: x"}, 200),
      ("h1", {"ok": False, "error": "h1 unreachable: x"}, 404), ("h1", {"ok": False, "error": "h2 unreachable: x"}, 0),
      ("h1", {"ok": True, "error": "h1 unreachable: x"}, 0), ("h1", {"error": "h1 unreachable: x"}, 0), ("h1", {"ok": False}, 0),
      ("h1", [], 502), ("h1", {}, 503), ("h1", {}, 504), ("h1", {}, 500), ("h1", "metin", 200), ("h1", {"ok": False, "error": None}, 0),
      ("h1", {"ok": False, "error": "h1 unreachable:"}, 0), ("h1", {"ok": False, "error": " h1 unreachable: "}, 0)]
U("taşıma hatası tablosu", {}, [{"op": "transport", "host": h, "parsed": p, "status": s} for h, p, s in tr])

# D: sürücü -------------------------------------------------------------------
own = {"owners": {"proj": "own1"}, "remote_actions": {"own1": True, "default": False}}
DRV("sürücü ready: tamam, klasör bulunur", W(**own), [{"op": "ready"}, {"op": "cwd"}])
DRV("sürücü ready: sahibin remote_actions kapalı", W(owners={"proj": "own1"}, remote_actions={"own1": False}), [{"op": "ready"}])
DRV("sürücü ready: sahip yok varsayılan kimlik", W(remote_actions={"default": False}), [{"op": "ready"}])
DRV("sürücü ready: host bayat", W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 99, "sessions": [PROJ]}}]}), [{"op": "ready"}, {"op": "cwd"}])
DRV("sürücü ready: bilinmeyen host", W(hosts=[]), [{"op": "ready"}])
DRV("sürücü ready: klasör bilinmiyor", W(rows=[{"name": "baska", "running": True, "cwd": "/r/baska"}]), [{"op": "ready"}, {"op": "cwd"}])
DRV("sürücü ready: tam adlı iki çalışan satır belirsiz", W(rows=[PROJ, dict(PROJ, cwd="/r/ikinci")]), [{"op": "ready"}])
DRV("sürücü ready: proje oturumları (blueprint/türev)",
    W(rows=[{"name": "proj20261201_2", "running": False, "cwd": "/r/p"}, {"name": "oto", "blueprint": "proj", "running": False, "cwd": "/r/p"},
            {"name": "projx", "running": True, "cwd": "/r/x"}]), [{"op": "ready"}])
DRV("sürücü ready: türev iki farklı klasör", W(rows=[{"name": "proj20261201", "running": False, "cwd": "/r/a"},
                                                   {"name": "proj20261202", "running": False, "cwd": "/r/b"}]), [{"op": "ready"}])
DRV("sürücü ready: tam adlı kapalı satır klasörü", W(rows=[{"name": "proj", "running": False, "cwd": "/r/k"}]), [{"op": "ready"}, {"op": "cwd"}])
DRV("sürücü cwd: önbellek korunur", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ]}},
                                                    {"from": 5, "doc": {"ok": True, "age": 90, "sessions": [PROJ]}}]}),
    [{"op": "cwd"}, {"op": "advance", "secs": 5}, {"op": "cwd"}, {"op": "ready"}, {"op": "cwd"}])

READY_AFTER = lambda extra=None: W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ]}},  # noqa: E731
                                              {"from": 2, "doc": {"ok": True, "sessions": [PROJ, RVW]}}]}, **(extra or {}))
ST = {"op": "start", "model": "glm-5.3", "effort": "high"}
DRV("sürücü start: temiz başlatma (kayıt, başlat, /clear)", READY_AFTER(), [ST], )
for _e in ("xhigh", "low", "", "medium", "max", "high"):
    DRV(f"sürücü start: effort {_e!r}", READY_AFTER(), [dict(ST, effort=_e)])
DRV("sürücü start: kayıtlı kapalı satır register atlanır",
    W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ, dict(RVW, running=False)]}},
                     {"from": 2, "doc": {"ok": True, "sessions": [PROJ, RVW]}}]}), [ST])
DRV("sürücü start: kayıt hatası already/in_use geçer", READY_AFTER({"post": {"/api/register": [{"resp": ok({"ok": False, "error": "name already registered"})}]}}), [ST])
DRV("sürücü start: kayıt hatası in_use", READY_AFTER({"post": {"/api/register": [{"resp": ok({"ok": False, "error": "in_use: x"})}]}}), [ST])
DRV("sürücü start: kayıt hatası başka", READY_AFTER({"post": {"/api/register": [{"resp": ok({"ok": False, "error": "disk dolu"})}]}}), [ST])
DRV("sürücü start: kayıt hatası kodlu", READY_AFTER({"post": {"/api/register": [{"resp": ok({"ok": False, "code": "kod1"})}]}}), [ST])
DRV("sürücü start: kayıt hatası boş", READY_AFTER({"post": {"/api/register": [{"resp": ok({"ok": False})}]}}), [ST])
DRV("sürücü start: başlatma hatası", READY_AFTER({"post": {"/api/start": [{"resp": ok({"ok": False, "error": "kapasite"})}]}}), [ST])
DRV("sürücü start: başlatma hatası kod / boş", READY_AFTER({"post": {"/api/start": [{"resp": ok({"ok": False, "code": "k2"})}]}}), [ST])
DRV("sürücü start: başlatma taşıma hatası", READY_AFTER({"post": {"/api/start": [{"resp": ok({"ok": False, "error": "h1 unreachable: t"}, 0)}]}}), [ST])
DRV("sürücü start: hiç hazır olmaz", W(), [ST])
DRV("sürücü start: busy true kalır sonra hazır", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ]}},
                                                              {"from": 2, "doc": {"ok": True, "sessions": [PROJ, dict(RVW, busy=True)]}},
                                                              {"from": 8, "doc": {"ok": True, "sessions": [PROJ, RVW]}}]}), [ST])
DRV("sürücü start: busy bilinmiyor hazır sayılmaz", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ]}},
                                                                {"from": 2, "doc": {"ok": True, "sessions": [PROJ, {"name": "rvw_proj", "running": True, "cwd": "/r/proj"}]}}]}), [ST])
DRV("sürücü start: /clear hatası", READY_AFTER({"post": {"/api/term/input": [{"resp": ok({"ok": False, "error": "tmux yok"})}]}}), [ST])
DRV("sürücü start: /clear kod hatası", READY_AFTER({"post": {"/api/term/input": [{"resp": ok({"ok": False, "code": "no_exact_match"})}]}}), [ST])
DRV("sürücü start: artık oturum kapatılır", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ, RVW]}},
                                                          {"from": 4, "doc": {"ok": True, "sessions": [PROJ]}},
                                                          {"from": 6, "doc": {"ok": True, "sessions": [PROJ, RVW]}}]}), [ST])
DRV("sürücü start: artık oturum kapanmaz", W(rows=[PROJ, RVW]), [ST])
DRV("sürücü start: aynı adlı iki çalışan satır", W(rows=[PROJ, RVW, dict(RVW)]), [ST])
DRV("sürücü start: hazır değil", W(rows=[]), [ST])
DRV("sürücü send: tek satıra iner", W(rows=[PROJ, RVW]), [{"op": "send", "text": "Bir\n\tİKİ   üç\r\n dört  "},
                                                       {"op": "send", "text": "tek"}, {"op": "send", "text": ""},
                                                       {"op": "send", "text": "a b c　d"}])
DRV("sürücü send: hata/kod/ok", W(rows=[PROJ, RVW], post={"/api/term/input": [
    {"match": {"text": "e1 (Her bulgu başlığı cevapta AYRI bir satırda olmalı.)"}, "resp": ok({"ok": False, "error": "tmux", "code": "k"})},
    {"match": {"text": "e2 (Her bulgu başlığı cevapta AYRI bir satırda olmalı.)"}, "resp": ok({"ok": False, "code": "no_exact_match"})},
    {"match": {"text": "e3 (Her bulgu başlığı cevapta AYRI bir satırda olmalı.)"}, "resp": ok({"ok": 0})},
    {"match": {"text": "e4 (Her bulgu başlığı cevapta AYRI bir satırda olmalı.)"}, "resp": ok({"ok": False, "error": "h1 unreachable: z"}, 0)}]}),
    [{"op": "send", "text": t} for t in ("e1", "e2", "e3", "e4", "ok")])
DRV("sürücü send: belirsiz oturum adı", W(rows=[PROJ, RVW, dict(RVW)]), [{"op": "send", "text": "x"}])
chat = lambda d: {"/api/term/chat": [{"resp": ok(d)}]}  # noqa: E731
DRV("sürücü poll: yok/bayat/satır yok", W(rows=[PROJ]), [{"op": "poll"}])
DRV("sürücü poll: host bayat", W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 99, "sessions": [RVW]}}]}), [{"op": "poll"}])
DRV("sürücü poll: sohbet okunur", W(rows=[PROJ, RVW], get=chat({"ok": True, "supported": True, "user": "u", "assistant": "a"})), [{"op": "poll"}])
DRV("sürücü poll: sohbet desteklenmiyor", W(rows=[PROJ, RVW], get=chat({"ok": True, "supported": False, "user": "u", "assistant": "a"})), [{"op": "poll"}])
DRV("sürücü poll: sohbet ok değil", W(rows=[PROJ, RVW], get=chat({"ok": False, "supported": True, "assistant": "a"})), [{"op": "poll"}])
DRV("sürücü poll: sohbet taşıma hatası", W(rows=[PROJ, RVW], get={"/api/term/chat": [{"resp": ok({"ok": False, "error": "h1 unreachable: x"}, 0)}]}), [{"op": "poll"}])
DRV("sürücü poll: busy değerleri", W(rows=[PROJ, dict(RVW, busy=True)], get=chat({"ok": True, "supported": True, "assistant": "a"})), [{"op": "poll"}])
DRV("sürücü poll: busy alanı yok", W(rows=[PROJ, {"name": "rvw_proj", "running": True, "cwd": "/r/proj"}],
                                   get=chat({"ok": True, "supported": True, "assistant": None, "user": None})), [{"op": "poll"}])
DRV("sürücü poll: belirsiz iki satır", W(rows=[PROJ, RVW, dict(RVW)]), [{"op": "poll"}])
fl = {"get": {"/api/files/read": [{"match": {"path": "/r/proj/a/b.py"}, "resp": ok({"ok": True, "text": "kod\n"})},
                                  {"match": {"path": "/r/proj/c.py"}, "resp": ok({"ok": True, "text": "c\n"})}]}}
DRV("sürücü read_rel: geçersiz yollar", W(**fl, remote_ref=[["proj", "/r/proj"]]),
    [{"op": "read_rel", "rel": r} for r in ("", "/etc/passwd", "a/../b", "..", "a\u0000b", "a/..b", "..a/b")])
DRV("sürücü read_rel: okunur", W(**fl, remote_ref=[["proj", "/r/proj"]]), [{"op": "read_rel", "rel": "a/b.py"}])
DRV("sürücü read_rel: sonda eğik çizgi ve gerçek ad boş", W(**fl, remote_ref=[["", "/r/proj/"]]), [{"op": "read_rel", "rel": "c.py"}])
DRV("sürücü read_rel: klasör yok", W(**fl, remote_ref=[["", ""]]), [{"op": "read_rel", "rel": "c.py"}])
DRV("sürücü read_rel: kapı kapalı", W(**fl, remote_actions=False, remote_ref=[["proj", "/r/proj"]]), [{"op": "read_rel", "rel": "c.py"}])
DRV("sürücü read_rel: dosya yok", W(**fl, remote_ref=[["proj", "/r/proj"]]), [{"op": "read_rel", "rel": "yok.py"}])

EX = lambda **k: dict(op="export", fname="TODO.md", build={"mode": "append", "add": "- yeni\n", "written": ["R-1"]}, **k)  # noqa: E731
FILE = "/r/proj/TODO.md"
rd_seq = lambda *texts: {"get": {"/api/files/read": [{"match": {"path": FILE}, "seq": [ok({"ok": True, "text": t}) for t in texts]}]}}  # noqa: E731
exw = lambda extra=None, rows=None, **kw: dict(W(rows if rows is not None else [PROJ], remote_ref=[["proj", "/r/proj"]], **kw), **(extra or {}))  # noqa: E731
DRV("sürücü export: başarılı, oturum kapalı", exw(rd_seq("a\n", "a\n", "a\n- yeni\n"), rows=[dict(PROJ, running=False)]), [EX()])
DRV("sürücü export: başarılı, oturum açık ve boşta bildirim", exw(rd_seq("a\n", "a\n", "a\n- yeni\n"), rows=[PROJ]),
    [EX(notify="Yeni   bulgular\n var")])
DRV("sürücü export: oturum meşgul bildirim yok", exw(rd_seq("a\n", "a\n", "a\n- yeni\n"), rows=[dict(PROJ, busy=True)]), [EX(notify="haber")])
DRV("sürücü export: bildirim reddedilir", exw(dict(rd_seq("a\n", "a\n", "a\n- yeni\n"), post={"/api/term/input": [{"resp": ok({"ok": False, "error": "x"})}]})),
    [EX(notify="haber")])
DRV("sürücü export: busy bilinmiyor bildirim yok", exw(rd_seq("a\n", "a\n", "a\n- yeni\n"), rows=[{"name": "proj", "running": True, "cwd": "/r/proj"}]),
    [EX(notify="haber")])
DRV("sürücü export: geçersiz dosya adları", exw(), [dict(EX(), fname=f) for f in ("a/b", "..", "a..b", "", "x\u0000y")])
DRV("sürücü export: hazır değil", exw(rows=[]), [EX()])
DRV("sürücü export: uzak klasör yok", exw() | {"remote_ref": [["", ""]]}, [EX()])
DRV("sürücü export: dosya okunamaz", exw({"get": {"/api/files/read": [{"resp": ok({"ok": False, "code": "files_too_big"}, 413)}]}}), [EX(), dict(EX(), fname="x.md")])
DRV("sürücü export: dosya yok oluşturulur", exw({"get": {"/api/files/read": [{"seq": [ok({"ok": False, "code": "files_not_found"}, 404),
                                                                                      ok({"ok": False, "code": "files_not_found"}, 404),
                                                                                      ok({"ok": False, "code": "files_not_found"}, 404),
                                                                                      ok({"ok": True, "text": "- yeni\n"})]}]}}), [EX()])
DRV("sürücü export: oluşturulabilir olmayan yok", exw({"get": {"/api/files/read": [{"resp": ok({"ok": False, "code": "files_not_found"}, 404)}]}}),
    [dict(EX(), fname="NOTES.md")])
DRV("sürücü export: değişiklik yok", exw(rd_seq("a\n")), [dict(EX(), build={"mode": "none", "written": []}),
                                                         dict(EX(), build={"mode": "none", "written": ["R-9"]})])
DRV("sürücü export: tek yeniden deneme sonra başarı", exw(rd_seq("a\n", "b\n", "b\n", "b\n", "b\n- yeni\n")), [EX()])
DRV("sürücü export: çakışma", exw(rd_seq("a\n", "b\n", "b\n", "c\n")), [EX()])
DRV("sürücü export: hedef değişti", exw(rd_seq("a\n", "a\n") | {"remote_ref": [["proj", "/r/proj"], ["proj", "/r/baska"]]}), [EX()])
DRV("sürücü export: hedef gerçek adı değişti", exw(rd_seq("a\n", "a\n") | {"remote_ref": [["proj", "/r/proj"], ["proj2", "/r/proj"]]}), [EX()])
DRV("sürücü export: yazma hatası", exw(dict(rd_seq("a\n", "a\n"), post={"/api/files/write": [{"resp": ok({"ok": False, "error": "izin yok"})}]})), [EX()])
DRV("sürücü export: yazma hatası kod/boş", exw(dict(rd_seq("a\n", "a\n"), post={"/api/files/write": [{"resp": ok({"ok": False, "code": "ro"})}]})), [EX()])
DRV("sürücü export: yazma doğrulanamadı", exw(rd_seq("a\n", "a\n", "a\n")), [EX()])
DRV("sürücü export: gerçek ad kullanılır", exw(rd_seq("a\n", "a\n", "a\n- yeni\n"), rows=[dict(PROJ, name="proj20261201")]) | {
    "remote_ref": [["proj20261201", "/r/proj"]],
    "get": {"/api/files/read": [{"match": {"name": "proj20261201", "path": FILE}, "seq": [ok({"ok": True, "text": t}) for t in ("a\n", "a\n", "a\n- yeni\n")]}]}},
    [EX(notify="n")])
DRV("sürücü sweep: kapalı ve açık", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ, RVW]}},
                                                 {"from": 3, "doc": {"ok": True, "sessions": [PROJ]}}]}),
    [{"op": "sweep"}, {"op": "advance", "secs": 3}, {"op": "sweep"}])
DRV("sürücü sweep: kapı kapalı dokunmaz", W(rows=[PROJ, RVW], remote_actions=False), [{"op": "sweep"}])
DRV("sürücü sweep: host bayat dokunmaz", W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 100, "sessions": [PROJ, RVW]}}]}), [{"op": "sweep"}])
DRV("sürücü sweep: belirsiz iki satır eylem yok", W(rows=[PROJ, RVW, dict(RVW)]), [{"op": "sweep"}, {"op": "stop"}, {"op": "stop"}])
DRV("sürücü stop: en iyi çaba", W(rows=[PROJ, RVW]), [{"op": "stop"}])
DRV("sürücü stop: taşıma hatası yutulur", W(rows=[PROJ, RVW], post={"/api/stop": [{"resp": ok({"ok": False, "error": "h1 unreachable: x"}, 0)}]}),
    [{"op": "stop"}])

# P: RemoteReviewProc ---------------------------------------------------------
# zaman çizelgesi: start() t=2'de boşta satırı görür, /clear + 2 sn uyku, istem t=4'te gider; yanıtlar t>=5'te değişir
PRC = [{"op": "proc", "model": "glm-5.3", "effort": "medium", "prompt": "Gözden geçir.", "timing": {"poll": 1.0, "min_wait": 3.0, "grace": 5.0}}]
CO = {"op": "communicate", "timeout": 120.0}
CH = lambda *by: {"/api/term/chat": [{"by_time": [{"from": t, "resp": ok({"ok": True, "supported": True, "user": "", "assistant": a})} for t, a in by]}]}  # noqa: E731
RSEQ = lambda *by: {"status": {"h1": [{"from": t, "doc": {"ok": True, "sessions": [PROJ] + rows}} for t, rows in by]}}  # noqa: E731
BUSY, IDLE = [dict(RVW, busy=True)], [dict(RVW, busy=False)]
UP = ((0, []), (2, IDLE))


def P(name, world, ops, timing=None, **extra):
    pre = [dict(PRC[0], timing=timing)] if timing else PRC
    DRV(name, world, pre + ops, **extra)


P("proc: kararlı rapor bitirir", W(**RSEQ((0, []), (2, IDLE), (3, BUSY), (8, IDLE)), get=CH((0, "ESKİ"), (8, REP1))), [CO, {"op": "rc"}])
P("proc: rapor başlıksız rc 2", W(**RSEQ(*UP), get=CH((0, "ESKİ"), (5, "sadece sohbet"))), [CO, {"op": "rc"}])
P("proc: BULGU YOK kabul", W(**RSEQ(*UP), get=CH((0, ""), (5, "BULGU YOK\n"))), [CO])
P("proc: oturum rapordan önce kapandı", W(**RSEQ((0, []), (2, IDLE), (3, BUSY), (9, [])), get=CH((0, ""), (5, "yarım cevap"))), [CO])
P("proc: oturum kapandı rapor var", W(**RSEQ((0, []), (2, IDLE), (3, BUSY), (9, [])), get=CH((0, ""), (5, REP1))), [CO])
P("proc: erken kapanma ölü sayılmaz (başlangıç payı)", W(**RSEQ((0, []), (2, IDLE), (3, []), (7, IDLE)), get=CH((0, ""), (8, REP1))), [CO])
P("proc: başlangıç payı sonrası kapalı", W(**RSEQ((0, []), (2, IDLE), (3, [])), get=CH((0, "ESKİ"))), [CO])
P("proc: eski cevap yok sayılır", W(**RSEQ(*UP), get=CH((0, "ESKİ CEVAP"), (10, REP1))), [CO])
P("proc: boş ve boşluk cevap eşleşmez", W(**RSEQ(*UP), get=CH((0, "  \n"), (6, REP1))), [CO])
P("proc: min_wait dolmadan bitmez", W(**RSEQ(*UP), get=CH((0, ""), (5, REP1))), [CO], timing={"poll": 1.0, "min_wait": 10.0, "grace": 5.0})
P("proc: min_wait sıfır poll 2.5", W(**RSEQ(*UP), get=CH((0, ""), (5, REP1))), [CO], timing={"poll": 2.5, "min_wait": 0.0, "grace": 1.0})
P("proc: değişen cevap kararlılığı sıfırlar", W(**RSEQ(*UP), get=CH((0, ""), (5, REP1), (7, REP1 + "ek\n"))), [CO])
P("proc: busy true iken bitmez zaman aşımı", W(**RSEQ((0, []), (2, IDLE), (3, BUSY)), get=CH((0, ""), (5, "kısmi"))),
  [dict(CO, timeout=15.0), {"op": "rc"}, {"op": "wait"}, {"op": "rc"}, dict(CO, timeout=15.0)])
P("proc: zaman aşımı sonrası iki kez bekleme", W(**RSEQ((0, []), (2, IDLE), (3, BUSY)), get=CH((0, ""), (5, "kısmi"))),
  [dict(CO, timeout=10.0), dict(CO, timeout=10.0), {"op": "wait"}, dict(CO, timeout=10.0)])
P("proc: sınırsız zaman aşımı rapor gelir", W(**RSEQ(*UP), get=CH((0, ""), (5, REP1))), [dict(CO, timeout=None)])
P("proc: başlatma hatası", W(**RSEQ((0, [])), post={"/api/start": [{"resp": ok({"ok": False, "error": "kapasite"})}]}), [CO, {"op": "rc"}, CO])
P("proc: başlatma hatası boş mesaj", W(**RSEQ((0, [])), post={"/api/start": [{"resp": ok({"ok": False})}]}), [CO])
P("proc: istem gönderilemedi", W(**RSEQ(*UP),
                                post={"/api/term/input": [{"match": {"text": "/clear"}, "resp": ok({"ok": True})},
                                                          {"resp": ok({"ok": False, "error": "tmux çöktü"})}]}),
  [CO, {"op": "rc"}])
P("proc: istem gönderilemedi boş mesaj", W(**RSEQ(*UP),
                                         post={"/api/term/input": [{"match": {"text": "/clear"}, "resp": ok({"ok": True})},
                                                                   {"resp": ok({"ok": False})}]}), [CO])
P("proc: hazırlıktan önce iptal", W(**RSEQ(*UP), get=CH((0, ""), (5, REP1))), [{"op": "abort"}, CO, {"op": "wait"}, {"op": "rc"}])
P("proc: terminate ve wait", W(**RSEQ(*UP), get=CH((0, ""), (5, REP1))), [{"op": "terminate"}, {"op": "wait"}, CO])
P("proc: host bayat yoklamada bilinmiyor", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ]}},
                                                          {"from": 2, "doc": {"ok": True, "sessions": [PROJ, RVW]}},
                                                          {"from": 5, "doc": {"ok": True, "age": 99, "sessions": [PROJ, RVW]}},
                                                          {"from": 8, "doc": {"ok": True, "sessions": [PROJ, RVW]}}]},
                                get=CH((0, ""), (9, REP1))), [CO])
P("proc: iki satır belirsiz iken bekler", W(status={"h1": [{"from": 0, "doc": {"ok": True, "sessions": [PROJ]}},
                                                         {"from": 2, "doc": {"ok": True, "sessions": [PROJ, RVW]}},
                                                         {"from": 5, "doc": {"ok": True, "sessions": [PROJ, RVW, dict(RVW)]}},
                                                         {"from": 8, "doc": {"ok": True, "sessions": [PROJ, RVW]}}]},
                                       get=CH((0, ""), (9, REP1))), [CO])

# V: remote_verify ------------------------------------------------------------
LIVE = {"name": "proj", "running": True, "busy": False}
VSEQ = lambda *by: {"status": {}, "get": {"/api/status": [{"by_time": [{"from": t, "resp": ok({"sessions": rows})} for t, rows in by]}]}}  # noqa: E731


def V(name, world, **extra):
    sc(name, "verify", world, [], **extra)


def chat_text(*vs):
    return "Bakıyorum.\n" + "".join(f"STEWARD-REVIEW-VERDICT: {{{i}}} {v} {r}\n" for i, v, r in vs)


ALL3 = chat_text((0, "verified", "kodda var"), (1, "refuted", "koda aykırı"), (2, "unclear", "emin değilim"))
seen = lambda a, supported=True: ok({"ok": True, "supported": supported, "assistant": a})  # noqa: E731
# ilk okuma gönderimden ÖNCEKİ yanıttır (baseline); sonraki okumalar sırayla `texts`
vchat = lambda *texts: {"/api/term/chat": [{"seq": [seen("önceki yanıt")] + [seen(a) for a in texts]}]}  # noqa: E731
V("doğrulama: çalışan oturum, üç karar", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}], **vchat(ALL3)}))
V("doğrulama: oturum yok, açar ve kapatır", dict(get={"/api/status": [{"by_time": [{"from": 0, "resp": ok({"sessions": []})},
                                                                                  {"from": 10, "resp": ok({"sessions": [LIVE]})}]}], **vchat(ALL3)}))
V("doğrulama: İngilizce istem", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}], **vchat(ALL3)}), lang="en")
V("doğrulama: yanlış kimlik ve eksik karar", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}], **vchat(
    *[chat_text((0, "verified", "var"), (2, "bilinmez", "x"))] * 2, chat_text((0, "verified", "var"), (2, "refuted", "yok")))}))
V("doğrulama: karar gelmez zaman aşımı", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}], **vchat("bir şey demedim")}))
V("doğrulama: sohbet desteklenmiyor", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}],
                                         "/api/term/chat": [{"resp": ok({"ok": True, "supported": False, "assistant": ALL3})}]}))
V("doğrulama: sohbet alanı supported yok", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}],
                                              "/api/term/chat": [{"resp": ok({"ok": True, "assistant": ALL3})}]}))
V("doğrulama: sohbet hata", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}],
                               "/api/term/chat": [{"resp": ok({"ok": False, "error": "x"}, 500)}]}))
V("doğrulama: meşgul oturum", dict(get={"/api/status": [{"resp": ok({"sessions": [dict(LIVE, busy=True)]})}]}))
V("doğrulama: iki çalışan oturum", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE, dict(LIVE, name="proj20261201")]})}]}))
V("doğrulama: başka host satırı sayılmaz", dict(get={"/api/status": [{"resp": ok({"sessions": [dict(LIVE, host="h2"), dict(LIVE, name="proj_2", host="local")]})}],
                                            **vchat(ALL3)}))
V("doğrulama: başlatma hatası", dict(get={"/api/status": [{"resp": ok({"sessions": []})}]},
                                  post={"/api/start": [{"resp": ok({"ok": False, "error": "kapasite " + "x" * 400})}]}))
V("doğrulama: başlatma hatası gövde", dict(get={"/api/status": [{"resp": ok({"sessions": []})}]},
                                        post={"/api/start": [{"resp": ok({"ok": False})}]}))
V("doğrulama: başlatma yanıtı sözlük değil", dict(get={"/api/status": [{"resp": ok({"sessions": []})}]},
                                              post={"/api/start": [{"resp": ok(["x"])}]}))
V("doğrulama: gönderim hatası", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}]},
                                  post={"/api/term/input": [{"resp": ok({"ok": False, "error": "tmux"})}]}))
V("doğrulama: durum yanıtı sözlük değil", dict(get={"/api/status": [{"resp": ok(["x"])}]}))
V("doğrulama: açılan oturum onay bekliyor kapatılmaz", dict(get={"/api/status": [{"by_time": [
    {"from": 0, "resp": ok({"sessions": []})}, {"from": 10, "resp": ok({"sessions": [dict(LIVE, waiting_for="onay bekliyor")]})}]}],
    **vchat(ALL3)}))
V("doğrulama: açılan oturum hiç görünmez", dict(get={"/api/status": [{"resp": ok({"sessions": []})}], **vchat(ALL3)}))
V("doğrulama: durdurma yanıtı sözlük değil", dict(get={"/api/status": [{"by_time": [{"from": 0, "resp": ok({"sessions": []})},
                                                                                 {"from": 10, "resp": ok({"sessions": [LIVE]})}]}],
                                                  **vchat(ALL3)}, post={"/api/stop": [{"resp": ok("x")}]}))
V("doğrulama: gönderimden önceki yanıt sayılmaz", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}],
                                                       "/api/term/chat": [{"resp": seen(ALL3)}]}))
V("doğrulama: açılan oturumda henüz sohbet yok", dict(get={"/api/status": [{"by_time": [
    {"from": 0, "resp": ok({"sessions": []})}, {"from": 10, "resp": ok({"sessions": [LIVE]})}]}],
    "/api/term/chat": [{"seq": [seen("", False), seen(ALL3)]}]}))
V("doğrulama: bulgu yok", {}, rows_none=True)
V("doğrulama: host yok", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}]}), host="")
V("doğrulama: host boşluklu", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}], **vchat(ALL3)}), host=" h1 ", project=" proj ")
V("doğrulama: doğrulanabilir durumda değil", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}]}),
  states={"0": "approved", "1": "rejected", "2": "exported"})
V("doğrulama: bir bulgu doğrulanabilir", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}], **vchat(ALL3)}),
  states={"0": "approved", "2": "exported"})
V("doğrulama: arka plan iş parçacığı", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}], **vchat(ALL3)}), background=True)
V("doğrulama: sahte ilerleme geç gelen karar", dict(get={"/api/status": [{"resp": ok({"sessions": [LIVE]})}],
                                                    **vchat(*["henüz yok"] * 4, ALL3)}))

# R: koşu ---------------------------------------------------------------------
RUNW = lambda extra=None, rows=None: W(rows if rows is not None else [PROJ], remote_ref=[["proj", "/r/proj"]], **(extra or {}))  # noqa: E731
RSEQ2 = lambda by, **kw: dict(W(**RSEQ(*by)), **kw)  # noqa: E731


def R(name, world, **extra):
    sc(name, "run", world, [], **extra)


R("koşu: başarılı", RSEQ2(((0, []), (2, IDLE), (3, BUSY), (8, IDLE)), get=CH((0, "ESKİ"), (8, REP2)), remote_ref=[["proj", "/r/proj"]]))
R("koşu: açık effort", RSEQ2(((0, []), (2, IDLE)), get=CH((0, ""), (5, REP1)), remote_ref=[["proj", "/r/proj"]]), effort="high")
R("koşu: izin dışı effort", RSEQ2(((0, []), (2, IDLE)), get=CH((0, ""), (5, REP1)), remote_ref=[["proj", "/r/proj"]]), effort="xhigh")
R("koşu: bulgu yok", RSEQ2(((0, []), (2, IDLE)), get=CH((0, ""), (5, "BULGU YOK\n")), remote_ref=[["proj", "/r/proj"]]))
R("koşu: rapor biçimsiz", RSEQ2(((0, []), (2, IDLE)), get=CH((0, ""), (5, "sohbet metni var\n")), remote_ref=[["proj", "/r/proj"]]))
R("koşu: oturum raporsuz kapandı", RSEQ2(((0, []), (2, IDLE), (3, BUSY), (9, [])), get=CH((0, ""), (5, "yarım cevap")), remote_ref=[["proj", "/r/proj"]]))
R("koşu: oturum raporlu kapandı", RSEQ2(((0, []), (2, IDLE), (3, BUSY), (9, [])), get=CH((0, ""), (5, REP1)), remote_ref=[["proj", "/r/proj"]]))
R("koşu: zaman aşımı kısmi metin", RSEQ2(((0, []), (2, IDLE), (3, BUSY)), get=CH((0, ""), (5, "kısmi cevap, başlıksız")), remote_ref=[["proj", "/r/proj"]]),
  timeout_minutes=0.1)
R("koşu: zaman aşımı boş", RSEQ2(((0, []), (2, IDLE), (3, BUSY)), get=CH((0, "")), remote_ref=[["proj", "/r/proj"]]), timeout_minutes=0.1)
R("koşu: başlatma hatası", RSEQ2(((0, []),), post={"/api/start": [{"resp": ok({"ok": False, "error": "boom"})}]}, remote_ref=[["proj", "/r/proj"]]))
R("koşu: istem gönderilemedi", RSEQ2(((0, []), (2, IDLE)), post={"/api/term/input": [
    {"match": {"text": "/clear"}, "resp": ok({"ok": True})}, {"resp": ok({"ok": False, "error": "tmux çöktü"})}]}, remote_ref=[["proj", "/r/proj"]]))
R("koşu: evren dışı hedef reddedilir", RSEQ2(((0, []),), remote_ref=[["proj", "/r/proj"]]), mode="agy", slots="evren=1,agy=1")
R("koşu: host bayat", {"status": {"h1": [{"from": 0, "doc": {"ok": True, "age": 100, "sessions": [PROJ]}}]}, "remote_ref": [["proj", "/r/proj"]]})
R("koşu: klasör bilinmiyor", W(rows=[{"name": "x", "running": True, "cwd": "/r/x"}]))
R("koşu: remote_actions kapalı", RSEQ2(((0, []),), remote_actions=False, remote_ref=[["proj", "/r/proj"]]))
R("koşu: açılmadan iptal", RSEQ2(((0, []), (2, IDLE)), get=CH((0, ""), (5, REP1)), remote_ref=[["proj", "/r/proj"]]), action="cancel_before")

# ── çalıştır ─────────────────────────────────────────────────────────────────────────────────────

RUNNERS = {"units": run_units, "verify": run_verify, "run": run_run}
VEC = []
for d in S:
    sp = d["spec"]
    for sub in ("proj",):
        pass
    try:
        res = RUNNERS[d["kind"]](sp)
    except Exception as e:      # noqa: BLE001
        import traceback
        traceback.print_exc()
        raise SystemExit(f"{d['name']}: {type(e).__name__}: {e}")
    VEC.append({"name": d["name"], "kind": d["kind"], "in": sp, "py": res})
assert len({v["name"] for v in VEC}) == len(VEC), "yinelenen ad"
out = {"now": NOW0, "mono": MONO0, "run_now": RUN_NOW, "vectors": VEC}
path = os.path.join(env.CRATE, "fixtures", "remote.json")
text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        print("fixtures/remote.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
from collections import Counter  # noqa: E402
print(len(VEC), "uzak vektör", dict(Counter(v["kind"] for v in VEC)), sum(len(v["in"]["ops"]) for v in VEC), "işlem")
