#!/usr/bin/env python3
"""D7 kehaneti (docs/rs-c9.md): tick planlayıcı. GERÇEK `web_review.review_tick`, `_tick_slots`, `anthropic_*`, `review_backlog`/`_backlog_skip`,
`_ready_project`, `prepare_project`, `review_cwd`, `_head_of`/`project_head`, `refresh_agy_blocks`/`refresh_copilot_blocks`/`copilot_quota_info`,
`sync_pool`, `current_targets`, `review_disable`, `cancel_all` ve `review_remote.{is_git_dir,find_local_copy,prepare_copy,eligible}`.
YAMALI (çağrı günlüğüne): yan işler (`process_verdicts`...`store_commit`), `start_job`, `cancel_key`, `recover_on_start`, `recover_self_verify`,
`ask_remote_choice`, `sweep_remote`, `remote_ready`, model listeleri, kota bekçisi, `usage_state.provider`, `self_verify_running`, sahiplik.
Git: GERÇEK geçici depolar (+ BARE yerel uzaklar, file://); `git` yalnız çağrıları günlüğe yazan sarmalayıcı (gerçek git'e exec), `gh`/`glab` YOK,
PATH yalnız geçici `bin/`; ağ YOK; proje deposuna git yazımı YOK. Gerçek CLI/model ÇALIŞMAZ. Python DEĞİŞMEZ. Çıktı `fixtures/tick.json`.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/tick_golden.py [--check]`."""
import json, os, re, shutil, site, subprocess, sys, time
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
D = TMP
BIN = os.path.join(D, "bin")
EMPTY = os.path.join(D, "emptybin")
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
    """Ağ ENGELLİ: bu süreçten soket bağlantısı kurulamaz."""
    def connect(self, *a, **k):
        raise OSError("ağ engelli (parite)")

    connect_ex = connect


socket.socket = _NoNet
from claudeops import review as rv  # noqa: E402
from claudeops import review_remote as rr  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import usage_state  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402

NOW = 1797000000.5
DAY = 86400.0
EV2 = ["glm-5.3", "gemma-4-31b"]
AGY2 = ["gemini-3-pro-high", "gemini-3-flash"]
RX_ROOT = re.compile(r"[A-Za-z0-9_/.\-]*cops-parity-[A-Za-z0-9_]{8}")
CFG_KEYS = ["enabled", "sid", "drain", "lang", "review_min_gap_minutes", "review_window_hours", "review_backlog_max",
            "review_anthropic_projects", "review_anthropic_budget_usd", "review_copilot_stop_pct", "review_verify_provider",
            "review_verify_model", "review_slots", "review_evren_autoscale", "review_agy_models", "review_evren_models",
            "review_claude_models", "review_codex_models", "review_copilot_models", "review_anthropic_models", "review_excluded",
            "review_claude_auth", "review_claude_effort", "review_codex_effort", "review_copilot_effort"]


def iso(ts):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(ts))


def norm(x):
    if isinstance(x, str):
        return RX_ROOT.sub("@ROOT@", x.replace(D, "@ROOT@"))
    if isinstance(x, list):
        return [norm(i) for i in x]
    if isinstance(x, dict):
        return {k: norm(v) for k, v in x.items()}
    return x


SK = "sk-ant-api03-" + "Zq7Wv9Rt3Yp5Lm8Kd2" + "Nb4Xc6"      # sahte sır fixture'a GİRMEZ: yer tutucu `@SK@`, çalışma anında açılır


def sub(x, heads=None):
    if isinstance(x, str):
        x = x.replace("@ROOT@", D).replace("@SK@", SK)
        for n, h in (heads or {}).items():
            x = x.replace(f"@HEAD:{n}@", h)
        return x
    if isinstance(x, list):
        return [sub(i, heads) for i in x]
    if isinstance(x, dict):
        return {sub(k, heads): sub(v, heads) for k, v in x.items()}
    return x


def jsonable(x):
    return json.loads(json.dumps(x, ensure_ascii=False, default=lambda o: list(o) if isinstance(o, (set, tuple)) else str(o)))


def wfile(path, text, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(text.encode("utf-8") if isinstance(text, str) else text)
        f.flush()
        os.fsync(f.fileno())
    if mode is not None:
        os.chmod(path, mode)


GIT_WRAPPER = ('#!/bin/sh\nprintf "git" >> "@BIN@/calls.log"\nfor a in "$@"; do printf "\\037%s" "$a" >> "@BIN@/calls.log"; done\n'
               'echo >> "@BIN@/calls.log"\nexec @GIT@ "$@"\n')


def git(*a, cwd=None):
    r = subprocess.run([REAL_GIT, *a], cwd=cwd, env=dict(os.environ), capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(f"git {a}: {r.stderr}")
    return r.stdout.strip()


def calls_log():
    try:
        lines = open(os.path.join(BIN, "calls.log"), encoding="utf-8").read().splitlines()
    except OSError:
        return []
    return sorted(norm(" ".join(ln.split("\x1f"))) for ln in lines)


# ───────────────────────── senaryo kurulumu ─────────────────────────────────────────────────────────────────

CUR = {}          # geçerli senaryo düğmeleri
H = []            # etkili kanca çağrıları
EV = []           # sw.log_event
CLOCK = [NOW]
CWDS = {}
V = []
NCHECK = [0]


def wipe():
    for n in os.listdir(D):
        p = os.path.join(D, n)
        if n in ("tmux",):
            continue
        shutil.rmtree(p) if os.path.isdir(p) and not os.path.islink(p) else os.remove(p)
    os.makedirs(os.path.join(D, "home"))
    os.makedirs(BIN)
    os.makedirs(EMPTY)
    wfile(os.path.join(BIN, "git"), GIT_WRAPPER.replace("@BIN@", BIN).replace("@GIT@", REAL_GIT), 0o755)
    wr._JOBS.clear()
    wr._ACTIVE.clear()
    wr._SWEEPING.clear()
    wr._RECOVERED.clear()
    wr._BACKLOG_CACHE.clear()
    wr._COPY_FAIL.clear()
    with wr._SELF_VERIFY_LOCK:
        wr._SELF_VERIFY.clear()
        wr._SELF_VERIFY_RESERVED.clear()


def build_proj(name, spec):
    """spec: None (klasör yok) | {git, bare, todo, rtodo, dirty, ahead, diverge, file}."""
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
        if spec.get("ahead"):             # uzakta yeni commit: pull --ff-only ilerler
            wfile(os.path.join(seed, "yeni"), "b\n")
            git("add", "-A", cwd=seed)
            git("commit", "-q", "-m", "ikinci", cwd=seed)
            git("push", "-q", "origin", "main", cwd=seed)
        if spec.get("diverge"):           # hem uzak hem yerel commit: ff-only başarısız
            wfile(os.path.join(seed, "uzak"), "u\n")
            git("add", "-A", cwd=seed)
            git("commit", "-q", "-m", "uzak", cwd=seed)
            git("push", "-q", "origin", "main", cwd=seed)
            wfile(os.path.join(path, "yerel"), "y\n")
            git("add", "yerel", cwd=path)
            git("commit", "-q", "-m", "yerel", cwd=path)
        if spec.get("nobranch"):          # izlenen dal yok: pull başarısız
            git("branch", "-q", "--unset-upstream", cwd=path)
    elif spec.get("git"):
        git("init", "-q", "-b", "main", path)
        wfile(os.path.join(path, "README"), "a\n")
        git("add", "README", cwd=path)
        git("commit", "-q", "-m", "ilk", cwd=path)
    if spec.get("dirty"):
        wfile(os.path.join(path, "kirli.txt"), "x\n")
    if spec.get("file"):
        wfile(os.path.join(path, "dosya"), "d\n")


def project_heads(projects):
    out = {}
    for n, s in projects.items():
        p = os.path.join(D, "proj", n)
        if s and (s.get("git") or s.get("bare")):
            out[n] = git("rev-parse", "HEAD", cwd=p)
    return out


def write_docs(setup, heads):
    steward = os.path.join(D, "state", "steward")
    os.makedirs(steward, exist_ok=True)
    for key, fn in (("pool", "review_pool.json"), ("hist", "review_history.json")):
        if setup.get(key) is not None:
            wfile(os.path.join(steward, fn), json.dumps(sub(setup[key], heads), ensure_ascii=False))
    for s in setup.get("spend") or []:
        rel = s.get("rel", "T1")
        p = os.path.join(steward, "reviews", s["proj"], "anthropic", s.get("model", "claude-sonnet-5-5"), rel, rel + ".usage.jsonl")
        if "raw" in s:
            wfile(p, s["raw"])
        else:
            wfile(p, json.dumps({"event": "request", "usage": {"prompt_tokens": s["prompt_tokens"], "cached_tokens": 0, "completion_tokens": 0}}) + "\n")


def mk_cfg(over):
    cfg = sw.Config()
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
    H.append(["start", project, target.key, cwd])
    r = CUR["start"].get(f"{project}|{target.key}", CUR["start"].get("*", {"ok": True}))
    return dict(r)


def p_cancel_key(key):
    H.append(["cancel_key", key])
    return CUR["cancel"].get(key, True)


def p_verdicts(cfg, t):
    H.append(["process_verdicts", t])
    return _scripted("v_verdicts", [])


def p_auto_approve(cfg, t):
    H.append(["auto_approve", t])
    return _scripted("v_auto_approve", [])


def p_auto_export(cfg, t):
    H.append(["auto_export", t])
    return _scripted("v_auto_export", [])


def p_before_tbd(cfg, t):
    H.append(["before_tbd", t])
    return _scripted("v_before_tbd", [])


def p_store_reports(cfg):
    H.append(["store_reports"])
    return _scripted("v_store_reports", [])


def p_store_commit(cfg, t, force=False):
    H.append(["store_commit", t, bool(force)])
    return _scripted("v_store_commit", 0)


def p_recover(paths, now=None, cfg=None):
    H.append(["recover_on_start", now()])
    return _scripted("recover", 0)


def p_recover_sv(paths):
    H.append(["recover_self_verify"])
    return _scripted("recover_sv", 0)


def p_ask(cfg, now, idx=None):
    H.append(["ask_remote_choice", now])
    return _scripted("ask", None)


def p_sweep(now, idx=None):
    H.append(["sweep_remote", now])
    return _scripted("sweep", [])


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


def p_ownership():
    return {"owners": {n: "default" for n in CUR["remote"]}, "hosts": {n: r["host"] for n, r in CUR["remote"].items()}}


def p_remote_projects(idx=None):
    return {n: ("default", SimpleNamespace(review_where=r["where"], local_path=r.get("local", ""), host=r["host"])) for n, r in CUR["remote"].items()}


def logev(event, *, paths=None, **data):
    EV.append([event, jsonable(data)])


def patches():
    return [
        mock.patch.object(sw, "log_event", logev),
        mock.patch.object(wr, "start_job", p_start_job), mock.patch.object(wr, "cancel_key", p_cancel_key),
        mock.patch.object(wr, "process_verdicts", p_verdicts), mock.patch.object(wr, "auto_approve", p_auto_approve),
        mock.patch.object(wr, "auto_export", p_auto_export), mock.patch.object(wr, "before_tbd", p_before_tbd),
        mock.patch.object(wr, "store_reports", p_store_reports), mock.patch.object(wr, "store_commit", p_store_commit),
        mock.patch.object(wr, "recover_on_start", p_recover), mock.patch.object(wr, "recover_self_verify", p_recover_sv),
        mock.patch.object(wr, "ask_remote_choice", p_ask), mock.patch.object(wr, "sweep_remote", p_sweep),
        mock.patch.object(wr, "remote_ready", p_remote_ready), mock.patch.object(wr, "available_models", p_models),
        mock.patch.object(rv, "claude_catalog", lambda: dict(CUR["catalog"])),
        mock.patch.object(wr, "_quota_blocking", lambda: bool(CUR["qblock"])),
        mock.patch.object(wr, "self_verify_running", lambda project="": bool(CUR["svrun"])),
        mock.patch.object(wr, "local_owned_names", lambda idx=None: list(CUR["owned"])),
        mock.patch.object(usage_state, "provider", p_usage),
        mock.patch.object(wr, "ownership", p_ownership), mock.patch.object(wr, "remote_projects", p_remote_projects),
        mock.patch.object(time, "time", lambda: CLOCK[0]),
    ]


# ───────────────────────── adımlar ──────────────────────────────────────────────────────────────────────────

def target_by_key(cfg, key):
    for t in wr.current_targets(cfg):
        if t.key == key:
            return t
    raise SystemExit("hedef yok: " + key)


def pool_of(p):
    return rv.load_pool(p)


def hist_of(p):
    return rv.load_history(p)


def run_step(cfg, st, heads):
    p = sw.paths_for(cfg.sid)
    fn, a = st["fn"], sub(st.get("args", []), heads)
    now = st.get("now", NOW)
    if fn == "tick":
        return wr.review_tick(cfg, now=now)
    if fn == "disable":
        return wr.review_disable(cfg)
    if fn == "cancel_all":
        return wr.cancel_all(*a)
    if fn == "backlog":
        return wr.review_backlog(a[0], now=None)
    if fn == "backlog_skip":
        return wr._backlog_skip(cfg, pool_of(p))
    if fn == "anth_excluded":
        return wr.anthropic_excluded(cfg, pool_of(p))
    if fn == "anth_trial":
        return wr.anthropic_trial_complete(cfg, pool_of(p), hist_of(p), wr.current_targets(cfg))
    if fn == "anth_filter":
        return [t.key for t in wr.anthropic_filter(p, cfg, wr.current_targets(cfg), pool_of(p), hist_of(p))]
    if fn == "anth_block":
        return wr.anthropic_budget_block(p, cfg)
    if fn == "refresh_agy":
        return wr.refresh_agy_blocks(p, wr.current_targets(cfg), now)
    if fn == "refresh_copilot":
        return wr.refresh_copilot_blocks(p, cfg, wr.current_targets(cfg), now)
    if fn == "copilot_info":
        return wr.copilot_quota_info(now)
    if fn == "sync_pool":
        return list(wr.sync_pool(p, now))
    if fn == "targets":
        return [t.key for t in wr.current_targets(cfg)]
    if fn == "head_of":
        return wr._head_of(a[0])
    if fn == "ready":
        acts = []
        state, cwd = wr._ready_project(p, a[0], target_by_key(cfg, a[1]), now, acts)
        return {"state": state, "cwd": cwd, "actions": acts}
    if fn == "prepare":
        return list(wr.prepare_project(a[0]))
    if fn == "review_cwd":
        return wr.review_cwd(a[0])
    if fn == "is_git_dir":
        return rr.is_git_dir(a[0])
    if fn == "find_local_copy":
        return rr.find_local_copy(a[0], tuple(a[1]))
    if fn == "eligible":
        return rr.eligible(a[0], a[1])
    if fn == "prepare_copy":
        return list(rr.prepare_copy(a[0]))
    if fn == "project_head":
        return wr.project_head(a[0])
    if fn == "write":
        wfile(a[0], a[1])
        return None
    if fn == "remove":
        os.remove(a[0])
        return None
    raise SystemExit("bilinmeyen adım " + fn)


def run_vec(name, kw):
    d = dict(cfg={}, owned=[], pool=None, hist=None, agy=[], evren=[], catalog={}, projects={}, remote={}, remote_ready={}, jobs=[], active={},
             qblock=False, svrun=False, usage={}, spend=[], start={}, cancel={}, v_verdicts=[], v_auto_approve=[], v_auto_export=[],
             v_before_tbd=[], v_store_reports=[], v_store_commit=0, recover=0, recover_sv=0, ask=None, sweep=[],
             steps=[{"fn": "tick"}])
    assert not set(kw) - set(d), (name, set(kw) - set(d))
    d.update(kw)
    wipe()
    CWDS.clear()
    wr.set_cwd_resolver(lambda n: CWDS.get(n, ""))
    projects = dict(d["projects"])
    for n in d["owned"]:
        projects.setdefault(n, {})
    for n, s in projects.items():
        build_proj(n, s)
    heads = project_heads(projects)
    write_docs(d, heads)
    cfg = mk_cfg(sub(d["cfg"], heads))
    for jk in d["jobs"]:
        j = wr._Job(jk["key"])
        j.sid = jk.get("sid", cfg.sid)
        j.manual = bool(jk.get("manual"))
        wr._JOBS[jk["key"]] = j
    for k, (m, i) in d["active"].items():
        wr._ACTIVE[k] = (m, i)
    CUR.clear()
    CUR.update({k: sub(v, heads) for k, v in d.items() if k not in ("steps", "cfg")})
    steps_out = []
    paths = sw.paths_for(cfg.sid)
    ps = patches()
    for pt in ps:
        pt.start()
    try:
        for st in d["steps"]:
            st = dict(st)
            if st.get("cfg"):
                for k, v in sub(st["cfg"], heads).items():
                    setattr(cfg, k, v)
            if st.get("set"):
                CUR.update(sub(st["set"], heads))
            CLOCK[0] = st.get("clock", st.get("now", NOW))
            H.clear()
            EV.clear()
            try:
                os.unlink(os.path.join(BIN, "calls.log"))
            except OSError:
                pass
            if st.get("nogit"):
                os.environ["PATH"] = EMPTY
            try:
                ret = run_step(cfg, st, heads)
                err = None
            except Exception as e:      # noqa: BLE001
                ret, err = None, type(e).__name__
            finally:
                os.environ["PATH"] = BIN
            docs = {}
            for k, pth in (("hist", paths.review_history), ("pool", paths.review_pool)):
                try:
                    docs[k] = json.load(open(pth, encoding="utf-8"))
                except OSError:
                    docs[k] = None
            steps_out.append({"ret": norm(jsonable(ret)), "raise": err, "hooks": norm(jsonable(list(H))), "events": norm(jsonable(list(EV))),
                              "git": calls_log(), "docs": norm(docs), "cfg": {k: getattr(cfg, k) for k in CFG_KEYS}})
            NCHECK[0] += 1
    finally:
        for pt in reversed(ps):
            pt.stop()
    V.append({"name": name, "in": {k: v for k, v in d.items()}, "heads": 0, "py": {"steps": steps_out}})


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


STEPS2 = [{"fn": "tick", "now": NOW}, {"fn": "tick", "now": NOW + 100}]
SIDE_ALL = dict(v_verdicts=["f1", "f2"], v_auto_approve=["f3"], v_auto_export=["a", "b"], v_before_tbd=["f4"],
                v_store_reports=["proj/claude/m/20261201120000/20261201120000.md"], v_store_commit=3)
FABLE = "proj/claude/claude-fable-5/high/20261201120000/20261201120000.md"

# ── kapalı kimlik ──
T("kapali kimlik hicbir sey yapmaz", cfg={"enabled": False}, steps=[{"fn": "tick"}])
T("kapali kimlik koşan işleri iptal eder", cfg={"enabled": False}, jobs=[{"key": "a|evren/glm-5.3"}, {"key": "b|evren/gemma-4-31b"}, {"key": "c|evren/x", "sid": "other"}],
  steps=[{"fn": "tick"}])
T("kapali kimlik iptal reddedilir", cfg={"enabled": False}, jobs=[{"key": "a|evren/glm-5.3"}, {"key": "b|evren/gemma-4-31b"}],
  cancel={"a|evren/glm-5.3": False}, steps=[{"fn": "tick"}, {"fn": "disable"}])
T("cancel_all proje süzgeci", jobs=[{"key": "a|evren/glm-5.3"}, {"key": "a|evren/x"}, {"key": "b|evren/glm-5.3"}],
  steps=[{"fn": "cancel_all", "args": ["default", "a"]}, {"fn": "cancel_all", "args": ["", ""]}])

# ── tek iş kipi temelleri ──
T("sahip yok havuz bos hic bir sey", evren=EV2)
T("iki sahip ilk tick havuz ve ilk baslatma", owned=["a", "b"], evren=EV2)
T("tek hedef iki proje", owned=["a", "b"], evren=["glm-5.3"])
T("hedef yok", owned=["a"], steps=[{"fn": "tick"}])
T("sahip havuza girer sonra tamam", owned=["a"], evren=["glm-5.3"], hist=HS(pair("a", "evren/glm-5.3")), steps=STEPS2)
T("taze çift ikinci hedef secilir", owned=["a"], evren=EV2, hist=HS(pair("a", "evren/glm-5.3")))
T("eski çift pencere dışı yeniden", owned=["a"], evren=["glm-5.3"], hist=HS(pair("a", "evren/glm-5.3", fin=NOW - 20 * DAY, start=NOW - 20 * DAY)))
T("pencere saat ayari", owned=["a"], evren=["glm-5.3"], cfg={"review_window_hours": 1},
  hist=HS(pair("a", "evren/glm-5.3", fin=NOW - 4000, start=NOW - 5000)))
T("pencere geçersiz varsayılana", owned=["a"], evren=["glm-5.3"], cfg={"review_window_hours": 0},
  hist=HS(pair("a", "evren/glm-5.3", fin=NOW - 4000, start=NOW - 5000)))
T("ayni head tekrar koşmaz", owned=["a"], evren=["glm-5.3"], projects={"a": {"git": True}},
  hist=HS(pair("a", "evren/glm-5.3", fin=NOW - 30 * DAY, start=NOW - 30 * DAY, head="@HEAD:a@")))
T("head degisti tekrar koşar", owned=["a"], evren=["glm-5.3"], projects={"a": {"git": True}},
  hist=HS(pair("a", "evren/glm-5.3", fin=NOW - 30 * DAY, start=NOW - 30 * DAY, head="0123456789abcdef0123456789abcdef01234567")))
T("git olmayan klasör head bos", owned=["a"], evren=["glm-5.3"],
  hist=HS(pair("a", "evren/glm-5.3", fin=NOW - 30 * DAY, start=NOW - 30 * DAY, head="@HEAD:a@")))
T("koşan çift atlanır", owned=["a", "b"], evren=["glm-5.3"], hist=HS(pair("a", "evren/glm-5.3", status="running", fin=None)))
T("hata sayacı dolu çift atlanır", owned=["a", "b"], evren=["glm-5.3"],
  hist=HS(pair("a", "evren/glm-5.3", status="error", fin=NOW - 100, start=NOW - 200, attempts=1, error="boom")))
T("kapasite hatası retry_at bekler", owned=["a", "b"], evren=["glm-5.3"],
  hist=HS(pair("a", "evren/glm-5.3", status="error", fin=NOW - 100, start=NOW - 200, attempts=1, error="capacity: 503", retry_at=NOW + 600)))

# ── meşgul, drain, aralık ──
T("tek iş kipi başka iş çalışıyor", owned=["a"], evren=EV2, active={"x|evren/m": ["evren", 0]}, hist=HS())
T("tek iş kipi jobs kaydi meşgul", owned=["a"], evren=EV2, jobs=[{"key": "x|evren/m"}])
T("drain yeni başlatmaz", owned=["a"], evren=EV2, cfg={"drain": True})
T("drain ve koşan iş", owned=["a"], evren=EV2, cfg={"drain": True}, jobs=[{"key": "a|evren/glm-5.3", "manual": True}],
  pool=PL(a=PE()))
T("en az aralık bekler", owned=["a", "b"], evren=EV2, cfg={"review_min_gap_minutes": 10},
  hist=HS(pair("z", "evren/glm-5.3", start=NOW - 120, fin=NOW - 60)))
T("aralık dolmuş başlar", owned=["a"], evren=EV2, cfg={"review_min_gap_minutes": 10},
  hist=HS(pair("z", "evren/glm-5.3", start=NOW - 700, fin=NOW - 600)))
T("aralık negatif sıfır sayılır", owned=["a"], evren=EV2, cfg={"review_min_gap_minutes": -5},
  hist=HS(pair("z", "evren/glm-5.3", start=NOW - 1, fin=NOW - 1)))
T("aralık geçmiş yok", owned=["a"], evren=EV2, cfg={"review_min_gap_minutes": 10})

# ── açılış kurtarması ve yan işler ──
T("ilk tick kurtarma sayisi", owned=["a"], evren=EV2, recover=2, steps=STEPS2)
T("kurtarma 0 eylem yok", owned=["a"], evren=EV2, recover=0, steps=STEPS2)
T("kurtarma istisna tick düşer", owned=["a"], evren=EV2, recover={"raise": "boom"}, steps=[{"fn": "tick"}, {"fn": "tick", "now": NOW + 10}])
T("self doğrulama kurtarma hatası günlüğe", owned=["a"], evren=EV2, recover_sv={"raise": "sv boom"}, steps=STEPS2)
T("yan işler hepsi eylem", owned=["a"], evren=EV2, **SIDE_ALL)
T("fable raporu store_commit force", owned=["a"], evren=EV2, v_store_reports=[FABLE, "x/y.usage.jsonl"], v_store_commit=1)
T("fable md degil force degil", owned=["a"], evren=EV2, v_store_reports=["proj/claude/claude-fable-5/high/x.usage.jsonl"], v_store_commit=0)
T("yan işler hepsi istisna günlük", owned=["a"], evren=EV2, v_verdicts={"raise": "v"}, v_auto_approve={"raise": "ap"}, v_auto_export={"raise": "ex"},
  v_before_tbd={"raise": "bt"}, v_store_reports={"raise": "sr"}, v_store_commit={"raise": "sc"})
T("yan iş istisna uzun ileti kırpılır", owned=["a"], evren=EV2, v_verdicts={"raise": "u" * 500})
T("yan iş istisna gizli maskelenir", owned=["a"], evren=EV2, v_store_commit={"raise": "token @SK@ burada"})
T("ask_remote_choice proje", owned=["a"], evren=EV2, ask="uzakproje")
T("ask_remote_choice istisna", owned=["a"], evren=EV2, ask={"raise": "ask boom"})
T("sweep_remote liste", owned=["a"], evren=EV2, sweep=["r1", "r2"])
T("sweep_remote istisna", owned=["a"], evren=EV2, sweep={"raise": "sw boom"})
T("tüm eylemler sırası", owned=["a"], evren=EV2, recover=1, ask="u1", sweep=["u2"], **SIDE_ALL)

# ── havuz eşitleme ve iptal ──
T("havuz otomatik çıkar ve iş iptali", owned=["b"], evren=EV2, pool=PL(a=PE(), b=PE()),
  jobs=[{"key": "a|evren/glm-5.3"}])
T("havuzdan çıkan elle koşu muaf", owned=["b"], evren=EV2, pool=PL(a=PE(), b=PE()),
  jobs=[{"key": "a|evren/glm-5.3", "manual": True}])
T("havuzdan çıkan iptal reddedilir", owned=["b"], evren=EV2, pool=PL(a=PE(), b=PE()),
  jobs=[{"key": "a|evren/glm-5.3"}], cancel={"a|evren/glm-5.3": False})
T("devre dışı proje işi iptal", owned=["a", "b"], evren=EV2, pool=PL(a=PE(enabled=False, source="manual"), b=PE()),
  jobs=[{"key": "a|evren/glm-5.3"}, {"key": "b|evren/glm-5.3"}])
T("başka kimliğin işi iptal edilmez", owned=["b"], evren=EV2, pool=PL(a=PE(), b=PE()),
  jobs=[{"key": "a|evren/glm-5.3", "sid": "other"}])
T("manuel eklenen proje korunur", owned=["a"], evren=EV2, pool=PL(m=PE(source="manual"), a=PE()), steps=STEPS2)
T("odak proje önce", owned=["a", "b", "c"], evren=EV2, pool=PL(a=PE(), b=PE(focus=True), c=PE()))
T("sync_pool doğrudan", owned=["a", "b"], pool=PL(a=PE(removed=5.0, enabled=False)),
  steps=[{"fn": "sync_pool", "now": NOW}, {"fn": "sync_pool", "now": NOW + 1}])

# ── hedef elemeleri ──
T("excluded hedef elenir", owned=["a"], evren=EV2, cfg={"review_excluded": "evren/glm-5.3"})
T("evren model listesi ayari", owned=["a"], evren=EV2, cfg={"review_evren_models": "gemma-4-31b"})
T("agy ve evren hedefleri", owned=["a", "b"], agy=AGY2, evren=EV2, steps=[{"fn": "targets"}, {"fn": "tick"}])
T("claude abonelik kota bekçisi eler", owned=["a"], evren=["glm-5.3"], cfg={"review_claude_auth": "subscription", "review_slots": "claude=1,evren=1"},
  catalog={"claude-fable-5-2": "enabled"}, qblock=True)
T("claude abonelik kota serbest", owned=["a"], cfg={"review_claude_auth": "subscription", "review_slots": "claude=1"},
  catalog={"claude-fable-5-2": "enabled"}, qblock=False)
T("claude api kota bekçisi etkisiz", owned=["a"], cfg={"review_claude_models": "claude-haiku-5-5@low", "review_slots": "claude=1"}, qblock=True)
T("evren dogrulama sürerken evren elenir", owned=["a"], agy=AGY2, evren=EV2, cfg={"review_verify_provider": "evren"}, svrun=True)
T("evren dogrulama sürerken yalnız evren hedefi yok", owned=["a"], evren=EV2, cfg={"review_verify_provider": "evren"}, svrun=True)
T("claude dogrulama evren elemez", owned=["a"], evren=EV2, cfg={"review_verify_provider": "claude"}, svrun=True)
T("evren dogrulayıcı ama koşmuyor", owned=["a"], evren=EV2, cfg={"review_verify_provider": "evren"}, svrun=False)

# ── claude=0 bilinçli fark (Karar 1) ──
T("claude yuvası belirtilmedi tek iş kipi", owned=["a"], cfg={"review_claude_models": "claude-haiku-5-5@low"}, deliberate="claude_closed")
T("claude yuvası belirtilmedi yuva kipi", owned=["a"], cfg={"review_claude_models": "claude-haiku-5-5@low", "review_slots": "evren=1"},
  evren=EV2, deliberate="claude_closed")
T("claude yuvası açık claude=1", owned=["a"], cfg={"review_claude_models": "claude-haiku-5-5@low", "review_slots": "claude=1"})
T("claude yuvası 0", owned=["a"], cfg={"review_claude_models": "claude-haiku-5-5@low", "review_slots": "claude=0,evren=1"}, evren=EV2)
T("claude açık ve evren", owned=["a", "b"], evren=EV2, cfg={"review_claude_models": "claude-haiku-5-5@low", "review_slots": "claude=1,evren=1"})

# ── agy / copilot kullanım blokları ──
AGY_USAGE = lambda left, reset: {"available": True, "stale": False, "entries": [   # noqa: E731
    {"label": "Gemini Models — Weekly", "percent": left, "detail": "Resets " + iso(reset)},
    {"label": "Gemini Models — Five Hour", "percent": 80, "detail": "Resets " + iso(NOW + 3600)}]}
T("agy havuz kapalı blok konur", owned=["a"], agy=AGY2, usage={"agy": AGY_USAGE(0, NOW + 7200)}, hist=HS())
T("agy havuz açık blok kalkar", owned=["a"], agy=AGY2, usage={"agy": AGY_USAGE(50, NOW + 7200)},
  hist=HS(blocks={"agy/gemini-3-flash": {"until": NOW + 5000, "set_at": NOW - 2000, "reason": "r"}}))
T("agy blok taze korunur", owned=["a"], agy=AGY2, usage={"agy": AGY_USAGE(50, NOW + 7200)},
  hist=HS(blocks={"agy/gemini-3-flash": {"until": NOW + 5000, "set_at": NOW - 100, "reason": "r"}}))
T("agy kullanım bayat", owned=["a"], agy=AGY2, usage={"agy": {"available": True, "stale": True, "entries": AGY_USAGE(0, NOW + 7200)["entries"]}})
T("agy kullanım yok", owned=["a"], agy=AGY2, usage={})
T("agy kullanım kullanılamaz", owned=["a"], agy=AGY2, usage={"agy": {"available": False, "entries": []}})
T("agy kullanım istisna günlük", owned=["a"], agy=AGY2, usage={"agy": {"raise": "usage boom"}})
T("agy hedefi yok yenileme atlanır", owned=["a"], evren=EV2, usage={"agy": {"raise": "olmamalı"}})
T("agy kayıt boş girdiler", owned=["a"], agy=AGY2, usage={"agy": {"available": True, "stale": False, "entries": []}})
T("agy doğrudan yenile", owned=["a"], agy=AGY2, usage={"agy": AGY_USAGE(0, NOW + 7200)}, hist=HS(),
  steps=[{"fn": "refresh_agy"}, {"fn": "refresh_agy", "now": NOW + 10}])
T("agy bloklu hedef sıradan düşer", owned=["a"], agy=AGY2, evren=["glm-5.3"], hist=HS(blocks={"agy": {"until": NOW + 3000, "set_at": NOW - 10, "reason": "r"}}))
COP_USAGE = lambda pct, detail="530 / 1,500 AIC · resets in 8 days", at=NOW - 60: {"available": True, "stale": False, "at": at, "entries": [   # noqa: E731
    {"label": "Plan (AI Credits)", "percent": pct, "detail": detail}]}
T("copilot eşik aşıldı blok", owned=["a"], cfg={"review_copilot_models": "gpt-5.5", "review_slots": "copilot=1"}, usage={"copilot": COP_USAGE(97)}, hist=HS())
T("copilot eşik altı bizim blok kalkar", owned=["a"], cfg={"review_copilot_models": "gpt-5.5", "review_slots": "copilot=1"}, usage={"copilot": COP_USAGE(40)},
  hist=HS(blocks={"copilot": {"until": NOW + 99999, "set_at": NOW - 99, "reason": "copilot usage_state: %97 kullanıldı"}}))
T("copilot eşik altı koşu engeli kalır", owned=["a"], cfg={"review_copilot_models": "gpt-5.5", "review_slots": "copilot=1"}, usage={"copilot": COP_USAGE(40)},
  hist=HS(blocks={"copilot": {"until": NOW + 99999, "set_at": NOW - 99, "reason": "exceeded your monthly quota"}}))
T("copilot eşik 0 kapalı", owned=["a"], cfg={"review_copilot_models": "gpt-5.5", "review_slots": "copilot=1", "review_copilot_stop_pct": 0}, usage={"copilot": COP_USAGE(99)})
T("copilot kayıt bayat", owned=["a"], cfg={"review_copilot_models": "gpt-5.5", "review_slots": "copilot=1"},
  usage={"copilot": {"available": True, "stale": True, "entries": COP_USAGE(99)["entries"]}})
T("copilot kayıt istisna", owned=["a"], cfg={"review_copilot_models": "gpt-5.5", "review_slots": "copilot=1"}, usage={"copilot": {"raise": "cop boom"}})
T("copilot hedefi yok", owned=["a"], evren=EV2, usage={"copilot": {"raise": "olmamalı"}})
T("copilot detay süre okunamaz", owned=["a"], cfg={"review_copilot_models": "gpt-5.5", "review_slots": "copilot=1"},
  usage={"copilot": COP_USAGE(98, "resets soon")}, hist=HS())
T("copilot doğrudan", owned=["a"], cfg={"review_copilot_models": "gpt-5.5"}, usage={"copilot": COP_USAGE(96, "10 / 100 AIC · resets in 2 hours 30 minutes")},
  hist=HS(), steps=[{"fn": "copilot_info"}, {"fn": "refresh_copilot"}, {"fn": "refresh_copilot", "now": NOW + 5}])

# ── anthropic süzgeci ──
ANT = {"review_anthropic_models": "claude-sonnet-5-5@low,claude-haiku-5-5@high", "review_anthropic_projects": "a,b"}
SP = lambda proj, tokens, rel="T1": {"proj": proj, "prompt_tokens": tokens, "rel": rel}   # noqa: E731
T("anthropic izinli olmayan proje elenir tek iş", owned=["a", "z"], cfg=ANT, hist=HS(), pool=PL(a=PE(), z=PE()))
T("anthropic izinli olmayan proje yuva kipi", owned=["a", "z"], cfg=dict(ANT, review_slots="anthropic=2"), hist=HS(), pool=PL(a=PE(), z=PE()))
T("anthropic izin listesi boş", owned=["a"], cfg=dict(ANT, review_anthropic_projects=""), hist=HS(), evren=["glm-5.3"])
T("anthropic bütçe doldu", owned=["a"], cfg=dict(ANT, review_anthropic_budget_usd=5.0), spend=[SP("a", 3_000_000)], evren=["glm-5.3"])
T("anthropic bütçe altında", owned=["a"], cfg=dict(ANT, review_anthropic_budget_usd=50.0), spend=[SP("a", 1_000_000)])
T("anthropic bütçe sayılamıyor", owned=["a"], cfg=dict(ANT), spend=[{"proj": "a", "rel": "T9", "raw": "{bozuk json\n"}], evren=["glm-5.3"])
T("anthropic bütçe kapalı 0", owned=["a"], cfg=dict(ANT, review_anthropic_budget_usd=0), spend=[SP("a", 9_000_000)])
T("anthropic bütçe uçta tam eşit", owned=["a"], cfg=dict(ANT, review_anthropic_budget_usd=2.5), spend=[SP("a", 1_000_000)], evren=["glm-5.3"])
T("anthropic deneme tamamlandı", owned=["a"], cfg=dict(ANT, review_anthropic_projects="a", review_anthropic_models="claude-sonnet-5-5@low"),
  hist=HS(pair("a", "anthropic/claude-sonnet-5-5@low", fin=NOW - 40 * DAY, start=NOW - 40 * DAY)), evren=["glm-5.3"])
T("anthropic deneme yarım", owned=["a", "b"], cfg=dict(ANT, review_anthropic_projects="a,b", review_anthropic_models="claude-sonnet-5-5@low"),
  hist=HS(pair("a", "anthropic/claude-sonnet-5-5@low", fin=NOW - 40 * DAY, start=NOW - 40 * DAY)), evren=["glm-5.3"])
T("anthropic süzgeç doğrudan", owned=["a"], cfg=dict(ANT, review_anthropic_budget_usd=2.0), spend=[SP("a", 1_000_000), SP("a", 1_000_000, "T2")], hist=HS(),
  pool=PL(a=PE(), z=PE()),
  steps=[{"fn": "anth_excluded"}, {"fn": "anth_trial"}, {"fn": "anth_filter"}, {"fn": "anth_block"}])
T("anthropic süzgeç bütçe yok bos", owned=["a"], cfg=dict(ANT, review_anthropic_budget_usd=500.0), hist=HS(),
  steps=[{"fn": "anth_filter"}, {"fn": "anth_block"}, {"fn": "anth_trial"}])
T("anthropic hedef yoksa süzgeç dokunmaz", owned=["a"], evren=EV2, cfg={"review_anthropic_budget_usd": 0.01}, spend=[SP("a", 5_000_000)], hist=HS(),
  steps=[{"fn": "anth_filter"}])

# ── birikim eşiği ve önbellek ──
OPEN3 = "- [ ] (review a)\n- [ ] (review b)\n- [x] (review c)\n- [ ] (review d)\n"
T("birikim eşiği tek iş", owned=["a", "b"], evren=EV2, cfg={"review_backlog_max": 3}, projects={"a": {"todo": OPEN3}, "b": {}}, pool=PL(a=PE(), b=PE()))
T("birikim eşiği yuva kipi", owned=["a", "b"], evren=EV2, cfg={"review_backlog_max": 3, "review_slots": "evren=2"},
  projects={"a": {"todo": OPEN3}, "b": {}}, pool=PL(a=PE(), b=PE()))
T("birikim odak muaf", owned=["a", "b"], evren=EV2, cfg={"review_backlog_max": 3}, projects={"a": {"todo": OPEN3}, "b": {}}, pool=PL(a=PE(focus=True), b=PE()))
T("birikim kapalı 0", owned=["a"], evren=EV2, cfg={"review_backlog_max": 0}, projects={"a": {"todo": OPEN3}})
T("birikim todo ve rtodo toplanır", owned=["a"], evren=EV2, cfg={"review_backlog_max": 4}, projects={"a": {"todo": "- [ ] (review x)\n- [ ] (review y)\n", "rtodo": "- [ ] (review z)\n  - [ ] (review w)\n"}},
  steps=[{"fn": "backlog", "args": ["a"]}, {"fn": "backlog_skip"}])
T("birikim önbellek 10 dk", owned=["a"], evren=EV2, cfg={"review_backlog_max": 2}, projects={"a": {"todo": OPEN3}}, pool=PL(a=PE()),
  steps=[{"fn": "backlog", "args": ["a"], "clock": NOW},
         {"fn": "write", "args": ["@ROOT@/proj/a/TODO.md", ""], "clock": NOW + 100},
         {"fn": "backlog", "args": ["a"], "clock": NOW + 599},
         {"fn": "backlog", "args": ["a"], "clock": NOW + 600},
         {"fn": "backlog", "args": ["a"], "clock": NOW + 700}])
T("birikim klasör yok sıfır", owned=["a"], evren=EV2, cfg={"review_backlog_max": 1}, projects={"a": None}, pool=PL(a=PE()),
  steps=[{"fn": "backlog", "args": ["a"]}, {"fn": "backlog", "args": ["bilinmeyen"]}])
T("birikim önbellek tick üzerinden", owned=["a", "b"], evren=EV2, cfg={"review_backlog_max": 3}, projects={"a": {"todo": OPEN3}, "b": {}}, pool=PL(a=PE(), b=PE()),
  steps=[{"fn": "tick", "now": NOW, "clock": NOW}, {"fn": "write", "args": ["@ROOT@/proj/a/TODO.md", ""]},
         {"fn": "tick", "now": NOW + 50, "clock": NOW + 50}, {"fn": "tick", "now": NOW + 700, "clock": NOW + 700}])

# ── proje hazırlığı ──
T("klasör yok proje atlanır", owned=["a", "b"], evren=EV2, projects={"a": None, "b": {}}, pool=PL(a=PE(), b=PE()))
T("klasör yok yuva kipi", owned=["a", "b"], evren=EV2, cfg={"review_slots": "evren=2"}, projects={"a": None, "b": {}}, pool=PL(a=PE(), b=PE()))
T("hepsinin klasörü yok", owned=["a"], evren=EV2, projects={"a": None})
T("yerel kopya temiz ve uzak ilerler", owned=["r"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}},
  projects={"r": {"bare": True, "ahead": True}}, pool=PL(r=PE()))
T("yerel kopya kirli", owned=["r", "z"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}},
  projects={"r": {"bare": True, "dirty": True}, "z": {}}, pool=PL(r=PE(), z=PE()), steps=STEPS2)
T("yerel kopya ff başarısız", owned=["r", "z"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}},
  projects={"r": {"bare": True, "diverge": True}, "z": {}}, pool=PL(r=PE(), z=PE()))
T("yerel kopya hata günlüğü saatte bir", owned=["r", "z"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}},
  projects={"r": {"bare": True, "dirty": True}, "z": {}}, pool=PL(r=PE(), z=PE()),
  steps=[{"fn": "tick", "now": NOW, "clock": NOW}, {"fn": "tick", "now": NOW + 3599, "clock": NOW + 3599}, {"fn": "tick", "now": NOW + 3600, "clock": NOW + 3600}])
T("yerel kopya dizin yok", owned=["r"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/yok"}},
  projects={"r": None}, pool=PL(r=PE()))
T("uzak where=local ama yol git değil", owned=["r"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}},
  projects={"r": {}}, pool=PL(r=PE()))
T("uzak where=off cwd bos", owned=["r"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "off", "local": ""}}, projects={"r": None}, pool=PL(r=PE()))
T("uzak remote evren dışı hedef mod elenir", owned=["r", "z"], agy=AGY2, evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "remote"}},
  projects={"r": None, "z": {}}, pool=PL(r=PE(), z=PE()))
T("uzak remote evren hedefi hazır", owned=["r"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "remote"}}, projects={"r": None}, pool=PL(r=PE()))
T("uzak remote hazır değil", owned=["r", "z"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "remote"}}, remote_ready={"r": [False, "host stale"]},
  projects={"r": None, "z": {}}, pool=PL(r=PE(), z=PE()))
T("uzak remote yuva kipi mod elenir", owned=["r"], agy=AGY2, evren=["glm-5.3"], cfg={"review_slots": "agy=1,evren=1"}, remote={"r": {"host": "h1", "where": "remote"}},
  projects={"r": None}, pool=PL(r=PE()))
T("uzak remote yuva kipi hazır değil", owned=["r", "z"], evren=["glm-5.3"], cfg={"review_slots": "evren=2"}, remote={"r": {"host": "h1", "where": "remote"}},
  remote_ready={"r": [False, "gate closed"]}, projects={"r": None, "z": {}}, pool=PL(r=PE(), z=PE()))
T("uzak head boş yerel head dolu", owned=["r", "a"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "remote"}}, projects={"r": None, "a": {"git": True}},
  hist=HS(pair("r", "evren/glm-5.3", fin=NOW - 30 * DAY, start=NOW - 30 * DAY, head="@HEAD:a@"), pair("a", "evren/glm-5.3", fin=NOW - 30 * DAY, start=NOW - 30 * DAY, head="@HEAD:a@")),
  pool=PL(r=PE(), a=PE()))
T("hazırlık doğrudan işlevler", owned=["r"], evren=["glm-5.3"], remote={"r": {"host": "h1", "where": "local", "local": "@ROOT@/proj/r"}}, projects={"r": {"bare": True}},
  steps=[{"fn": "review_cwd", "args": ["r"]}, {"fn": "prepare", "args": ["r"]}, {"fn": "prepare", "args": ["yok"]}, {"fn": "head_of", "args": ["r"]},
         {"fn": "ready", "args": ["r", "evren/glm-5.3"]}])
T("hazırlık doğrudan uzak", owned=["r"], evren=["glm-5.3"], agy=AGY2, remote={"r": {"host": "h1", "where": "remote"}}, projects={"r": None},
  steps=[{"fn": "ready", "args": ["r", "agy/gemini-3-flash"]}, {"fn": "ready", "args": ["r", "evren/glm-5.3"]}, {"fn": "head_of", "args": ["r"]}])

# ── start_job sonuçları ──
T("başlatma başarısız tek iş", owned=["a"], evren=EV2, start={"*": {"ok": False, "error": "başka bir review çalışıyor"}})
T("başlatma başarısız hata yok", owned=["a"], evren=EV2, start={"*": {"ok": False}})
T("başlatma başarısız uzun hata", owned=["a"], evren=EV2, start={"*": {"ok": False, "error": "x" * 400}})

# ── yuva kipi ──
T("yuva kipi her modda bir", owned=["a", "b", "c", "d"], agy=AGY2, evren=EV2, cfg={"review_slots": "agy=1,evren=1"})
T("yuva kipi iki yuva aynı mod", owned=["a", "b", "c"], evren=EV2, cfg={"review_slots": "evren=2"})
T("yuva kipi evren yuvası dolu", owned=["a", "b"], agy=AGY2, evren=EV2, cfg={"review_slots": "agy=1,evren=1"}, active={"x|evren/m": ["evren", 0]})
T("yuva kipi mod 0 kapalı", owned=["a", "b"], agy=AGY2, evren=EV2, cfg={"review_slots": "agy=0,evren=1"})
T("yuva kipi belirtilmeyen mod 1", owned=["a", "b"], agy=AGY2, evren=EV2, cfg={"review_slots": "agy=2"})
T("yuva kipi meşgul proje atlanır", owned=["a", "b"], evren=EV2, cfg={"review_slots": "evren=2"}, active={"a|agy/m": ["agy", 0]})
T("yuva kipi aralık tick başına bir", owned=["a", "b", "c"], agy=AGY2, evren=EV2, cfg={"review_slots": "agy=1,evren=1", "review_min_gap_minutes": 10})
T("yuva kipi başlatma başarısız ilk", owned=["a", "b"], evren=EV2, cfg={"review_slots": "evren=2"}, start={"a|evren/glm-5.3": {"ok": False, "error": "boom"}})
T("yuva kipi hepsi başarısız", owned=["a", "b"], evren=EV2, cfg={"review_slots": "evren=2"}, start={"*": {"ok": False, "error": "boom"}})
T("yuva kipi başarısız ve başarılı", owned=["a", "b", "c"], agy=AGY2, evren=EV2, cfg={"review_slots": "agy=1,evren=1"},
  start={"a|agy/gemini-3-pro-high": {"ok": False, "error": "agy boom"}})
T("yuva kipi iş kayıtlarından dolu sayılır", owned=["a", "b"], evren=EV2, cfg={"review_slots": "evren=1"}, jobs=[{"key": "x|evren/glm-5.3"}])
T("yuva kipi drain", owned=["a"], evren=EV2, cfg={"review_slots": "evren=1", "drain": True})
T("yuva kipi meşgul ama yuva var", owned=["a"], evren=EV2, cfg={"review_slots": "evren=2"}, jobs=[{"key": "x|evren/glm-5.3"}])
T("yuva kipi hedef yok", owned=["a"], cfg={"review_slots": "evren=1"})
T("yuva kipi tüm hedefler taze", owned=["a"], evren=["glm-5.3"], cfg={"review_slots": "evren=1"}, hist=HS(pair("a", "evren/glm-5.3")))
T("yuva kipi birden çok tick", owned=["a", "b", "c"], evren=EV2, cfg={"review_slots": "evren=1"}, steps=STEPS2)
T("yuva kipi aralık ve ikinci mod", owned=["a", "b"], agy=AGY2, evren=EV2, cfg={"review_slots": "agy=1,evren=1", "review_min_gap_minutes": 5},
  hist=HS(pair("z", "evren/glm-5.3", start=NOW - 10000, fin=NOW - 9000)))
T("yuva kipi adil evren slotu", owned=["a", "b", "c"], evren=EV2, cfg={"review_slots": "evren=3"})
T("yuva kipi anthropic izinli", owned=["a", "b"], cfg=dict(ANT, review_slots="anthropic=2"), hist=HS(), pool=PL(a=PE(), b=PE()))
T("yuva kipi anthropic bütçe", owned=["a"], cfg=dict(ANT, review_slots="anthropic=1,evren=1", review_anthropic_budget_usd=1.0), spend=[SP("a", 1_000_000)], evren=["glm-5.3"])
T("yuva kipi birikim ve hazırlanamayan", owned=["a", "b", "c"], evren=EV2, cfg={"review_slots": "evren=3", "review_backlog_max": 3},
  projects={"a": {"todo": OPEN3}, "b": None, "c": {}}, pool=PL(a=PE(), b=PE(), c=PE()))
T("yuva kipi uzak ve yerel karışık", owned=["r", "z"], agy=AGY2, evren=["glm-5.3"], cfg={"review_slots": "agy=1,evren=1"}, remote={"r": {"host": "h1", "where": "remote"}},
  projects={"r": None, "z": {}}, pool=PL(r=PE(), z=PE()))

# ── yerel kopya yardımcıları (review_remote) ──
T("git yardımcıları", projects={"g": {"git": True}, "n": {}, "f": {"file": True}, "b": {"bare": True}},
  steps=[{"fn": "is_git_dir", "args": ["@ROOT@/proj/g"]}, {"fn": "is_git_dir", "args": ["@ROOT@/proj/n"]}, {"fn": "is_git_dir", "args": ["@ROOT@/proj/yok"]},
         {"fn": "is_git_dir", "args": [""]}, {"fn": "is_git_dir", "args": ["@ROOT@/proj/f/dosya"]}, {"fn": "is_git_dir", "args": ["@ROOT@/proj/b"]},
         {"fn": "eligible", "args": ["local", "@ROOT@/proj/g"]}, {"fn": "eligible", "args": ["local", "@ROOT@/proj/n"]}, {"fn": "eligible", "args": ["remote", "@ROOT@/proj/g"]},
         {"fn": "eligible", "args": ["", "@ROOT@/proj/g"]}, {"fn": "eligible", "args": ["local", ""]}])
T("find_local_copy kökler", projects={"g": {"git": True}},
  steps=[{"fn": "write", "args": ["@ROOT@/roots/a/x/dosya", "d"]}, {"fn": "find_local_copy", "args": ["x", ["@ROOT@/roots/a", "@ROOT@/roots/b"]]},
         {"fn": "write", "args": ["@ROOT@/roots/b/y/.git/HEAD", "ref: x"]}, {"fn": "find_local_copy", "args": ["y", ["@ROOT@/roots/a", "@ROOT@/roots/b"]]},
         {"fn": "find_local_copy", "args": ["y", ["@ROOT@/roots/b", "@ROOT@/roots/a"]]}, {"fn": "find_local_copy", "args": ["z", []]},
         {"fn": "write", "args": ["@ROOT@/home/gits/h/.git/HEAD", "ref: x"]}, {"fn": "find_local_copy", "args": ["h", ["~/gits"]]},
         {"fn": "find_local_copy", "args": ["h", ["~"]]}])
T("prepare_copy durumları", projects={"g": {"git": True}, "c": {"bare": True}, "a": {"bare": True, "ahead": True}, "d": {"bare": True, "dirty": True},
                                       "v": {"bare": True, "diverge": True}, "u": {"bare": True, "nobranch": True}, "n": {}},
  steps=[{"fn": "prepare_copy", "args": ["@ROOT@/proj/c"]}, {"fn": "prepare_copy", "args": ["@ROOT@/proj/a"]}, {"fn": "prepare_copy", "args": ["@ROOT@/proj/d"]},
         {"fn": "prepare_copy", "args": ["@ROOT@/proj/v"]}, {"fn": "prepare_copy", "args": ["@ROOT@/proj/u"]}, {"fn": "prepare_copy", "args": ["@ROOT@/proj/g"]},
         {"fn": "prepare_copy", "args": ["@ROOT@/proj/n"]}, {"fn": "prepare_copy", "args": ["@ROOT@/proj/yok"]}])
T("prepare_copy git bulunamaz", projects={"c": {"bare": True}}, steps=[{"fn": "prepare_copy", "args": ["@ROOT@/proj/c"], "nogit": True}])
T("project_head durumları", projects={"g": {"git": True}, "n": {}, "e": {}},
  steps=[{"fn": "project_head", "args": ["@ROOT@/proj/g"]}, {"fn": "project_head", "args": ["@ROOT@/proj/n"]}, {"fn": "project_head", "args": ["@ROOT@/proj/yok"]},
         {"fn": "project_head", "args": [""]}, {"fn": "project_head", "args": ["@ROOT@/proj/g"], "nogit": True}])


if __name__ == "__main__":
    for name, kw in DEFS:
        deliberate = kw.pop("deliberate", None)
        try:
            run_vec(name, kw)
        except SystemExit:
            raise
        except Exception as e:      # noqa: BLE001
            import traceback
            traceback.print_exc()
            raise SystemExit(f"{name}: {type(e).__name__}: {e}")
        if deliberate:
            # Karar 1 (claude=0): Rust claude hedeflerini hiç planlamaz = claude modelleri olmayan ikiz Python koşusu
            run_vec(name + " / ikiz", dict(kw, cfg=dict(kw.get("cfg", {}), review_claude_models="")))
            twin = V.pop()
            V[-1]["deliberate_diff"] = deliberate
            V[-1]["rust_py"] = twin["py"]
    assert len({v["name"] for v in V}) == len(V), "yinelenen ad"
    out = {"now": NOW, "root_len": len(D), "vectors": V}
    path = os.path.join(env.CRATE, "fixtures", "tick.json")
    text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
    if CHECK:
        cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
        if cur != text:
            print("fixtures/tick.json güncel değil")
            sys.exit(1)
    else:
        open(path, "w", encoding="utf-8").write(text)
    print(len(V), "vektör,", NCHECK[0], "adım")
