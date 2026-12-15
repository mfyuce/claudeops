#!/usr/bin/env python3
"""D8 kehaneti (docs/rs-c9.md): HTTP yüzeyi. GERÇEK `web_steward.http_get` / `http_post` dağıtımı (`http_review_state|live|runs|chat|run|
cancel|verify|pool`, `_human_only`, `_reviewer_cfg`, `_ctx_for`) ve `web_review.review_state|read_live|read_chat|io_to_messages|review_runs|
_pid_tree|manual_run|cancel_action|pool_action|verify_candidates|cancel_all|anthropic_budget_block|review_backlog|prepare_project|
current_targets|_slot_rows|_slots_for|_evren_quota_view|_copilot_quota_view|remote_block_reason`.
YAMALI (çağrı günlüğüne): `start_job`, `cancel_key`, `self_verify`, `remote_verify`, `_remote_denied`, `remote_ready`, `manual_export_needed`,
`_ext_status`, `remote_where_rows`, model listeleri, `usage_state.provider`, sahiplik, `evren_scale.fetch_quota`, `settings` (steward_ids/config).
Bellek durumu (`_JOBS`, `_ACTIVE`) vektöre göre ENJEKTE edilir. Git: GERÇEK geçici depolar (+ BARE yerel uzaklar, file://); `gh`/`glab` YOK; ağ
ENGELLİ; gerçek CLI/model ÇALIŞMAZ; proje deposuna git yazımı YOK. Python DEĞİŞMEZ. Çıktı `fixtures/http.json`.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/http_golden.py [--check]` (TZ=UTC)."""
import json, os, re, shutil, site, subprocess, sys, time
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
TMP = env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
CHECK = "--check" in sys.argv
D = TMP
BIN = os.path.join(D, "bin")
KEEP = {"CLAUDEOPS_DIR", "HOME", "CLAUDEOPS_EXTENSIONS", "CLAUDEOPS_DIAG_LOG", "TMUX_TMPDIR", "TZ"}
GIT_ENV = {
    "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0", "GIT_ALLOW_PROTOCOL": "file",
    "GIT_AUTHOR_NAME": "Parite", "GIT_AUTHOR_EMAIL": "parite@example.invalid", "GIT_COMMITTER_NAME": "Parite",
    "GIT_COMMITTER_EMAIL": "parite@example.invalid", "GIT_AUTHOR_DATE": "2026-12-14T12:00:00 +0000",
    "GIT_COMMITTER_DATE": "2026-12-14T12:00:00 +0000", "GIT_CEILING_DIRECTORIES": os.path.dirname(D),
}
for k in list(os.environ):
    if k not in KEEP:
        del os.environ[k]
os.environ.update(PATH=BIN, LANG="C.UTF-8", **GIT_ENV)
REAL_GIT = shutil.which("git", path="/usr/bin:/bin:/usr/local/bin")
assert REAL_GIT, "git yok"
import socket  # noqa: E402


class _NoNet(socket.socket):
    def connect(self, *a, **k):
        raise OSError("ağ engelli (parite)")

    connect_ex = connect


socket.socket = _NoNet
from claudeops import evren_scale as es  # noqa: E402
from claudeops import review as rv  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import usage_state  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

NOW = 1797000000.5
DAY = 86400.0
STATE = os.path.join(D, "state")
RX_ROOT = re.compile(r"[A-Za-z0-9_/.\-]*cops-parity-[A-Za-z0-9_]{8}")
CFG_KEYS = ["enabled", "sid", "drain", "lang", "role", "review_min_gap_minutes", "review_window_hours", "review_backlog_max",
            "review_anthropic_projects", "review_anthropic_budget_usd", "review_copilot_stop_pct", "review_verify_provider",
            "review_verify_model", "review_verify_mode", "review_auto_verify", "review_slots", "review_evren_autoscale",
            "review_agy_models", "review_evren_models", "review_claude_models", "review_codex_models", "review_copilot_models",
            "review_anthropic_models", "review_excluded", "review_claude_auth", "review_claude_effort", "review_codex_effort",
            "review_copilot_effort", "review_timeout_minutes", "review_max_context_kib", "review_max_read_kib",
            "review_max_tool_calls", "review_evren_script", "review_auto_approve", "review_auto_export"]
SIDS = ["default", "rev", "rvw", "other"]


def rroot(sid):
    return os.path.join(STATE, "steward") if sid == "default" else os.path.join(STATE, "steward", "stewards", sid)


def norm(x):
    if isinstance(x, str):
        return RX_ROOT.sub("@ROOT@", x.replace(D, "@ROOT@"))
    if isinstance(x, list):
        return [norm(i) for i in x]
    if isinstance(x, dict):
        return {norm(k): norm(v) for k, v in x.items()}
    return x


def sub(x, heads=None):
    if isinstance(x, str):
        x = x.replace("@ROOT@", D).replace("@RV@", rroot("rev")).replace("@RW@", rroot("rvw"))
        for n, h in (heads or {}).items():
            x = x.replace(f"@HEAD:{n}@", h)
        return x
    if isinstance(x, list):
        return [sub(i, heads) for i in x]
    if isinstance(x, dict):
        return {sub(k, heads): sub(v, heads) for k, v in x.items()}
    return x


def jsonable(x):
    return json.loads(json.dumps(x, ensure_ascii=False, default=lambda o: list(o) if isinstance(o, (set, tuple, frozenset)) else str(o)))


def wfile(path, text, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(text.encode("utf-8") if isinstance(text, str) else text)
        f.flush()
        os.fsync(f.fileno())
    if mode is not None:
        os.chmod(path, mode)


def git(*a, cwd=None):
    r = subprocess.run([REAL_GIT, *a], cwd=cwd, env=dict(os.environ), capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(f"git {a}: {r.stderr}")
    return r.stdout.strip()


CUR = {}
H = []
EV = []
CLOCK = [NOW]
CWDS = {}
V = []
NCHECK = [0]


SCHEMA = {}


def reset_store():
    from claudeops import store as cstore
    with cstore._DEFAULT_LOCK:
        if cstore._DEFAULT is not None:
            try:
                cstore._DEFAULT.close()
            except Exception:       # noqa: BLE001
                pass
            cstore._DEFAULT = None


def db_rows():
    import sqlite3
    path = os.path.join(STATE, "claudeops.db")
    if not os.path.exists(path):
        return None
    c = sqlite3.connect("file:%s?mode=ro" % path, uri=True)
    try:
        out = {}
        for name, body in c.execute("SELECT name, body FROM docs ORDER BY name"):
            try:
                out[norm(name)] = norm(json.loads(body))
            except ValueError:
                out[norm(name)] = body
        return out
    finally:
        c.close()


def export_schema():
    import sqlite3
    c = sqlite3.connect(os.path.join(STATE, "claudeops.db"))
    try:
        SCHEMA["user_version"] = c.execute("PRAGMA user_version").fetchone()[0]
        SCHEMA["sql"] = [r[0] for r in c.execute("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid")]
    finally:
        c.close()


def wipe():
    reset_store()
    for n in os.listdir(D):
        p = os.path.join(D, n)
        if n in ("tmux",):
            continue
        shutil.rmtree(p) if os.path.isdir(p) and not os.path.islink(p) else os.remove(p)
    os.makedirs(os.path.join(D, "home"))
    os.makedirs(BIN)
    wfile(os.path.join(BIN, "git"), '#!/bin/sh\nexec %s "$@"\n' % REAL_GIT, 0o755)
    wr._JOBS.clear()
    wr._ACTIVE.clear()
    wr._SWEEPING.clear()
    wr._RECOVERED.clear()
    wr._BACKLOG_CACHE.clear()
    wr._COPY_FAIL.clear()
    es.reset_for_tests()
    with wr._SELF_VERIFY_LOCK:
        wr._SELF_VERIFY.clear()
        wr._SELF_VERIFY_RESERVED.clear()


def build_proj(name, spec):
    path = os.path.join(D, "proj", name)
    CWDS[name] = path
    if spec is None:
        return
    os.makedirs(path)
    for fn, key in (("TODO.md", "todo"), ("RTODO.md", "rtodo")):
        if spec.get(key) is not None:
            wfile(os.path.join(path, fn), spec[key])
    if spec.get("bare"):
        bare = os.path.join(D, "bare", name + ".git")
        seed = os.path.join(D, "seed", name)
        os.makedirs(os.path.dirname(bare), exist_ok=True)
        git("init", "-q", "--bare", "-b", "main", bare)
        os.makedirs(seed)
        git("init", "-q", "-b", "main", seed)
        wfile(os.path.join(seed, "README"), "a\n")
        git("add", "-A", cwd=seed)
        git("commit", "-q", "-m", "ilk", cwd=seed)
        git("remote", "add", "origin", bare, cwd=seed)
        git("push", "-q", "origin", "main", cwd=seed)
        shutil.rmtree(path)
        git("clone", "-q", bare, path)
        for fn, key in (("TODO.md", "todo"), ("RTODO.md", "rtodo")):
            if spec.get(key) is not None:
                wfile(os.path.join(path, fn), spec[key])
        if spec.get("ahead"):
            wfile(os.path.join(seed, "yeni"), "b\n")
            git("add", "-A", cwd=seed)
            git("commit", "-q", "-m", "ikinci", cwd=seed)
            git("push", "-q", "origin", "main", cwd=seed)
        if spec.get("diverge"):
            wfile(os.path.join(seed, "uzak"), "u\n")
            git("add", "-A", cwd=seed)
            git("commit", "-q", "-m", "uzak", cwd=seed)
            git("push", "-q", "origin", "main", cwd=seed)
            wfile(os.path.join(path, "yerel"), "y\n")
            git("add", "yerel", cwd=path)
            git("commit", "-q", "-m", "yerel", cwd=path)
    elif spec.get("git"):
        git("init", "-q", "-b", "main", path)
        wfile(os.path.join(path, "README"), "a\n")
        git("add", "README", cwd=path)
        git("commit", "-q", "-m", "ilk", cwd=path)
    if spec.get("dirty"):
        wfile(os.path.join(path, "kirli.txt"), "x\n")


def write_docs(d, heads):
    for sid, setup in d["docs"].items():
        root = rroot(sid)
        os.makedirs(root, exist_ok=True)
        for key, fn in (("pool", "review_pool.json"), ("hist", "review_history.json"), ("findings", "findings.json")):
            if setup.get(key) is not None:
                wfile(os.path.join(root, fn), json.dumps(sub(setup[key], heads), ensure_ascii=False))
            if setup.get("raw_" + key) is not None:
                wfile(os.path.join(root, fn), setup["raw_" + key])
    for path, text in (d["files"] or {}).items():
        wfile(sub(path), sub(text) if isinstance(text, str) else text)


def mk_cfg(sid, over):
    cfg = sw.Config()
    cfg.sid = sid
    cfg.role = "reviewer"
    cfg.enabled = True
    cfg.review_evren_autoscale = "off"
    cfg.review_min_gap_minutes = 0
    for k, v in over.items():
        setattr(cfg, k, v)
    return cfg


# ───────────────────────── yamalı kancalar ──────────────────────────────────────────────────────────────────

def _scripted(name, default):
    v = CUR.get(name, default)
    if isinstance(v, dict) and "raise" in v:
        raise RuntimeError(v["raise"])
    return v


def p_start_job(paths, cfg, project, target, cwd, manual=False):
    H.append(["start", project, target.key, cwd, bool(manual)])
    s = CUR["start"]
    r = s.get(f"{project}|{target.key}", s.get("*", {"ok": True, "key": f"{project}|{target.key}", "file": "@ROOT@/f.md"}))
    r = dict(r)
    if r.get("ok"):
        r["thread"] = None
        r["argv"] = ["x"]
    return r


def p_cancel_key(key):
    H.append(["cancel_key", key])
    return CUR["cancel"].get(key, True)


def p_self_verify(cfg, project, rows):
    H.append(["self_verify", project, jsonable(rows)])
    return dict(CUR["selfv"])


def p_remote_verify(cfg, project, rhost, rows):
    H.append(["remote_verify", project, rhost, jsonable(rows)])
    return dict(CUR["rverify"])


def p_remote_denied(project, actor, action, owner, host, rhost, x):
    H.append(["remote_denied", project, rhost])
    return CUR["rdenied"]


def p_remote_ready(project, idx=None):
    H.append(["remote_ready", project])
    return tuple(CUR["remote_ready"].get(project, [True, ""]))


def p_models():
    return list(CUR["agy"]), list(CUR["evren"])


def p_usage(name, now=None, stale_after=None):
    v = CUR["usage"].get(name)
    if isinstance(v, dict) and "raise" in v:
        raise RuntimeError(v["raise"])
    return v


def owners_map():
    return {n: "default" for n in list(CUR["remote"]) + list(CUR["owned"]) + list(CUR["owners"])}


def p_ownership():
    return {"owners": owners_map(), "hosts": {n: r["host"] for n, r in CUR["remote"].items()}}


def p_remote_projects(idx=None):
    from types import SimpleNamespace
    return {n: ("default", SimpleNamespace(review_where=r["where"], local_path=r.get("local", ""), host=r["host"])) for n, r in CUR["remote"].items()}


def logev(event, *, paths=None, **data):
    sid = sw._pp(paths).sid if paths is not None else "default"
    EV.append([event, sid, jsonable(data)])


def p_fetch_quota(key, *a, **k):
    return CUR["quota"]


def cfg_for(sid):
    return CUR["cfgs"].get(sid) or sw.Config()


def patches():
    reviewers = frozenset(s for s, c in CUR["cfgs"].items() if c.role == "reviewer")
    return [
        mock.patch.object(sw, "log_event", logev),
        mock.patch.object(sw, "reviewer_ids", lambda: reviewers),
        mock.patch.object(ws, "steward_ids", lambda: list(CUR["sids"])),
        mock.patch.object(ws, "steward_config", cfg_for),
        mock.patch.object(wr, "start_job", p_start_job), mock.patch.object(wr, "cancel_key", p_cancel_key),
        mock.patch.object(wr, "self_verify", p_self_verify), mock.patch.object(wr, "remote_verify", p_remote_verify),
        mock.patch.object(ws, "_remote_denied", p_remote_denied),
        mock.patch.object(wr, "remote_ready", p_remote_ready), mock.patch.object(wr, "available_models", p_models),
        mock.patch.object(rv, "claude_catalog", lambda: dict(CUR["catalog"])),
        mock.patch.object(rv, "LENSES", tuple(["dry"] + list(CUR["lenses"]))),
        mock.patch.object(wr, "_ext_status", lambda: CUR["ext"]),
        mock.patch.object(wr, "remote_where_rows", lambda: CUR["where_rows"]),
        mock.patch.object(wr, "manual_export_needed", lambda cfg: list(CUR["export_needed"])),
        mock.patch.object(usage_state, "provider", p_usage),
        mock.patch.object(wr, "ownership", p_ownership), mock.patch.object(wr, "remote_projects", p_remote_projects),
        mock.patch.object(ws, "_ownership_index", p_ownership),
        mock.patch.object(wr, "_REMOTE_FN", object() if CUR["remote_fn"] else None),
        mock.patch.object(es, "fetch_quota", p_fetch_quota),
        mock.patch.object(time, "time", lambda: CLOCK[0]),
    ]


def claude_open(spec):
    r = False
    for part in str(spec or "").strip().lower().split(","):
        k, sep, v = part.partition("=")
        if sep and k.strip() == "claude" and v.strip().isdigit():
            r = int(v.strip()) > 0
    return r


def read_doc(p):
    try:
        return json.load(open(p, encoding="utf-8"))
    except (OSError, ValueError):
        return None


def run_step(st, heads):
    kind, path = st["call"], st["path"]
    qs = {k: [v] for k, v in sub(st.get("qs", {}), heads).items()}
    data = sub(st.get("data", {}), heads)
    if kind == "get":
        return ws.http_get(path, qs)
    return ws.http_post(path, data, qs)


def run_vec(name, kw):
    d = dict(cfg={}, docs={}, files=None, owned=[], projects={}, remote={}, remote_ready={}, remote_fn=True, jobs=[], active={}, owners=[],
             agy=[], evren=[], catalog={}, usage={}, start={}, cancel={}, selfv={"ok": True, "project": "a", "session": "self", "findings": ["f1"]},
             rverify={"ok": True, "project": "a", "session": "remote", "findings": ["f1"]}, rdenied=None, quota=None, ext={},
             lenses=[], where_rows=[], export_needed=[], reviewers={"rev": {}}, sids=["default", "rev", "rvw", "other"],
             nodocs=False, backend="files", steps=[])
    assert not set(kw) - set(d), (name, set(kw) - set(d))
    d.update(kw)
    d["docs"] = dict(d["docs"])
    for sid in d["reviewers"]:
        d["docs"].setdefault(sid, {})
    wipe()
    CWDS.clear()
    wr.set_cwd_resolver(lambda n: CWDS.get(n, ""))
    projects = dict(d["projects"])
    for n in d["owned"]:
        projects.setdefault(n, {})
    for n, s in projects.items():
        build_proj(n, s)
    heads = {n: git("rev-parse", "HEAD", cwd=os.path.join(D, "proj", n)) for n, s in projects.items() if s and (s.get("git") or s.get("bare"))}
    write_docs(d, heads)
    cfgs = {sid: mk_cfg(sid, sub(over, heads)) for sid, over in d["reviewers"].items()}
    cfgs["other"] = sw.Config()
    for jk in d["jobs"]:
        j = wr._Job(jk["key"])
        j.sid = jk.get("sid", "rev")
        j.manual = bool(jk.get("manual"))
        wr._JOBS[jk["key"]] = j
    for k, (m, i) in d["active"].items():
        wr._ACTIVE[k] = (m, i)
    CUR.clear()
    CUR.update({k: sub(v, heads) for k, v in d.items() if k not in ("steps", "cfg", "docs", "reviewers", "files", "nodocs", "backend")})
    CUR["cfgs"] = cfgs
    if d["backend"] != "files":
        os.environ["CLAUDEOPS_STORE_BACKEND"] = d["backend"]
    else:
        os.environ.pop("CLAUDEOPS_STORE_BACKEND", None)
    steps_out = []
    ps = patches()
    for pt in ps:
        pt.start()
    try:
        for st in d["steps"]:
            st = dict(st)
            if st.get("cfg"):
                for sid, over in st["cfg"].items():
                    for k, v in sub(over, heads).items():
                        setattr(cfgs[sid], k, v)
            if st.get("set"):
                CUR.update(sub(st["set"], heads))
            if st.get("write"):
                for p, t in st["write"].items():
                    wfile(sub(p, heads), t)
            CLOCK[0] = st.get("now", NOW)
            H.clear()
            EV.clear()
            ret, err = None, None
            if not st.get("passthrough"):
                try:
                    ret = run_step(st, heads)
                except Exception as e:      # noqa: BLE001
                    ret, err = None, type(e).__name__
            docs = {}
            for sid in ([] if d["nodocs"] else d["reviewers"]):
                root = rroot(sid)
                docs[sid] = {"pool": read_doc(os.path.join(root, "review_pool.json")), "hist": read_doc(os.path.join(root, "review_history.json")),
                             "findings": read_doc(os.path.join(root, "findings.json"))}
            dd = None
            if isinstance(ret, dict) and st["path"].endswith("review/state") and ret.get("slots") and (ret["slots"].get("claude") or {}).get("slots") \
                    and not claude_open(cfgs["rev"].review_slots if "rev" in cfgs else ""):
                dd = [[["ret", "slots", "claude", "slots"], 0]]       # Karar 1: açık `claude=N` (N>0) yoksa 0 yuva
            dbr = db_rows() if d["backend"] != "files" else None
            if dbr is not None and not SCHEMA:
                export_schema()
            steps_out.append({"dbrows": dbr, "deliberate_diff": dd, "ret": norm(jsonable(ret)), "raise": err, "hooks": norm(jsonable(list(H))), "events": norm(jsonable(list(EV))),
                              "docs": norm(docs), "cfgs": {sid: {k: getattr(c, k) for k in CFG_KEYS} for sid, c in cfgs.items() if sid in d["reviewers"]}})
            NCHECK[0] += 1
    finally:
        for pt in reversed(ps):
            pt.stop()
        os.environ.pop("CLAUDEOPS_STORE_BACKEND", None)
    V.append({"name": name, "in": {k: v for k, v in d.items()}, "py": {"steps": steps_out}})


# ───────────────────────── vektör tanımları ─────────────────────────────────────────────────────────────────

DEFS = []


def T(name, **kw):
    DEFS.append((name, kw))


def pair(proj, tkey, status="done", fin=None, start=None, **kw):
    r = {"status": status, "started_at": NOW - 5000 if start is None else start, "finished_at": NOW - 4000 if fin is None else fin}
    r.update(kw)
    return f"{proj}|{tkey}", r


def HS(*pairs, blocks=None, runs=None):
    h = {"version": 1, "pairs": dict(pairs), "runs": runs or []}
    if blocks is not None:
        h["blocks"] = blocks
    return h


def PE(enabled=True, source="auto", removed=None, **kw):
    e = {"enabled": enabled, "source": source, "added_at": 1.0, "removed_at": removed}
    e.update(kw)
    return e


def PL(**ents):
    return {"projects": ents}


EV2 = ["glm-5.3", "gemma-4-31b"]
AGY2 = ["gemini-3-pro-high", "gemini-3-flash"]
P = "/api/steward/review/"


def TB(name, base, __dict=None, **kw):
    d = dict(base)
    d.update(__dict or {})
    d.update(kw)
    DEFS.append((name, d))


def G(path, qs=None, **kw):
    return dict({"call": "get", "path": P + path, "qs": dict({"steward": "rev"}, **(qs or {}))}, **kw)


def Q(path, data=None, qs=None, **kw):
    return dict({"call": "post", "path": P + path, "data": data or {}, "qs": dict({"steward": "rev"}, **(qs or {}))}, **kw)


def RV(**docs):
    return {"rev": docs}


F1 = {"project": "a", "state": "new", "severity": "P2", "review_file": "a/x.md", "ref": "R-1", "title": "t1"}
FIND = {"f1": dict(F1), "f2": dict(F1, severity="P1", ref="R-2"), "f3": dict(F1, state="verify_sent", ref="R-3"),
        "f4": dict(F1, state="unclear", ref="R-4", severity="P3"), "f5": dict(F1, state="verified"), "f6": dict(F1, project="b"),
        "f7": 5, "f8": dict(F1, severity=None, review_file=None, ref=None)}
IO1 = "\n".join(json.dumps(e) for e in [
    {"role": "user", "kind": "prompt", "text": "merhaba"}, {"role": "assistant", "kind": "delta", "text": "ab"},
    {"role": "assistant", "kind": "delta", "text": "cd"}, {"role": "tool", "kind": "call", "text": "ls"},
    {"role": "assistant", "kind": "result", "text": "ignored"}, {"role": "assistant", "kind": "reasoning", "text": "düşün"},
    {"role": "x", "kind": "k", "text": "odd"}, {"kind": "n", "text": "rolesiz"}, {"role": "user", "kind": "p", "text": ""}]) + "\n"
EVR = json.dumps({"answer": "cevap metni", "usage": {"a": 1}})


def REV(proj="a", mode="evren", model="glm-5.3", ts="20261201120000", eff="medium"):
    return f"@RV@/reviews/{proj}/{mode}/{model}/{eff}/{ts}/{ts}"


# ── GET review/state ──
T("state bos havuz hedef yok", steps=[G("state")])
T("state hedefler ve havuz", agy=AGY2, evren=EV2, docs=RV(pool=PL(a=PE(), b=PE(False, "manual"), c=PE(True, "manual", NOW - 10, focus=True), d=PE(True, focus=True)),
  hist=HS(pair("a", "evren/glm-5.3"), pair("a", "evren/gemma-4-31b", fin=NOW - 40 * DAY, start=NOW - 40 * DAY), pair("d", "agy/gemini-3-flash", status="running", fin=None))),
  steps=[G("state")])
T("state tamam proje", evren=["glm-5.3"], docs=RV(pool=PL(a=PE()), hist=HS(pair("a", "evren/glm-5.3"))), steps=[G("state")])
T("state bozuk kayit atlanir", evren=["glm-5.3"], docs=RV(pool={"projects": {"a": PE(), "b": 5, "c": None, "d": []}}, hist=HS()), steps=[G("state")])
T("state runs son 50", evren=["glm-5.3"], docs=RV(pool=PL(a=PE()), hist=HS(runs=[{"pair": f"a|evren/glm-5.3", "at": float(i), "file": f"x{i}"} for i in range(60)])), steps=[G("state")])
T("state claude subscription katalog", reviewers={"rev": {"review_claude_auth": "subscription"}},
  catalog={"claude-fable-5-1": "enabled", "claude-fable-5-2": "disabled", "claude-sonnet-5-5": "enabled"}, docs=RV(pool=PL(a=PE()), hist=HS()), steps=[G("state")])
T("state claude api modeller", reviewers={"rev": {"review_claude_models": "claude-sonnet-5-5@high,claude-haiku-5-5"}}, catalog={"claude-haiku-5-5": "disabled"},
  docs=RV(pool=PL(a=PE()), hist=HS()), steps=[G("state")])
T("state yuva kipi satirlari", agy=AGY2, evren=EV2, reviewers={"rev": {"review_slots": "agy=1,evren=2,claude=1"}}, jobs=[{"key": "a|evren/glm-5.3"}, {"key": "b|agy/gemini-3-flash"}],
  active={"c|evren/gemma-4-31b": ["evren", 1]}, docs=RV(pool=PL(a=PE()), hist=HS()), steps=[G("state")])
T("state yuva claude belirtilmemis", agy=AGY2, reviewers={"rev": {"review_slots": "agy=2"}}, docs=RV(pool=PL(a=PE()), hist=HS()), steps=[G("state")],
  deliberate=[[["ret", "slots", "claude", "slots"], 0]])
T("state yuva claude sifir ve acik", reviewers={"rev": {"review_slots": "claude=0"}}, steps=[G("state"), dict(G("state"), cfg={"rev": {"review_slots": "claude=2,codex=0"}})])
T("state yuva claude son yazim", reviewers={"rev": {"review_slots": "claude=2,claude=0"}}, steps=[G("state")])
T("state tek is kipi claude", reviewers={"rev": {"review_slots": ""}}, steps=[G("state"), dict(G("state"), cfg={"rev": {"review_slots": "off"}})])
T("state evren otomatik kota yok", evren=EV2, reviewers={"rev": {"review_evren_autoscale": "on", "review_slots": "evren=3"}}, docs=RV(pool=PL(a=PE()), hist=HS()), steps=[G("state")])
T("state evren otomatik kota var", evren=EV2, reviewers={"rev": {"review_evren_autoscale": "on", "review_slots": "evren=3"}}, quota={"concurrency_limit": 8, "concurrent_requests": 2,
  "daily_remaining_tokens": 9000000, "daily_limit_tokens": 15000000}, docs=RV(pool=PL(a=PE()), hist=HS()), steps=[G("state")])
T("state evren otomatik tek is kipi", evren=EV2, reviewers={"rev": {"review_evren_autoscale": "on", "review_slots": ""}}, quota={"concurrency_limit": 8}, steps=[G("state")])
T("state evren otomatik evren kapali", evren=EV2, reviewers={"rev": {"review_evren_autoscale": "ON ", "review_slots": "evren=0"}}, quota={"concurrency_limit": 8}, steps=[G("state")])
T("state copilot kota", reviewers={"rev": {"review_copilot_stop_pct": 90}}, usage={"copilot": {"available": True, "stale": False, "at": NOW - 5, "entries": [{"label": "AI Credits", "used_pct": 42.5, "resets_at": NOW + 3600}]}},
  docs=RV(hist=HS()), steps=[G("state")])
T("state copilot kota bayat ve yok", usage={"copilot": {"available": True, "stale": True, "entries": []}}, steps=[G("state"), dict(G("state"), set={"usage": {}})])
T("state copilot engel", usage={}, docs=RV(hist=HS(blocks={"copilot": {"until": NOW + 600, "reason": "x" * 300}})), steps=[G("state")])
T("state copilot istisna", usage={"copilot": {"raise": "boom"}}, steps=[G("state")])
T("state auto ayarlar", reviewers={"rev": {"review_auto_verify": True, "review_auto_approve": 2, "review_auto_export": True, "review_verify_mode": "self",
  "review_verify_provider": "codex", "review_verify_model": "", "review_codex_models": "gpt-x@high", "review_evren_script": " READ ", "review_max_context_kib": 64,
  "review_max_read_kib": 8, "review_max_tool_calls": 12, "review_timeout_minutes": 12.5, "review_min_gap_minutes": 3, "review_window_hours": 24, "review_backlog_max": 7}},
  export_needed=[{"id": "f1", "project": "a"}], steps=[G("state")])
T("state auto export kapali", reviewers={"rev": {"review_auto_export": False}}, export_needed=[{"id": "f1"}], steps=[G("state")])
T("state birikim", evren=["glm-5.3"], owned=["a", "b"], projects={"a": {"todo": "- [ ] (review R-1) x\n- [ ] (review R-2) y\n"}, "b": {"rtodo": "- [ ] (review R-1) z\n"}},
  docs=RV(pool=PL(a=PE(), b=PE()), hist=HS()), steps=[G("state")])
T("state eklenti ve mercek", lenses=["sec"], ext={"loaded": True, "lenses": ["sec"]}, where_rows=[{"project": "r", "host": "h", "where": "ask", "local_path": ""}], steps=[G("state")])
T("state sonlu olmayan sayi", evren=["glm-5.3"], nodocs=True, docs=RV(pool=PL(a=PE()), raw_hist='{"version": 1, "pairs": {"a|evren/glm-5.3": {"status": "done", "finished_at": Infinity, "started_at": NaN}}, "runs": [{"at": NaN}, 1]}'),
  steps=[G("state")])
T("state hedefsiz tamam degil", docs=RV(pool=PL(a=PE()), hist=HS(pair("a", "evren/x"))), steps=[G("state")])
T("state kimlik secimi", steps=[G("state", {"steward": "rev"}), G("state", {"steward": "rvw"}), G("state", {"steward": " rev "})], reviewers={"rev": {}, "rvw": {"enabled": False}})
T("state reviewer degil", steps=[G("state", {"steward": "other"}), G("state", {"steward": "default"}), G("state", {"steward": ""}), G("state", {"steward": "yok"}), G("state", {"steward": "REV"})])
T("state bozuk havuz", docs=RV(raw_pool="{bozuk"), steps=[G("state")])
T("state bozuk gecmis python'a", docs=RV(raw_hist="[1]", pool=PL(a=PE())), steps=[G("state")])
T("state kapali kimlik", reviewers={"rev": {"enabled": False}}, steps=[G("state")])

# ── GET review/live ──
LIVE_DOC = RV(hist=HS(pair("a", "evren/glm-5.3", io_file=REV() + ".io.jsonl", file=REV() + ".md")))
T("live hedef yok", evren=EV2, steps=[G("live", {"project": "a", "target": "evren/yok"}), G("live", {"project": "", "target": "evren/glm-5.3"}), G("live", {"target": "evren/glm-5.3"})])
T("live kayit yok", evren=EV2, docs=RV(hist=HS()), steps=[G("live", {"project": "a", "target": "evren/glm-5.3"})])
T("live io_file yok", evren=EV2, docs=RV(hist=HS(pair("a", "evren/glm-5.3"))), steps=[G("live", {"project": "a", "target": "evren/glm-5.3"})])
T("live olaylar", evren=EV2, docs=LIVE_DOC, files={REV() + ".io.jsonl": IO1}, steps=[G("live", {"project": "a", "target": "evren/glm-5.3"}),
  G("live", {"project": " a ", "target": " evren/glm-5.3 ", "offset": "10"}), G("live", {"project": "a", "target": "evren/glm-5.3", "offset": "x"}),
  G("live", {"project": "a", "target": "evren/glm-5.3", "offset": "99999"}), G("live", {"project": "a", "target": "evren/glm-5.3", "offset": "-5"})])
T("live calisiyor", evren=EV2, jobs=[{"key": "a|evren/glm-5.3"}], docs=LIVE_DOC, files={REV() + ".io.jsonl": IO1}, steps=[G("live", {"project": "a", "target": "evren/glm-5.3"})])
T("live dosya yok", evren=EV2, docs=LIVE_DOC, steps=[G("live", {"project": "a", "target": "evren/glm-5.3"})])
T("live yarim son satir", evren=EV2, docs=LIVE_DOC, files={REV() + ".io.jsonl": IO1 + '{"role": "user", "kind": "x", "text": "yarim'},
  steps=[G("live", {"project": "a", "target": "evren/glm-5.3"})])
T("live bozuk satirlar", evren=EV2, docs=LIVE_DOC, files={REV() + ".io.jsonl": 'duz metin\n[1,2]\n"s"\n{"a": 1}\n   \n{bozuk\n'},
  steps=[G("live", {"project": "a", "target": "evren/glm-5.3"})])
T("live kok disi yol", evren=EV2, docs=RV(hist=HS(pair("a", "evren/glm-5.3", io_file="/etc/passwd.io.jsonl"), pair("b", "evren/glm-5.3", io_file="../x.io.jsonl"),
  pair("c", "evren/glm-5.3", io_file="@RV@/reviews/../review_pool.io.jsonl"), pair("d", "evren/glm-5.3", io_file="uzantisiz"))),
  steps=[G("live", {"project": p, "target": "evren/glm-5.3"}) for p in "abcd"])
T("live goreli yol ve md", evren=EV2, docs=RV(hist=HS(pair("a", "evren/glm-5.3", io_file="a/evren/x.io.jsonl", file="a/x.md"), pair("b", "evren/glm-5.3", io_file="b/x.md"))),
  files={"@RV@/reviews/a/evren/x.io.jsonl": IO1, "@RV@/reviews/b/x.io.jsonl": IO1}, steps=[G("live", {"project": "a", "target": "evren/glm-5.3"}), G("live", {"project": "b", "target": "evren/glm-5.3"})])
BIGIO = "".join(json.dumps({"role": "assistant", "kind": "delta", "text": "satir %05d " % i + "x" * 100}) + "\n" for i in range(4300))
T("live buyuk dosya pencere", evren=EV2, docs=LIVE_DOC, files={REV() + ".io.jsonl": BIGIO}, steps=[G("live", {"project": "a", "target": "evren/glm-5.3"}),
  G("live", {"project": "a", "target": "evren/glm-5.3", "offset": "590000"})])
T("live reviewer degil", evren=EV2, steps=[G("live", {"project": "a", "target": "evren/glm-5.3", "steward": "other"})])
T("live ozel ayirici python'a", evren=EV2, docs=LIVE_DOC, files={REV() + ".io.jsonl": '{"role": "user", "kind": "x", "text": "a"} {"y": 1}\n'},
  steps=[dict(G("live", {"project": "a", "target": "evren/glm-5.3"}), passthrough=True)])

# ── GET review/chat ──
T("chat yol hatalari", steps=[G("chat"), G("chat", {"path": "a.txt"}), G("chat", {"path": "../x.io.jsonl"}), G("chat", {"path": "yok/x.io.jsonl"}), G("chat", {"path": "/etc/x.io.jsonl"}), G("chat", {"path": "x\u0000y"})])
T("chat sohbet", docs=LIVE_DOC, evren=EV2, files={REV() + ".io.jsonl": IO1}, steps=[G("chat", {"path": "a/evren/glm-5.3/medium/20261201120000/20261201120000.io.jsonl"}),
  G("chat", {"path": "a/evren/glm-5.3/medium/20261201120000/20261201120000.md"}), G("chat", {"path": REV() + ".io.jsonl"})])
T("chat calisiyor", docs=RV(hist=HS(pair("a", "evren/glm-5.3", status="running", io_file=REV() + ".io.jsonl"))), jobs=[{"key": "a|evren/glm-5.3"}], files={REV() + ".io.jsonl": IO1},
  steps=[G("chat", {"path": "a/evren/glm-5.3/medium/20261201120000/20261201120000.io.jsonl"})])
T("chat sonuc akissiz", files={REV() + ".io.jsonl": json.dumps({"role": "assistant", "kind": "result", "text": EVR}) + "\n" + json.dumps({"role": "assistant", "kind": "result", "text": "düz"}) + "\n"},
  steps=[G("chat", {"path": "a/evren/glm-5.3/medium/20261201120000/20261201120000.io.jsonl"})])
T("chat delta ardindan result", files={REV() + ".io.jsonl": json.dumps({"role": "assistant", "kind": "delta", "text": "x"}) + "\n" + json.dumps({"role": "assistant", "kind": "result", "text": EVR}) + "\n" +
  json.dumps({"role": "assistant", "kind": "delta", "text": "y"}) + "\n" + json.dumps({"role": "tool", "kind": "t", "text": "z"}) + "\n" + json.dumps({"role": "assistant", "kind": "delta", "text": "w"}) + "\n"},
  steps=[G("chat", {"path": "a/evren/glm-5.3/medium/20261201120000/20261201120000.io.jsonl"})])
T("chat sayi ve garip alanlar", files={REV() + ".io.jsonl": json.dumps({"role": 5, "kind": ["x"], "text": 12}) + "\n" + json.dumps({"role": None, "kind": None, "text": {"a": 1}}) + "\n" + json.dumps({"role": "assistant", "kind": "result", "text": ""}) + "\n"},
  steps=[G("chat", {"path": "a/evren/glm-5.3/medium/20261201120000/20261201120000.io.jsonl"})])
T("chat reviewer degil", steps=[G("chat", {"path": "x.io.jsonl", "steward": "other"})])
T("chat kayit durumu", docs=RV(hist=HS(pair("a", "evren/glm-5.3", status="done", io_file=REV() + ".io.jsonl"), pair("b", "evren/gemma-4-31b", status="error", io_file=REV() + ".io.jsonl"))),
  jobs=[{"key": "b|evren/gemma-4-31b"}], files={REV() + ".io.jsonl": IO1}, steps=[G("chat", {"path": "a/evren/glm-5.3/medium/20261201120000/20261201120000.io.jsonl"})])

# ── GET review/runs ──
T("runs bos", steps=[G("runs")])
R1 = REV("a", "evren", "glm-5.3", "20261201120000")
R2 = REV("a", "agy", "gemini-3-flash", "20261202120000")
R3 = REV("b", "evren", "gemma-4-31b", "20261130090000")
T("runs gecmis ve ciftler", docs=RV(hist=HS(pair("a", "evren/glm-5.3", io_file=R1 + ".io.jsonl", file=R1 + ".md", started_at=NOW - 100, finished_at=NOW - 40, error="e"),
  pair("b", "evren/gemma-4-31b", status="running", io_file=R3 + ".io.jsonl", pid=4194001), pair("c", "evren/x", io_file="@RV@/reviews/yok.io.jsonl"),
  runs=[{"pair": "a|agy/gemini-3-flash", "status": "done", "at": NOW - 5, "file": R2 + ".md"}, {"pair": "z|evren/q", "status": "error", "at": NOW - 9, "io_file": R3 + ".io.jsonl"}, "x", {"pair": "bos"}, {"file": "a.md"}])),
  files={R1 + ".io.jsonl": IO1, R2 + ".io.jsonl": IO1, R3 + ".io.jsonl": IO1}, jobs=[{"key": "b|evren/gemma-4-31b"}], steps=[G("runs")])
T("runs pid cesitleri", docs=RV(hist=HS(pair("a", "evren/glm-5.3", status="running", io_file=R1 + ".io.jsonl", pid=None), pair("b", "evren/gemma-4-31b", status="running", io_file=R3 + ".io.jsonl", pid="4194002"),
  pair("c", "evren/x", status="running", io_file=R2 + ".io.jsonl", pid=0), pair("d", "evren/y", status="running", io_file=R2 + ".io.jsonl", pid=-4), pair("e", "evren/z", status="running", io_file=R2 + ".io.jsonl", pid="abc"),
  pair("f", "evren/w", status="running", io_file=R2 + ".io.jsonl", pid=4194003.9), pair("g", "evren/v", status="running", io_file=R2 + ".io.jsonl", pid=True), pair("h", "evren/u", status="running", io_file=R2 + ".io.jsonl", pid=[1]))),
  files={R1 + ".io.jsonl": IO1, R2 + ".io.jsonl": IO1, R3 + ".io.jsonl": IO1}, jobs=[{"key": k} for k in ("a|evren/glm-5.3", "b|evren/gemma-4-31b", "c|evren/x", "d|evren/y", "e|evren/z", "f|evren/w", "g|evren/v", "h|evren/u")], steps=[G("runs")])
T("runs iki kimlik", reviewers={"rev": {}, "rvw": {}}, docs={"rev": {"hist": HS(pair("a", "evren/glm-5.3", io_file=R1 + ".io.jsonl"))}, "rvw": {"hist": HS(pair("b", "evren/gemma-4-31b", io_file="@RW@/reviews/b/evren/g/20261203000000/20261203000000.io.jsonl"))}},
  files={R1 + ".io.jsonl": IO1, "@RW@/reviews/b/evren/g/20261203000000/20261203000000.io.jsonl": IO1}, steps=[G("runs")])
T("runs damga siralamasi", docs=RV(hist=HS(pair("a", "evren/glm-5.3", io_file="@RV@/reviews/a/e/m/zz.io.jsonl", file="@RV@/reviews/a/e/m/zz.md"), pair("b", "evren/glm-5.3", io_file="@RV@/reviews/b/e/m/20261201000000.io.jsonl", file="@RV@/reviews/b/e/m/20261201000000.md"),
  pair("c", "evren/glm-5.3", io_file="@RV@/reviews/c/e/m/20261205000000.io.jsonl", file="@RV@/reviews/c/e/m/20261205000000.md"), pair("d", "evren/glm-5.3", io_file="@RV@/reviews/d/e/m/aa.io.jsonl"))),
  files={"@RV@/reviews/a/e/m/zz.io.jsonl": "", "@RV@/reviews/b/e/m/20261201000000.io.jsonl": "", "@RV@/reviews/c/e/m/20261205000000.io.jsonl": "", "@RV@/reviews/d/e/m/aa.io.jsonl": ""}, steps=[G("runs")])
T("runs kok disi", docs=RV(hist=HS(pair("a", "evren/glm-5.3", io_file="/etc/hostname.io.jsonl"))), steps=[G("runs")])
T("runs steward parametresi yok sayilir", steps=[G("runs", {"steward": "yok"})])
T("runs reviewer yok", reviewers={}, steps=[G("runs")])

# ── POST review/run ──
OK_START = {"ok": True, "key": "a|evren/glm-5.3", "file": "@ROOT@/f.md"}
RUN_BASE = dict(owned=["a"], evren=EV2, agy=AGY2, docs=RV(pool=PL(a=PE()), hist=HS()))
TB("run basit", RUN_BASE, steps=[Q("run", {"project": "a"})])
TB("run reddedilen girdiler", RUN_BASE, steps=[Q("run", {"actor": "brain", "project": "a"}), Q("run", {"project": ""}), Q("run", {"project": "A b"}), Q("run", {"project": "a", "lens": "yok"}),
  Q("run", {"project": "a", "mode": "evren"}), Q("run", {"project": "a", "model": "x"}), Q("run", {"project": "a", "mode": "zz", "model": "x"}), Q("run", {"project": "a", "mode": "evren", "model": "yok"}),
  Q("run", {"project": "yok"}), Q("run", {"project": "a"}, qs={"steward": "other"})])
TB("run kapali kimlik", RUN_BASE, reviewers={"rev": {"enabled": False}}, steps=[Q("run", {"project": "a"})])
TB("run mod ve model", RUN_BASE, steps=[Q("run", {"project": "a", "mode": "agy", "model": "gemini-3-flash"}), Q("run", {"project": " a ", "mode": "evren", "model": "gemma-4-31b", "lens": " DRY "})])
TB("run mercek", RUN_BASE, lenses=["sec"], steps=[Q("run", {"project": "a", "lens": "sec"}), Q("run", {"project": "a", "lens": "dry", "mode": "agy", "model": "gemini-3-flash"}), Q("run", {"project": "a", "lens": "zzz"})])
TB("run baslatma sonuclari", RUN_BASE, start={"a|agy/gemini-3-pro-high": {"ok": False, "busy": True, "error": "yuva"}, "a|agy/gemini-3-flash": {"ok": False, "error": "boom"}},
  steps=[Q("run", {"project": "a", "mode": "agy", "model": "gemini-3-pro-high"}), Q("run", {"project": "a", "mode": "agy", "model": "gemini-3-flash"}), Q("run", {"project": "a", "mode": "evren", "model": "glm-5.3"})])
TB("run tek is meşgul", RUN_BASE, jobs=[{"key": "x|evren/glm-5.3"}], steps=[Q("run", {"project": "a"})])
TB("run tek is yuva kaydi meşgul", RUN_BASE, active={"x|evren/glm-5.3": ["evren", 0]}, steps=[Q("run", {"project": "a", "mode": "evren", "model": "glm-5.3"})])
TB("run yuva kipi", RUN_BASE, reviewers={"rev": {"review_slots": "agy=1,evren=1,claude=1"}}, steps=[Q("run", {"project": "a", "mode": "evren", "model": "glm-5.3"})])
TB("run yuva kipi dolu ve kapali", RUN_BASE, reviewers={"rev": {"review_slots": "agy=0,evren=1"}}, jobs=[{"key": "x|evren/glm-5.3"}],
  steps=[Q("run", {"project": "a", "mode": "agy", "model": "gemini-3-flash"}), Q("run", {"project": "a", "mode": "evren", "model": "gemma-4-31b"}), Q("run", {"project": "x", "mode": "evren", "model": "glm-5.3"})])
TB("run yuva kipi ayni proje", RUN_BASE, __dict=dict(owned=["a", "x"]), reviewers={"rev": {"review_slots": "agy=2,evren=2"}}, jobs=[{"key": "a|agy/gemini-3-flash"}],
  steps=[Q("run", {"project": "a", "mode": "evren", "model": "glm-5.3"})])
TB("run yuva kipi otomatik hedef", RUN_BASE, reviewers={"rev": {"review_slots": "agy=0,evren=1"}}, steps=[Q("run", {"project": "a"})])
TB("run bekleyen hedef yok", RUN_BASE, docs=RV(pool=PL(a=PE()), hist=HS(pair("a", "evren/glm-5.3"), pair("a", "evren/gemma-4-31b"), pair("a", "agy/gemini-3-pro-high"), pair("a", "agy/gemini-3-flash"))), steps=[Q("run", {"project": "a"})])
TB("run hedef siralama", RUN_BASE, docs=RV(pool=PL(a=PE()), hist=HS(pair("a", "evren/glm-5.3"), pair("a", "agy/gemini-3-pro-high"))), steps=[Q("run", {"project": "a"})])
T("run klasor yok", owned=["a"], projects={"a": None}, evren=EV2, steps=[Q("run", {"project": "a"})])
TB("run anthropic butce", RUN_BASE, reviewers={"rev": {"review_anthropic_models": "claude-sonnet-5-5@low", "review_anthropic_projects": "a", "review_anthropic_budget_usd": 0.0}},
  steps=[Q("run", {"project": "a", "mode": "anthropic", "model": "claude-sonnet-5-5@low"}), Q("run", {"project": "a"})])
T("run anthropic izinli", owned=["a"], evren=[], reviewers={"rev": {"review_anthropic_models": "claude-sonnet-5-5@low", "review_anthropic_projects": "a", "review_anthropic_budget_usd": 50.0}},
  docs=RV(pool=PL(a=PE()), hist=HS()), steps=[Q("run", {"project": "a", "mode": "anthropic", "model": "claude-sonnet-5-5@low"}), Q("run", {"project": "a"})])
T("run bilinmeyen model hedef listesi bos", owned=["a"], steps=[Q("run", {"project": "a", "mode": "evren", "model": "yeni-model@high"}), Q("run", {"project": "a"})])
T("run uzak proje yerel kopya", owned=["a"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}}, projects={"r": {"bare": True, "ahead": True}}, evren=EV2, agy=AGY2,
  docs=RV(pool=PL(a=PE(), r=PE()), hist=HS()), steps=[Q("run", {"project": "r"}), Q("run", {"project": "r", "mode": "evren", "model": "glm-5.3"})])
T("run uzak yerel kopya hazir degil", owned=[], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}}, projects={"r": {"bare": True, "diverge": True}}, evren=EV2,
  steps=[Q("run", {"project": "r", "mode": "evren", "model": "glm-5.3"})])
T("run uzak yerel yol yok", owned=[], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/yok"}, "q": {"host": "h1", "where": "ask"}, "z": {"host": "h2", "where": "off"}}, evren=EV2,
  steps=[Q("run", {"project": "r"}), Q("run", {"project": "q"}), Q("run", {"project": "z"})])
T("run uzak evren", owned=[], remote={"r": {"host": "h1", "where": "remote"}}, projects={"r": None}, evren=EV2, agy=AGY2, docs=RV(pool=PL(r=PE()), hist=HS()),
  steps=[Q("run", {"project": "r", "mode": "evren", "model": "glm-5.3"}), Q("run", {"project": "r", "mode": "agy", "model": "gemini-3-flash"}), Q("run", {"project": "r"})])
T("run uzak hazir degil", owned=[], remote={"r": {"host": "h1", "where": "remote"}}, remote_ready={"r": [False, "gate closed"]}, projects={"r": None}, evren=EV2, steps=[Q("run", {"project": "r", "mode": "evren", "model": "glm-5.3"})])
T("run uzak surucu bagli degil", owned=[], remote={"r": {"host": "h1", "where": "remote"}}, remote_fn=False, projects={"r": None}, evren=EV2, steps=[Q("run", {"project": "r", "mode": "evren", "model": "glm-5.3"})])
T("run claude tek is kipi", owned=["a"], evren=EV2, reviewers={"rev": {"review_claude_models": "claude-sonnet-5-5"}}, steps=[Q("run", {"project": "a", "mode": "claude", "model": "claude-sonnet-5-5"})], deliberate_twin=["review_slots", "claude=0"])
T("run claude yuva belirtilmemis", owned=["a"], evren=EV2, reviewers={"rev": {"review_claude_models": "claude-sonnet-5-5", "review_slots": "evren=1"}},
  steps=[Q("run", {"project": "a", "mode": "claude", "model": "claude-sonnet-5-5"})], deliberate_twin=["review_slots", "evren=1,claude=0"])
T("run claude yuva acik", owned=["a"], evren=EV2, reviewers={"rev": {"review_claude_models": "claude-sonnet-5-5", "review_slots": "evren=1,claude=1"}},
  docs=RV(pool=PL(a=PE()), hist=HS()), steps=[Q("run", {"project": "a", "mode": "claude", "model": "claude-sonnet-5-5"})])
T("run otomatik claude dislanir", owned=["a"], evren=[], reviewers={"rev": {"review_claude_models": "claude-sonnet-5-5"}}, docs=RV(pool=PL(a=PE()), hist=HS()),
  steps=[Q("run", {"project": "a"})], deliberate_twin=["review_claude_models", ""])
T("run otomatik claude acik yuva", owned=["a"], evren=[], reviewers={"rev": {"review_claude_models": "claude-sonnet-5-5", "review_slots": "claude=1"}}, docs=RV(pool=PL(a=PE()), hist=HS()), steps=[Q("run", {"project": "a"})])
TB("run gunluk", RUN_BASE, steps=[Q("run", {"project": 5}), Q("run", {"project": ["a"]}), Q("run", {"project": "a", "mode": "", "model": ""})])
T("run yerel kopya hazirlama", owned=["a"], projects={"a": {"bare": True, "ahead": True}}, evren=EV2, steps=[Q("run", {"project": "a"})])

# ── POST review/cancel ──
CJ = [{"key": "a|evren/glm-5.3"}, {"key": "a|agy/gemini-3-flash"}, {"key": "b|evren/gemma-4-31b"}, {"key": "c|evren/x", "sid": "rvw"}]
T("cancel hepsi", jobs=CJ, steps=[Q("cancel", {})])
T("cancel proje", jobs=CJ, steps=[Q("cancel", {"project": "a"}), Q("cancel", {"project": " b "}), Q("cancel", {"project": "yok"})])
T("cancel reddedilen", jobs=CJ, cancel={"a|evren/glm-5.3": False}, steps=[Q("cancel", {"actor": "brain"}), Q("cancel", {"project": "a"}), Q("cancel", {}, qs={"steward": "other"})])
T("cancel gunluk degerleri", jobs=CJ, steps=[Q("cancel", {"project": 5}), Q("cancel", {"project": None}), Q("cancel", {"project": ""}), Q("cancel", {"project": ["a"]})])
T("cancel is yok", steps=[Q("cancel", {}), Q("cancel", {"project": "a"})])
T("cancel kimlik govdeden", jobs=CJ, reviewers={"rev": {}, "rvw": {}}, steps=[Q("cancel", {"steward": "rvw"}), Q("cancel", {"steward": "yok"}), Q("cancel", {"steward": ["rev"]}), Q("cancel", {"steward": 5}), Q("cancel", {"steward": ""}, qs={"steward": "rvw"})])

# ── POST review/verify ──
VER = dict(owned=["a"], docs=RV(findings=FIND, pool=PL(a=PE()), hist=HS()))
TB("verify reddedilen", VER, reviewers={"rev": {"review_verify_mode": "self"}}, steps=[Q("verify", {"actor": "brain", "project": "a"}), Q("verify", {"project": ""}), Q("verify", {"project": "A"}),
  Q("verify", {"project": "zz"}), Q("verify", {"project": "a"}, qs={"steward": "other"})])
TB("verify self", VER, reviewers={"rev": {"review_verify_mode": "self"}}, steps=[Q("verify", {"project": "a"}), Q("verify", {"project": "a", "fids": ["f1", "f3", "f5", "f6", "f4"]}), Q("verify", {"project": "a", "fids": []}),
  Q("verify", {"project": "a", "fids": "f1"}), Q("verify", {"project": "a", "fids": [1, None, "f2"]}), Q("verify", {"project": "b"})])
TB("verify self hata", VER, reviewers={"rev": {"review_verify_mode": "self"}}, selfv={"ok": False, "code": "already_running", "error": "x"}, steps=[Q("verify", {"project": "a"})])
T("verify bulgu yok", owned=["a"], reviewers={"rev": {"review_verify_mode": "self"}}, docs=RV(findings={"f1": dict(F1, state="approved")}), steps=[Q("verify", {"project": "a"}), Q("verify", {"project": "a", "fids": ["f1"]})])
T("verify bulgu deposu yok", owned=["a"], reviewers={"rev": {"review_verify_mode": "self"}}, steps=[Q("verify", {"project": "a"})])
T("verify onem siralamasi", owned=["a"], reviewers={"rev": {"review_verify_mode": "self"}}, docs=RV(findings={f"g{i}": dict(F1, severity=["P3", "P1", "P2", "P1", None, "P0"][i % 6], review_file=f"a/{i % 3}.md", ref=f"R-{i}") for i in range(9)}),
  steps=[Q("verify", {"project": "a"})])
T("verify en cok yirmi", owned=["a"], reviewers={"rev": {"review_verify_mode": "self"}}, docs=RV(findings={f"g{i:02d}": dict(F1, ref=f"R-{i:02d}") for i in range(30)}), steps=[Q("verify", {"project": "a"})])
TB("verify uzak", VER, remote={"r": {"host": "h1", "where": "remote"}}, projects={"r": None}, docs=RV(findings=dict(FIND, g1=dict(F1, project="r"))),
  steps=[Q("verify", {"project": "r"}), dict(Q("verify", {"project": "r"}), set={"rdenied": {"ok": False, "error": "remote_actions off", "code": "remote_denied"}})])
TB("verify uzak sahipsiz kayit", VER, remote={"r": {"host": "h1", "where": "ask"}}, docs=RV(findings={"g1": dict(F1, project="r")}), steps=[Q("verify", {"project": "r"})])
TB("verify oturum kipi python'a", VER, reviewers={"rev": {"review_verify_mode": "session"}}, steps=[dict(Q("verify", {"project": "a"}), passthrough=True)])
TB("verify kimlik secimi", VER, reviewers={"rev": {"review_verify_mode": "self"}, "rvw": {"review_verify_mode": "session"}}, docs={"rev": {"findings": FIND}, "rvw": {"findings": FIND}},
  steps=[Q("verify", {"project": "a", "steward": "rvw"}, passthrough=True), Q("verify", {"project": "a", "steward": "rev"})])

# ── POST review/pool ──
POOL = PL(a=PE(), b=PE(True, "manual", focus=True), c=PE(False, "manual"), d=PE(True, "auto", focus=True), e=PE(True, "manual"), z=5)
PB = dict(owned=["a", "d"], docs=RV(pool=POOL, hist=HS()), jobs=[{"key": "a|evren/glm-5.3"}, {"key": "b|evren/glm-5.3"}, {"key": "b|agy/m"}, {"key": "d|evren/x"}])
TB("pool reddedilen", PB, steps=[Q("pool", {"actor": "brain", "project": "a", "action": "disable"}), Q("pool", {"project": "", "action": "disable"}), Q("pool", {"project": "A", "action": "disable"}),
  Q("pool", {"project": "a", "action": "zzz"}), Q("pool", {"project": "a"}), Q("pool", {"project": "a", "action": "disable"}, qs={"steward": "other"}), Q("pool", {"project": "a", "action": "disable"}, qs={"steward": "yok"})])
TB("pool disable", PB, steps=[Q("pool", {"project": "b", "action": "disable"}), Q("pool", {"project": "yok", "action": "disable"}), dict(Q("pool", {"project": "z", "action": "disable"}), passthrough=True), Q("pool", {"project": "d", "action": "disable"})])
TB("pool remove", PB, steps=[Q("pool", {"project": "b", "action": "remove"}), Q("pool", {"project": "a", "action": "remove"}), Q("pool", {"project": "c", "action": "remove"}), Q("pool", {"project": "yok", "action": "remove"})])
TB("pool only", PB, steps=[Q("pool", {"project": "c", "action": "only"}), Q("pool", {"project": "yok", "action": "only"})])
T("pool only tek", owned=["a"], docs=RV(pool=PL(a=PE(), b=PE(False)), hist=HS()), jobs=[{"key": "a|evren/glm-5.3"}], steps=[Q("pool", {"project": "b", "action": "only"})])
T("pool only uzak engel", owned=["a"], remote={"r": {"host": "h1", "where": "ask"}}, docs=RV(pool=PL(a=PE(), r=PE()), hist=HS()), steps=[Q("pool", {"project": "r", "action": "only"}), Q("pool", {"project": "r", "action": "disable"})])
T("pool only uzak yerel", owned=["a"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}}, projects={"r": {"git": True}}, docs=RV(pool=PL(a=PE(), r=PE(False)), hist=HS()), steps=[Q("pool", {"project": "r", "action": "only"})])
T("pool only surucu yok", owned=["a"], remote={"r": {"host": "h1", "where": "remote"}}, remote_fn=False, docs=RV(pool=PL(a=PE(), r=PE(False)), hist=HS()), steps=[Q("pool", {"project": "r", "action": "only"})])
TB("pool ep-steward kollari python'a", PB, steps=[dict(Q("pool", {"project": "a", "action": a}), passthrough=True) for a in ("add", "enable", "focus", "unfocus")])
T("pool havuz yok", owned=[], steps=[Q("pool", {"project": "a", "action": "disable"}), Q("pool", {"project": "a", "action": "remove"})])
T("pool bozuk depo", docs=RV(raw_pool="{x"), steps=[Q("pool", {"project": "a", "action": "disable"})])
T("pool sozluk olmayan kayit python'a", docs=RV(pool=PL(a=5)), steps=[dict(Q("pool", {"project": "a", "action": "disable"}), passthrough=True)])
T("pool null kayit", docs=RV(pool={"projects": {"a": None}}), steps=[Q("pool", {"project": "a", "action": "remove"})])
T("pool sahipli manuel kayit", owned=["e"], docs=RV(pool=PL(e=PE(True, "manual")), hist=HS()), steps=[Q("pool", {"project": "e", "action": "remove"})])
TB("pool boslukla eylem", PB, steps=[Q("pool", {"project": " b ", "action": "disable"}), Q("pool", {"project": "b", "action": " disable"})])
T("pool iki kimlik", reviewers={"rev": {}, "rvw": {}}, owned=["a"], docs={"rev": {"pool": PL(a=PE())}, "rvw": {"pool": PL(a=PE(), x=PE())}}, jobs=[{"key": "a|evren/glm-5.3", "sid": "rvw"}],
  steps=[Q("pool", {"project": "a", "action": "disable", "steward": "rvw"}), Q("pool", {"project": "a", "action": "remove"})])


# ── depo kipleri (dual/db): havuz yazan uçlar ──
for bk in ("dual", "db"):
    PD = dict(owned=["a", "d"], docs=RV(pool=POOL, hist=HS(pair("a", "evren/glm-5.3"))), jobs=[{"key": "a|evren/glm-5.3"}, {"key": "b|evren/glm-5.3"}], backend=bk)
    TB(f"{bk} pool disable ve remove", PD, steps=[Q("pool", {"project": "b", "action": "disable"}), Q("pool", {"project": "a", "action": "remove"}), Q("pool", {"project": "c", "action": "remove"}),
        G("state")])
    TB(f"{bk} pool only", PD, steps=[Q("pool", {"project": "c", "action": "only"}), G("state"), G("runs")])
    TB(f"{bk} state ve live", PD, evren=["glm-5.3"], steps=[G("state"), G("live", {"project": "a", "target": "evren/glm-5.3"})])


def main():
    for name, kw in DEFS:
        deliberate = kw.pop("deliberate", None)
        twin = kw.pop("deliberate_twin", None)
        kw.pop("deliberate_run", None)
        try:
            run_vec(name, kw)
        except SystemExit:
            raise
        except Exception as e:      # noqa: BLE001
            import traceback
            traceback.print_exc()
            raise SystemExit(f"{name}: {type(e).__name__}: {e}")
        if twin:
            k, v = twin
            kw2 = dict(kw)
            kw2["reviewers"] = {s: dict(o, **{k: v}) for s, o in kw.get("reviewers", {"rev": {}}).items()}
            run_vec(name + " / ikiz", kw2)
            tw = V.pop()
            V[-1]["deliberate_twin"] = twin
            V[-1]["rust_py"] = tw["py"]
    assert len({v["name"] for v in V}) == len(V), "yinelenen ad"
    out = {"now": NOW, "root_len": len(D), "schema": SCHEMA, "vectors": V}
    path = os.path.join(env.CRATE, "fixtures", "http.json")
    text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
    if CHECK:
        cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
        if cur != text:
            print("fixtures/http.json güncel değil")
            sys.exit(1)
    else:
        open(path, "w", encoding="utf-8").write(text)
    print(len(V), "vektör,", NCHECK[0], "adım")


if __name__ == "__main__":
    DEFS[:] = [d for d in DEFS if d is not None]
    main()
