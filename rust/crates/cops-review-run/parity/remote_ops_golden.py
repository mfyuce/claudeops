#!/usr/bin/env python3
"""D9 işletim yüzü kehaneti (docs/rs-c9.md): GERÇEK Python `web_review` uzak işlevleri (`remote_projects`, `remote_host`, `remote_driver`,
`remote_ready`, `remote_copy_path`, `remote_block_reason`, `local_owned_names`, `sweep_remote`, `ask_remote_choice`, `export_findings`/
`_export_remote`) + D8 HTTP kancalarının Python gövdeleri (`web_steward` 9110: `_remote_denied(...)`, `web_review.remote_verify`),
SAHTE uzak host ve SAHTE sahiplik/soru deposuyla. Ağ YOK (`_remote.status/get/post`, `web_hosts.proxy_*` yamalı), gerçek claude/agy/ucli
çalışmaz, saat ve uyku SANAL. Python DEĞİŞMEZ. Belirtim (JSON): `own` (ownership indeksi), `projects` {kimlik: {ad: {review_where,
local_path, host}}}, `questions` {kimlik: [...]}, `fs` {yol: dir|file} (`{ROOT}/fs` altında), `files` (uzak dosya modeli: okuma/yazma
yoluyla DEĞİŞİR), `findings` (gerçek findings.json'a tohum) + `remote_golden.py` dünya alanları (`status`, `get`, `post`, `remote_ref`,
`remote_actions`, `hosts`, `backing_off`). Rust testi (`tests/remote_ops_parity.rs`) aynı belirtimi kendi sahte port/io'suyla yorumlar.
`open_remote` için Python'da işlev YOKTUR: golden'daki tanım kehanet değil BELİRTİMdir (gerçek `_remote_rows`/`_remote_named_rows`
yardımcılarını kullanır). Çıktı `fixtures/remote_ops.json`. Kullanım: `PYTHONHASHSEED=0 python3 -I parity/remote_ops_golden.py [--check]`."""
import copy, json, os, shutil, site, sys, threading, time as _real_time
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
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

NOW0 = 1797000000.0
MONO0 = 1000.0
PROJ = {"name": "proj", "blueprint": "proj", "running": True, "cwd": "/r/proj", "busy": False}
RVW = {"name": "rvw_proj", "running": True, "cwd": "/r/proj", "busy": False}
OQ = {"name": "oq", "blueprint": "oq", "running": True, "cwd": "/r/oq", "busy": False}
RVWOQ = {"name": "rvw_oq", "running": True, "cwd": "/r/oq", "busy": False}
LIVE = {"name": "proj", "running": True, "busy": False}


class FakeTime:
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


def jn(x):
    return json.loads(json.dumps(x, ensure_ascii=False))


class World:
    def __init__(self, spec, vt):
        self.spec, self.vt = spec, vt
        self.calls, self.events, self.diag, self.qlog = [], [], [], []
        self.counters = {}
        self.ref_n = 0
        self.files = dict(spec.get("files") or {})
        self.added = 0

    def hosts(self):
        return self.spec.get("hosts", ["h1"])

    def remote_actions(self, sid):
        ra = self.spec.get("remote_actions", True)
        if isinstance(ra, dict):
            return bool(ra.get(sid, ra.get("*", True)))
        return bool(ra)

    def backing(self):
        return self.spec.get("backing_off") or {}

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

    def reject_on_read(self, path):
        """Uzak okuma sırasında sahip bulguyu reddeder (yazımdan hemen önce durum yeniden okunmalı)."""
        spec = self.spec.get("reject_on_read")
        if not spec or path != "/api/files/read":
            return
        with open(spec["path"], encoding="utf-8") as f:
            data = json.load(f)
        for fid in spec["ids"]:
            data[fid]["state"] = "rejected"
        with open(spec["path"], "w", encoding="utf-8") as f:
            json.dump(data, f)

    def pick(self, kind, path, args):
        self.reject_on_read(path)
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
        if self.spec.get("files") is not None:
            if kind == "get" and path == "/api/files/read":
                p = args.get("path")
                if p in self.files:
                    return {"ok": True, "text": self.files[p]}, 200
                return {"ok": False, "code": "files_not_found"}, 404
            if kind == "post" and path == "/api/files/write":
                p = args.get("path")
                if p in self.files or args.get("create"):
                    self.files[p] = args["content"]
                    return {"ok": True}, 200
                return {"ok": False, "error": "nofile"}, 404
        return ({"ok": True}, 200) if kind == "post" else ({"ok": False, "error": "no rule"}, 404)

    def remote_ref(self, host, name, sid=""):
        seq = self.spec.get("remote_ref") or [["", ""]]
        r = seq[min(self.ref_n, len(seq) - 1)]
        self.ref_n += 1
        return r[0], r[1]


class FakeRemote:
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
    def __init__(self, w):
        self.w = w

    def proxy_get(self, path, host, query, dedup=True, timeout=None):
        self.w.calls.append({"m": "get", "host": host, "path": path, "args": dict(query), "timeout": timeout})
        return self.w.pick("get", path, dict(query))

    def proxy_action(self, path, host, body, timeout=None):
        self.w.calls.append({"m": "post", "host": host, "path": path, "args": copy.deepcopy(body), "timeout": timeout})
        return self.w.pick("post", path, body)


def sid_of(paths):
    return paths if isinstance(paths, str) else getattr(paths, "sid", "")


def norm(x, root):
    if isinstance(x, str):
        return x.replace(root, "@ROOT@")
    if isinstance(x, list):
        return [norm(i, root) for i in x]
    if isinstance(x, dict):
        return {k: norm(v, root) for k, v in x.items()}
    return x


def find_norm(x):
    if isinstance(x, dict):
        return {k: (0 if k.endswith("_at") and isinstance(v, (int, float)) else find_norm(v)) for k, v in x.items()}
    if isinstance(x, list):
        return [find_norm(v) for v in x]
    return x


def patches(w, vt, spec):
    own = lambda: copy.deepcopy(spec.get("own") or {"owners": {}, "hosts": {}})  # noqa: E731

    def load_projects(sid):
        if sid in spec.get("proj_err", []):
            raise OSError("projects.json okunamadı")
        base = dict(review_where="", local_path="", host="")
        return {n: SimpleNamespace(**dict(base, **p)) for n, p in ((spec.get("projects") or {}).get(sid) or {}).items()}

    def load_questions(paths):
        sid = sid_of(paths)
        if sid in spec.get("q_err", []):
            raise OSError("questions.json okunamadı")
        base = dict(status="open", created_at=0.0, source="reviewer-where")
        return [SimpleNamespace(**dict(base, **q)) for q in (spec.get("questions") or {}).get(sid, [])]

    def add_question(project, text, source="", options=None, routine=False, paths=None, detail=""):
        if spec.get("add_fail"):
            raise ValueError("boom")
        w.added += 1
        w.qlog.append(["add", sid_of(paths), project, text, source, list(options or [])])
        return SimpleNamespace(id=f"qnew{w.added}", project=project, status="open", created_at=vt.time(), source=source)

    def upsert_project(name, paths=None, **kw):
        w.qlog.append(["upsert", sid_of(paths), name, kw.get("review_where")])
        if spec.get("upsert_fail"):
            raise RuntimeError("upsert")

    def notify(sid, q):
        w.qlog.append(["notify", sid, q.id])
        if spec.get("notify_fail"):
            raise RuntimeError("notify")

    return [
        mock.patch.object(ws, "time", vt), mock.patch.object(ws, "_remote", FakeRemote(w)),
        mock.patch.object(ws, "_remote_sleep", vt.sleep),
        mock.patch.object(ws.hosts_mod, "get_host", lambda h: {"name": h} if h in w.hosts() else None),
        mock.patch.object(ws, "steward_config", lambda sid="default": SimpleNamespace(remote_actions=w.remote_actions(sid))),
        mock.patch.object(ws, "_remote_ref", w.remote_ref),
        mock.patch.object(ws, "_ownership_index", own),
        mock.patch.object(wr, "ownership", own),
        mock.patch.object(wr, "project_cwd", lambda name: ""),
        mock.patch.object(wr, "_REVIEW_BACKGROUND", False),
        mock.patch.object(wr, "_REMOTE_FN", (lambda p, h: ws.RemoteReviewDriver(p, h)) if spec.get("wired", True) else None),
        mock.patch.object(wr, "_NOTIFY_FN", notify if spec.get("notifier", True) else None),
        mock.patch.object(sw, "load_projects", load_projects),
        mock.patch.object(sw, "load_questions", load_questions),
        mock.patch.object(sw, "add_question", add_question),
        mock.patch.object(sw, "upsert_project", upsert_project),
        mock.patch.object(sw, "log_event", lambda event, *, paths=None, **data: w.events.append([event, sid_of(paths), jn(data)])),
        mock.patch.object(ws, "diag_log", lambda event, **data: w.diag.append([event, jn(data)])),
        mock.patch.object(wr.RemoteVerifyIO, "_wh", lambda self: FakeWH(w)),
    ]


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
    wr._SWEPT_AT.clear()
    wr._SWEEPING.clear()
    if wr._REVIEW_LOCK.locked():
        wr._REVIEW_LOCK.release()


def only_fn(kind):
    if kind == "decision":
        return rv.is_decision
    if kind == "plain":
        return lambda v: not rv.is_decision(v)
    return None


def do_op(c, op):
    k, w, vt, spec = op["op"], c.w, c.vt, c.spec
    cfg = sw.Config()
    cfg.lang = spec.get("lang", "tr")
    if k == "advance":
        vt.sleep(op["secs"])
        return None
    if k == "remote_projects":
        return {n: [sid, p.review_where, p.local_path, p.host] for n, (sid, p) in sorted(wr.remote_projects().items())}
    if k == "remote_host":
        return wr.remote_host(op["project"])
    if k == "is_remote":
        return wr.remote_driver(op["project"]) is not None
    if k == "ready":
        return list(wr.remote_ready(op["project"]))
    if k == "copy_path":
        return wr.remote_copy_path(op["name"])
    if k == "block":
        return wr.remote_block_reason(op["project"])
    if k == "local_owned":
        return wr.local_owned_names()
    if k == "owner_of":
        ent = wr.remote_projects().get(op["project"])
        return ent[0] if ent else "default"
    if k == "sweep":
        return wr.sweep_remote(NOW0 + op["at"])
    if k == "ask":
        try:
            return wr.ask_remote_choice(cfg, NOW0 + op["at"])
        except Exception as e:      # noqa: BLE001
            return {"err": str(e)}
    if k == "lock":
        return wr._REVIEW_LOCK.acquire(blocking=False)
    if k == "unlock":
        wr._REVIEW_LOCK.release()
        return None
    if k == "active":
        wr._ACTIVE[op["key"]] = (op["mode"], 0)
        return None
    if k == "inactive":
        wr._ACTIVE.pop(op["key"], None)
        return None
    if k == "open_remote":
        out = set()
        for project, host in ((spec.get("own") or {}).get("hosts") or {}).items():
            if not host:
                continue
            session = ("rvw_" + project)[:48]
            rows = ws._remote_rows(host)
            if rows is not None and ws._remote_named_rows(rows, session):
                out.add(session)
        return sorted(out)
    if k == "http_denied":
        project, rhost = op["project"], op["rhost"]
        return ws._remote_denied(project, "human", "review_verify", (ws._ownership_index().get("owners") or {}).get(project) or "default",
                                 rhost, rhost, None)
    if k == "http_verify":
        data = rv.load_findings(sw.paths_for("default"))
        rows = [dict(data[i], id=i) for i in op["ids"]]
        return wr.remote_verify(cfg, op["project"], op["rhost"], rows, now=vt.time, sleep=vt.sleep, background=False)
    if k == "export":
        cfg.sid = op.get("sid", "default")
        r = wr.export_findings(cfg, op["project"], op["fname"], NOW0 + op["at"], by=op.get("by", ""),
                               states=tuple(op.get("states", ["approved"])), only=only_fn(op.get("only")), note=op.get("note", ""))
        if isinstance(r, dict) and str(r.get("error", "")).startswith("project folder not found"):
            return "LOCAL"
        return r
    raise AssertionError(k)


def run(spec0):
    shutil.rmtree(os.path.join(D, "state"), ignore_errors=True)
    shutil.rmtree(os.path.join(D, "fs"), ignore_errors=True)
    spec = json.loads(json.dumps(spec0).replace("{ROOT}", D))
    for rel, kind in (spec.get("fs") or {}).items():
        p = os.path.join(D, "fs", rel)
        if kind == "dir":
            os.makedirs(p)
        else:
            os.makedirs(os.path.dirname(p), exist_ok=True)
            open(p, "w").write("gitdir: x\n")
    vt = FakeTime(spec.get("now0", NOW0), spec.get("mono0", MONO0))
    w = World(spec, vt)
    reset_state(w, vt)
    paths = sw.paths_for("default")
    if spec.get("findings"):
        rv.save_findings(paths, copy.deepcopy(spec["findings"]))
    from contextlib import ExitStack
    with ExitStack() as st:
        for p in patches(w, vt, spec):
            st.enter_context(p)
        c = SimpleNamespace(spec=spec, w=w, vt=vt)
        res = [jn(do_op(c, op)) for op in spec["ops"]]
    fnd = find_norm(rv.load_findings(paths)) if spec.get("findings") else {}
    out = {"results": res, "calls": w.calls, "events": w.events, "diag": w.diag, "qlog": w.qlog, "files": w.files,
           "findings": fnd, "t": vt.t}
    return norm(out, D)


# ── belirtimler ──────────────────────────────────────────────────────────────────────────────────

S = []


def W(rows=None, **kw):
    d = {"status": {"h1": [{"from": 0, "doc": {"ok": True, "sessions": rows if rows is not None else [PROJ]}}]}}
    d.update(kw)
    return d


def ok(body=None, st=200):
    return [body if body is not None else {"ok": True}, st]


def own(owners=None, hosts=None):
    return {"owners": owners or {}, "hosts": hosts or {}}


def V(name, world, ops, **extra):
    S.append(dict(name=name, spec=dict(world, ops=ops, **extra)))


def proj(rw="", lp="", host="h1"):
    return {"review_where": rw, "local_path": lp, "host": host}


R = lambda *names: [{"op": n[0], "project": n[1]} if isinstance(n, tuple) else {"op": n} for n in names]  # noqa: E731

# A: sahiplik, host, sürücü, hazırlık ----------------------------------------------------------
V("ops: remote_projects sahipsiz ve projesiz host satırları atlanır",
  W(own=own({"a": "default", "b": "default", "d": "default"}, {"a": "h1", "b": "h1", "c": "h1", "d": "h1"}),
    projects={"default": {"a": proj("remote"), "b": proj("local", "/x"), "c": proj("remote")}}),
  [{"op": "remote_projects"}, {"op": "remote_host", "project": "a"}, {"op": "remote_host", "project": "b"},
   {"op": "remote_host", "project": "c"}, {"op": "remote_host", "project": "d"}, {"op": "remote_host", "project": "yok"}])
V("ops: iki kimlik, her biri kendi projesini sahiplenir",
  W(own=own({"a": "default", "b": "second"}, {"a": "h1", "b": "h1"}),
    projects={"default": {"a": proj("remote"), "b": proj("local")}, "second": {"b": proj("remote"), "a": proj("off")}}),
  [{"op": "remote_projects"}, {"op": "remote_host", "project": "a"}, {"op": "remote_host", "project": "b"},
   {"op": "owner_of", "project": "a"}, {"op": "owner_of", "project": "b"}, {"op": "owner_of", "project": "zzz"}])
V("ops: proje belgesi okunamayan kimlik boş sayılır",
  W(own=own({"a": "default", "b": "second"}, {"a": "h1", "b": "h1"}), proj_err=["second"],
    projects={"default": {"a": proj("remote")}, "second": {"b": proj("remote")}}),
  [{"op": "remote_projects"}, {"op": "remote_host", "project": "b"}, {"op": "owner_of", "project": "b"}, {"op": "is_remote", "project": "b"}])
V("ops: host değeri boş olan proje uzak sayılmaz",
  W(own=own({"a": "default"}, {"a": ""}), projects={"default": {"a": proj("remote", host="")}}),
  [{"op": "remote_projects"}, {"op": "remote_host", "project": "a"}, {"op": "is_remote", "project": "a"}, {"op": "ready", "project": "a"},
   {"op": "block", "project": "a"}, {"op": "local_owned"}])
V("ops: sürücü yalnız remote kipinde ve bağlıyken",
  W(own=own({"a": "default", "b": "default", "c": "default", "d": "default", "e": "default"},
            {"a": "h1", "b": "h1", "c": "h1", "d": "h1", "e": "h1"}),
    projects={"default": {"a": proj("remote"), "b": proj("local"), "c": proj("ask"), "d": proj("off"), "e": proj("")}}),
  [{"op": "is_remote", "project": p} for p in "abcde"] + [{"op": "is_remote", "project": "yerel"}])
V("ops: sürücü bağlı değil", W(own=own({"a": "default"}, {"a": "h1"}), projects={"default": {"a": proj("remote")}}, wired=False),
  [{"op": "is_remote", "project": "a"}, {"op": "ready", "project": "a"}, {"op": "block", "project": "a"}, {"op": "remote_host", "project": "a"},
   {"op": "sweep", "at": 0}])
RDY = dict(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("remote")}})
V("ops: ready hazır", W(**RDY), [{"op": "ready", "project": "proj"}])
V("ops: ready yerel proje her zaman hazır", W(**RDY), [{"op": "ready", "project": "yerel"}])
V("ops: ready yerel kopya kipinde host yok sayılır",
  W(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("local")}}), [{"op": "ready", "project": "proj"}])
V("ops: ready host bayat",
  W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 100, "sessions": [PROJ]}}]}, **RDY), [{"op": "ready", "project": "proj"}])
V("ops: ready remote_actions kapalı", W(remote_actions=False, **RDY), [{"op": "ready", "project": "proj"}])
V("ops: ready klasör bilinmiyor", W(rows=[{"name": "baska", "running": True, "cwd": "/r/baska"}], **RDY), [{"op": "ready", "project": "proj"}])
V("ops: ready host kayıtlı değil", W(hosts=["h2"], **RDY), [{"op": "ready", "project": "proj"}])
V("ops: ready kimlik başına remote_actions",
  W(own=own({"proj": "second"}, {"proj": "h1"}), projects={"second": {"proj": proj("remote")}}, remote_actions={"default": True, "second": False}),
  [{"op": "ready", "project": "proj"}])

# kopya yolu / engel nedeni ----------------------------------------------------------------------
FS = {"copy1/.git": "dir", "plain": "dir", "wt/.git": "file"}
CP = dict(own=own({n: "default" for n in "abcdefg"}, {n: "h1" for n in "abcdefg"}),
          projects={"default": {"a": proj("local", "{ROOT}/fs/copy1"), "b": proj("local", "{ROOT}/fs/plain"), "c": proj("local", "{ROOT}/fs/yok"),
                                "d": proj("remote", "{ROOT}/fs/copy1"), "e": proj("ask", "{ROOT}/fs/copy1"), "f": proj("local", "{ROOT}/fs/wt"),
                                "g": proj("local", "")}}, fs=FS)
V("ops: kopya yolu yalnız local kipinde ve git deposuysa", W(**CP),
  [{"op": "copy_path", "name": n} for n in "abcdefg"] + [{"op": "copy_path", "name": "yok"}])
V("ops: engel nedeni her kip", W(**CP),
  [{"op": "block", "project": n} for n in "abcdefg"] + [{"op": "block", "project": "yerel"}])
V("ops: engel nedeni sahipsiz host projesi", W(own=own({}, {"x": "h1"}), projects={}), [{"op": "block", "project": "x"}, {"op": "remote_projects"}])
V("ops: engel nedeni off ve bilinmeyen kip",
  W(own=own({"a": "default", "b": "default"}, {"a": "h1", "b": "h1"}), projects={"default": {"a": proj("off"), "b": proj("zzz")}}),
  [{"op": "block", "project": "a"}, {"op": "block", "project": "b"}])
V("ops: yerel sahipli adlar", W(own=own({"loc1": "default", "loc2": "default", "a": "default", "b": "default", "c": "default", "d": "default", "e": "default"},
                                       {"a": "h1", "b": "h1", "c": "h1", "d": "h1", "e": "h1"}),
                               projects={"default": {"a": proj("local", "{ROOT}/fs/copy1"), "b": proj("remote"), "c": proj("local", "{ROOT}/fs/yok"),
                                                     "d": proj("ask"), "e": proj("off")}}, fs=FS),
  [{"op": "local_owned"}, {"op": "remote_projects"}])
V("ops: yerel sahipli adlar uzak yok", W(own=own({"z": "default", "a": "default"}, {}), projects={}), [{"op": "local_owned"}])
V("ops: yerel sahipli adlar sürücü bağlı değil", W(own=own({"b": "default"}, {"b": "h1"}), projects={"default": {"b": proj("remote")}}, wired=False),
  [{"op": "local_owned"}])

# B: sweep ---------------------------------------------------------------------------------------
SW = dict(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("remote")}})
V("sweep: yetim oturum kapatılır, aralık içinde yoklanmaz",
  W(rows=[PROJ, RVW], **SW), [{"op": "sweep", "at": 0}, {"op": "sweep", "at": 300}, {"op": "sweep", "at": 599.9}, {"op": "sweep", "at": 600}])
V("sweep: yetim yok", W(rows=[PROJ], **SW), [{"op": "sweep", "at": 0}, {"op": "sweep", "at": 700}])
V("sweep: yerel kopya kipi süpürülmez", W(rows=[PROJ, RVW], own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("local")}}),
  [{"op": "sweep", "at": 0}])
V("sweep: sürücü bağlı değil", W(rows=[PROJ, RVW], wired=False, **SW), [{"op": "sweep", "at": 0}])
V("sweep: remote_actions kapalı dokunmaz", W(rows=[PROJ, RVW], remote_actions=False, **SW), [{"op": "sweep", "at": 0}])
V("sweep: host bayat dokunmaz", W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 100, "sessions": [PROJ, RVW]}}]}, **SW), [{"op": "sweep", "at": 0}])
V("sweep: belirsiz iki yetim satır eylem yok", W(rows=[PROJ, RVW, dict(RVW)], **SW), [{"op": "sweep", "at": 0}])
V("sweep: aynı projenin işi sürerken süpürülmez",
  W(rows=[PROJ, RVW], **SW), [{"op": "active", "key": "proj|evren/glm-5.3", "mode": "evren"}, {"op": "sweep", "at": 0},
                              {"op": "inactive", "key": "proj|evren/glm-5.3"}, {"op": "sweep", "at": 1}])
V("sweep: başka projenin işi süpürmeyi engellemez",
  W(rows=[PROJ, RVW], **SW), [{"op": "active", "key": "diger|evren/glm-5.3", "mode": "evren"}, {"op": "sweep", "at": 0}])
V("sweep: tek iş kipi kilidi tutuluyken atlanır",
  W(rows=[PROJ, RVW], **SW), [{"op": "lock"}, {"op": "sweep", "at": 0}, {"op": "unlock"}, {"op": "sweep", "at": 1}])
V("sweep: iki uzak proje sıralı süpürülür",
  W(rows=[PROJ, RVW, OQ, RVWOQ], own=own({"proj": "default", "oq": "default"}, {"proj": "h1", "oq": "h1"}),
    projects={"default": {"proj": proj("remote"), "oq": proj("remote")}}),
  [{"op": "sweep", "at": 0}])
V("sweep: biri etkin işli, öteki süpürülür",
  W(rows=[PROJ, RVW, OQ, RVWOQ], own=own({"proj": "default", "oq": "default"}, {"proj": "h1", "oq": "h1"}),
    projects={"default": {"proj": proj("remote"), "oq": proj("remote")}}),
  [{"op": "active", "key": "oq|agy/g", "mode": "agy"}, {"op": "sweep", "at": 0}, {"op": "sweep", "at": 10}])
V("sweep: sahibin remote_actions kapalı, öteki kimlik açık",
  W(rows=[PROJ, RVW, OQ, RVWOQ], own=own({"proj": "default", "oq": "second"}, {"proj": "h1", "oq": "h1"}),
    projects={"default": {"proj": proj("remote")}, "second": {"oq": proj("remote")}}, remote_actions={"default": False, "second": True}),
  [{"op": "sweep", "at": 0}])

# C: ask_remote_choice -------------------------------------------------------------------------
AK = dict(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("")}})
V("ask: soru açılır", W(**AK), [{"op": "ask", "at": 0}, {"op": "ask", "at": 1}])
V("ask: soru açılır İngilizce", W(lang="en", **AK), [{"op": "ask", "at": 0}])
V("ask: bildirici yok", W(notifier=False, **AK), [{"op": "ask", "at": 0}])
V("ask: bildirici hata verir yutulur", W(notify_fail=True, **AK), [{"op": "ask", "at": 0}])
V("ask: proje kaydı güncellenemez yutulur", W(upsert_fail=True, **AK), [{"op": "ask", "at": 0}])
V("ask: soru eklenemez hata yayılır", W(add_fail=True, **AK), [{"op": "ask", "at": 0}])
V("ask: aday yok", W(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("local")}}), [{"op": "ask", "at": 0}])
V("ask: aday yok kip remote ve off",
  W(own=own({"a": "default", "b": "default"}, {"a": "h1", "b": "h1"}), projects={"default": {"a": proj("remote"), "b": proj("off")}}), [{"op": "ask", "at": 0}])
V("ask: ask kipindeki proje yeniden sorulabilir", W(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("ask")}}),
  [{"op": "ask", "at": 0}])
V("ask: son 24 saatte sorulmuş atlanır",
  W(questions={"default": [{"id": "q1", "project": "proj", "status": "answered", "created_at": NOW0 - 3600}]}, **AK), [{"op": "ask", "at": 0}])
V("ask: 24 saat sonra yeniden sorulur",
  W(questions={"default": [{"id": "q1", "project": "proj", "status": "answered", "created_at": NOW0 - 86401}]}, **AK), [{"op": "ask", "at": 0}])
V("ask: tam 24 saatte yeniden sorulur",
  W(questions={"default": [{"id": "q1", "project": "proj", "status": "answered", "created_at": NOW0 - 86400}]}, **AK), [{"op": "ask", "at": 0}])
V("ask: en yeni soru ölçülür",
  W(questions={"default": [{"id": "q1", "project": "proj", "status": "answered", "created_at": NOW0 - 999999},
                           {"id": "q2", "project": "proj", "status": "answered", "created_at": NOW0 - 100}]}, **AK), [{"op": "ask", "at": 0}])
V("ask: açık soru varken yenisi açılmaz",
  W(own=own({"proj": "default", "oq": "default"}, {"proj": "h1", "oq": "h1"}), projects={"default": {"proj": proj(""), "oq": proj("")}},
    questions={"default": [{"id": "q1", "project": "oq", "status": "open", "created_at": NOW0 - 10}]}), [{"op": "ask", "at": 0}])
V("ask: başka kimliğin açık sorusu da engeller",
  W(own=own({"proj": "default", "oq": "second"}, {"proj": "h1", "oq": "h1"}),
    projects={"default": {"proj": proj("")}, "second": {"oq": proj("remote")}},
    questions={"second": [{"id": "q1", "project": "oq", "status": "open", "created_at": NOW0 - 10}]}), [{"op": "ask", "at": 0}])
V("ask: başka kaynaklı açık soru engellemez",
  W(questions={"default": [{"id": "q1", "project": "proj", "status": "open", "created_at": NOW0 - 10, "source": "steward"}]}, **AK),
  [{"op": "ask", "at": 0}])
V("ask: iki aday sıralı, yalnız biri açılır",
  W(own=own({"zeta": "default", "alfa": "default"}, {"zeta": "h1", "alfa": "h1"}), projects={"default": {"zeta": proj(""), "alfa": proj("ask")}}),
  [{"op": "ask", "at": 0}])
V("ask: ilk aday yakın zamanda sorulmuş ikincisi sorulur",
  W(own=own({"zeta": "default", "alfa": "default"}, {"zeta": "h1", "alfa": "h1"}), projects={"default": {"zeta": proj(""), "alfa": proj("ask")}},
    questions={"default": [{"id": "q1", "project": "alfa", "status": "answered", "created_at": NOW0 - 50}]}), [{"op": "ask", "at": 0}])
V("ask: soru deposu okunamaz boş sayılır", W(q_err=["default"], **AK), [{"op": "ask", "at": 0}])
V("ask: aday sahibin kimliğine sorulur",
  W(own=own({"proj": "second"}, {"proj": "h1"}), projects={"second": {"proj": proj("")}}), [{"op": "ask", "at": 0}])
V("ask: proje host adı soru metninde Project.host'tan gelir",
  W(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("", host="uzak-sunucu")}}), [{"op": "ask", "at": 0}])
V("ask: sahipsiz uzak proje sorulmaz", W(own=own({}, {"proj": "h1"}), projects={"default": {"proj": proj("")}}), [{"op": "ask", "at": 0}])
V("ask: proje kaydı okunamaz sorulmaz", W(proj_err=["default"], **AK), [{"op": "ask", "at": 0}])

# D: HTTP kancaları ------------------------------------------------------------------------------
HK = dict(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("remote")}})
V("http: remote_denied izinli", W(**HK), [{"op": "http_denied", "project": "proj", "rhost": "h1"}])
V("http: remote_denied bilinmeyen host", W(hosts=["h2"], **HK), [{"op": "http_denied", "project": "proj", "rhost": "h1"}])
V("http: remote_denied remote_actions kapalı", W(remote_actions=False, **HK), [{"op": "http_denied", "project": "proj", "rhost": "h1"}])
V("http: remote_denied host bayat", W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 100, "sessions": [PROJ]}}]}, **HK),
  [{"op": "http_denied", "project": "proj", "rhost": "h1"}, {"op": "http_denied", "project": "proj", "rhost": "h1"}])
V("http: remote_denied sahip kimliğin ayarı",
  W(own=own({"proj": "second"}, {"proj": "h1"}), projects={"second": {"proj": proj("remote")}}, remote_actions={"default": True, "second": False}),
  [{"op": "http_denied", "project": "proj", "rhost": "h1"}])
V("http: remote_denied sahipsiz proje default sayılır", W(own=own({}, {"proj": "h1"}), remote_actions={"default": False, "*": True}),
  [{"op": "http_denied", "project": "proj", "rhost": "h1"}])
V("http: remote_denied geri çekilmede insan yine geçer", W(backing_off={"h1": 600}, **HK), [{"op": "http_denied", "project": "proj", "rhost": "h1"}])

FND = {
    "f1": {"project": "proj", "state": "new", "severity": "P2", "title": "Başlık bir", "where": "a.py:3", "body": "Gövde bir.", "ref": "R-1",
           "review_file": "{ROOT}/state/steward/reviews/proj/evren/glm-5.3/default/20261211144000/20261211144000.md"},
    "f2": {"project": "proj", "state": "new", "severity": "P3", "title": "İkinci bulgu", "where": "b.py", "body": "İkinci gövde ğüşiöç.", "ref": "R-2",
           "review_file": "{ROOT}/state/steward/reviews/proj/evren/glm-5.3/default/20261211144000/20261211144000.md"},
}
CH = lambda *by: {"/api/term/chat": [{"by_time": [{"from": t, "resp": ok({"ok": True, "supported": True, "assistant": a})} for t, a in by]}]}  # noqa: E731
VERD = "Bakıyorum.\nSTEWARD-REVIEW-VERDICT: f1 verified kodda var\nSTEWARD-REVIEW-VERDICT: f2 refuted koda aykırı\n"
VW = W(get=dict({"/api/status": [{"resp": ok({"sessions": [LIVE]})}]}, **CH((0, VERD))), findings=FND, **HK)
V("http: remote_verify çalışan oturuma sorar", VW, [{"op": "http_verify", "project": "proj", "rhost": "h1", "ids": ["f1", "f2"]}])
V("http: remote_verify tek bulgu", VW, [{"op": "http_verify", "project": "proj", "rhost": "h1", "ids": ["f2"]}])
V("http: remote_verify İngilizce", dict(VW, lang="en"), [{"op": "http_verify", "project": "proj", "rhost": "h1", "ids": ["f1", "f2"]}])
V("http: remote_verify oturum meşgul",
  W(get={"/api/status": [{"resp": ok({"sessions": [dict(LIVE, busy=True)]})}]}, findings=FND, **HK),
  [{"op": "http_verify", "project": "proj", "rhost": "h1", "ids": ["f1"]}])
V("http: remote_verify ardışık ikinci çağrı da çalışır", VW,
  [{"op": "http_verify", "project": "proj", "rhost": "h1", "ids": ["f1"]}, {"op": "http_verify", "project": "proj", "rhost": "h1", "ids": ["f2"]}])
V("http: remote_verify bulgu yok", dict(VW), [{"op": "http_verify", "project": "proj", "rhost": "h1", "ids": []}])

# E: RemoteRuns taraması (belirtim) ------------------------------------------------------------------
V("open_remote: çalışan rvw oturumu açık sayılır", W(rows=[PROJ, RVW], **SW), [{"op": "open_remote"}])
V("open_remote: oturum yok", W(rows=[PROJ], **SW), [{"op": "open_remote"}])
V("open_remote: bayat host sayılmaz", W(status={"h1": [{"from": 0, "doc": {"ok": True, "age": 100, "sessions": [PROJ, RVW]}}]}, **SW), [{"op": "open_remote"}])
V("open_remote: kapalı rvw satırı sayılmaz", W(rows=[PROJ, dict(RVW, running=False)], **SW), [{"op": "open_remote"}])
V("open_remote: belirsiz iki satır tek ad", W(rows=[PROJ, RVW, dict(RVW)], **SW), [{"op": "open_remote"}])
V("open_remote: iki proje sıralı", W(rows=[PROJ, RVW, OQ, RVWOQ], own=own({"proj": "default", "oq": "default"}, {"proj": "h1", "oq": "h1"})),
  [{"op": "open_remote"}])
V("open_remote: remote kipi şart değil", W(rows=[PROJ, RVW], own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("local")}}),
  [{"op": "open_remote"}])
V("open_remote: uzun proje adı 48 karakter", W(rows=[{"name": ("rvw_" + "p" * 60)[:48], "running": True, "cwd": "/r/p"}],
                                              own=own({}, {"p" * 60: "h1"})), [{"op": "open_remote"}])

# F: export (uzak kol) --------------------------------------------------------------------------
RV = "{ROOT}/state/steward/reviews/proj/evren/glm-5.3/default/20261211144000/20261211144000.md"


def F(state="approved", sev="P2", title="Başlık", where="a.py:3", body="Gövde.", ref="R-1", proj_="proj", **kw):
    return dict({"project": proj_, "state": state, "severity": sev, "title": title, "where": where, "body": body, "ref": ref, "review_file": RV}, **kw)


EXW = dict(own=own({"proj": "default"}, {"proj": "h1"}), projects={"default": {"proj": proj("remote")}}, remote_ref=[["proj", "/r/proj"]],
           files={"/r/proj/TODO.md": "# TODO\n\n- eski\n", "/r/proj/TOBEDECIDED.md": "# TBD\n"})
EX = lambda **k: dict(dict(op="export", project="proj", fname="TODO.md", at=0), **k)  # noqa: E731
FA = {"fa": F(title="Birinci", ref="R-1"), "fb": F(sev="P3", title="İkinci", where="b.py", ref="R-2"), "fc": F(state="new", title="Yeni", ref="R-3"),
      "fd": F(proj_="diger", title="Başka proje", ref="R-4"), "fe": F(state="unclear", title="Karar gerekir tercih", ref="R-5")}
V("export: onaylı bulgular uzak dosyaya eklenir", W(findings=FA, **EXW), [EX(), EX()])
V("export: onaylı bulgu yok", W(findings={"fc": F(state="new")}, **EXW), [EX()])
V("export: tbd türü unclear", W(findings=FA, **EXW), [EX(fname="TOBEDECIDED.md", states=["unclear"])])
V("export: durum notu eklenir", W(findings=FA, **EXW), [EX(note="RTODO: gözden geçir")])
V("export: kayıtta not varsa birleşir", W(findings={"fa": F(note="eski not")}, **EXW), [EX(note="yeni not")])
V("export: yalnız karar bulguları", W(findings={"fa": F(title="Birinci"), "fb": F(title="Tercih gerekiyor", ref="R-2")}, **EXW), [EX(only="decision")])
V("export: yalnız karar olmayanlar", W(findings={"fa": F(title="Birinci"), "fb": F(title="Tercih gerekiyor", ref="R-2")}, **EXW), [EX(only="plain")])
V("export: dosyada zaten olan exported sayılır",
  W(findings={"fa": F(title="Birinci"), "fb": F(title="İkinci", ref="R-2")}, **dict(EXW, files={"/r/proj/TODO.md": "# TODO\n- [ ] (review fa) [P2] a.py:3: Birinci (kaynak: x)\n"})),
  [EX()])
V("export: dosya yoksa oluşturulur", W(findings=FA, **dict(EXW, files={})), [EX()])
V("export: tbd dosyası yoksa oluşturulmaz", W(findings=FA, **dict(EXW, files={"/r/proj/TODO.md": "x\n"})), [EX(fname="TOBEDECIDED.md", states=["unclear"])])
V("export: uzak yazma hatası bulguyu dışa aktarılmış yapmaz",
  W(findings=FA, post={"/api/files/write": [{"resp": ok({"ok": False, "error": "izin yok"})}]}, **EXW), [EX()])
V("export: hazır değil", W(findings=FA, remote_actions=False, **EXW), [EX()])
V("export: sürücü bağlı değil", W(findings=FA, wired=False, **EXW), [EX()])
V("export: host adı boş", W(findings=FA, **dict(EXW, own=own({"proj": "default"}, {"proj": ""}))), [EX()])
V("export: uzak klasör bilinmiyor", W(findings=FA, **dict(EXW, remote_ref=[["", ""]])), [EX()])
V("export: geçersiz proje adı", W(findings=FA, **EXW), [dict(EX(), project=p) for p in ("", "  ", "Büyük", "a b", "x" * 49)])
V("export: geçersiz dosya adı", W(findings=FA, **EXW), [dict(EX(), fname=f) for f in ("", "a/b", "..", "a..b", "x\u0000y")])
V("export: yerel proje yerel kola bırakılır", W(findings=FA, **EXW), [dict(EX(), project="yerel")])
V("export: boşluklu proje adı kırpılır", W(findings=FA, **EXW), [dict(EX(), project="  proj ")])
SEN = {"fa": F(title="parola sızıyor password=hunter2hunter2xx", ref="R-1"), "fb": F(title="Düz bulgu", ref="R-2"),
       "fc": F(title="api_key sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUV sızıyor", where="c.py:3", ref="R-3")}
V("export: hassas bulgu elle yazılır, değer maskelenir", W(findings=SEN, **EXW), [EX(by="owner")])
V("export: hassas bulgu otomatikte atlanır", W(findings=SEN, **EXW), [EX(by="auto")])
V("export: yalnız hassas bulgular otomatikte atlanınca bulgu yok", W(findings={"fa": SEN["fa"]}, **EXW), [EX(by="auto")])
V("export: otomatikte gizli desenli gövde çıkarılır", W(findings={"fa": F(title="Düz", body="token: ghp_abcdefghijklmnopqrstuvwxyz0123456789 var")}, **EXW),
  [EX(by="auto")])
V("export: elle yazımda gövde maskelenir (otomatik değil)", W(findings={"fa": F(title="Düz", body="token: ghp_abcdefghijklmnopqrstuvwxyz0123456789 var")}, **EXW),
  [EX(by="owner")])
V("export: exported_by yazılır", W(findings=FA, **EXW), [EX(by="auto")])
STALE = {"fa": F(title="`eskiad` işlevi yanlış", where="m.py:3", ref="R-1"), "fb": F(title="`yeniad` işlevi", where="m.py:9", ref="R-2"),
         "fc": F(title="`yokdosya` eksik", where="gone.py:1", ref="R-3"), "fd": F(title="Alıntısız başlık", where="m.py", ref="R-4")}
V("export: eskimiş bulgu reddedilir, taze olan yazılır",
  W(findings=STALE, **dict(EXW, files=dict(EXW["files"], **{"/r/proj/m.py": "def yeniad(): pass\n"}))), [EX()])
V("export: hepsi eskimiş", W(findings={"fa": STALE["fa"]}, **dict(EXW, files=dict(EXW["files"], **{"/r/proj/m.py": "x = 1\n"}))), [EX()])
V("export: eskimiş denetimi okuma hatasında karar vermez",
  W(findings={"fa": STALE["fa"], "fc": STALE["fc"]}, **EXW), [EX()])
V("export: mutlak ya da .. yollu where eskimiş denetimine girmez",
  W(findings={"fa": F(title="`ad` x", where="/etc/passwd:1"), "fb": F(title="`ad` y", where="../x.py:1", ref="R-2")}, **EXW), [EX()])
V("export: doğrulama sonucu verdict_state'e alınır",
  W(findings={"fa": F(state="approved", verdict_state="verified"), "fb": F(state="approved", ref="R-2")}, **EXW), [EX()])
V("export: İngilizce bildirim", W(findings=FA, lang="en", **EXW), [EX()])
V("export: oturum meşgul bildirim yok", W(findings=FA, rows=[dict(PROJ, busy=True)], **EXW), [EX()])
V("export: uzak çakışma yeniden denenir",
  W(findings=FA, **dict(EXW, get={"/api/files/read": [{"match": {"path": "/r/proj/TODO.md"},
                                                         "seq": [ok({"ok": True, "text": "a\n"}), ok({"ok": True, "text": "b\n"}), ok({"ok": True, "text": "b\n"}),
                                                                 ok({"ok": True, "text": "b\n"}), ok({"ok": True, "text": "c\n"})]}]})), [EX()])
V("export: başka kimlik yolu", W(findings=FA, **EXW), [dict(EX(), sid="default", states=["approved", "unclear"])])
RJ = lambda *ids: {"path": "{ROOT}/state/steward/findings.json", "ids": list(ids)}  # noqa: E731
V("export: arada reddedilen yazılmaz", W(findings=FA, reject_on_read=RJ("fa"), **EXW), [EX()])
V("export: arada hepsi reddedilirse bulgu yok", W(findings=FA, reject_on_read=RJ("fa", "fb"), **EXW), [EX()])
V("export: iki durum birlikte", W(findings=FA, **EXW), [EX(states=["approved", "unclear"])])

# ── çalıştır ─────────────────────────────────────────────────────────────────────────────────────

VEC = []
for d in S:
    try:
        res = run(d["spec"])
    except Exception as e:      # noqa: BLE001
        import traceback
        traceback.print_exc()
        raise SystemExit(f"{d['name']}: {type(e).__name__}: {e}")
    VEC.append({"name": d["name"], "in": d["spec"], "py": res})
assert len({v["name"] for v in VEC}) == len(VEC), "yinelenen ad"
out = {"now": NOW0, "mono": MONO0, "vectors": VEC}
path = os.path.join(env.CRATE, "fixtures", "remote_ops.json")
text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        print("fixtures/remote_ops.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
print(len(VEC), "uzak işletim vektörü", sum(len(v["in"]["ops"]) for v in VEC), "işlem")
