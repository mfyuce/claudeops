#!/usr/bin/env python3
"""D5 kehaneti (docs/rs-c9.md): GERÇEK `web_review.recover_on_start` + `_adopt` + `_execute(adopt=...)` SAHTE ikililerle.
GERÇEK claude/codex/copilot/agy/ucli CLI'leri ÇALIŞMAZ: PATH yalnız geçici `bin/` dizini (`parity/fake_cli.py` kopyaları); ağ yok.
İki tür vektör:
  proc: Python `run_job` GERÇEK süreci başlatır; iş parçacığı terk edilir (`Abandon` BaseException + izleyici iş parçacıkları
        başlatılmaz = servis çöktü; süreç yaşamaya devam eder); sonra Python `recover_on_start` sahiplenir (kehanet = `post`).
        Rust testi (a) aynı kaydı + kendi başlattığı sahte süreçle kurar, (b) kendi `run_job`ını terk edip başlangıç anlık görüntüsünü
        `pre` ile (iki yönde kayıt biçimi) karşılaştırır; ikisi de kendi `recover_on_start`ını `post` ile karşılaştırır.
  hand: süreçsiz el yapımı kayıt (eski boru yolu, ölü pid + rc dosyası, eksik alanlar, cfg=None, meşgul anahtar...).
Python DEĞİŞMEZ. Çıktı `fixtures/adopt.json`. Kullanım: `PYTHONHASHSEED=0 python3 -I parity/adopt_golden.py [--check]`."""
import json, os, re, shutil, signal, site, subprocess, sys, threading, time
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
BIN = os.path.join(D, "bin")
os.environ["LANG"] = "C.UTF-8"
os.environ["PATH"] = BIN
for k in list(os.environ):
    if k not in KEEP and k not in ("LANG", "PATH"):
        del os.environ[k]
from claudeops import review as rv  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402
from claudeops.providers import ucli_provider as up  # noqa: E402

NOW = 1797000000.5
DEAD_PID = 4000000000          # hiçbir süreç değil (pid_max'ın çok üstünde)
REP = "## R-1 | P2 | a.py:3 | Başlık\nGövde metni var.\n"
REP2 = REP + "\n## R-2 | P3 | b.py | İkinci\nİkinci gövde ğüşiöç.\n"
CLAUDE = lambda r: json.dumps({"type": "result", "result": r, "usage": {"input_tokens": 100, "output_tokens": 50,  # noqa: E731
                                                                      "cache_read_input_tokens": 30, "cache_creation_input_tokens": 5},
                                "duration_ms": 12345, "total_cost_usd": 0.0123})
MODEL = {"agy": "gemini-3-pro-high", "evren": "glm-5.3", "claude": "claude-sonnet-5-5", "codex": "gpt-5.5", "copilot": "gpt-5-mini"}
BIN_OF = {"claude": "claude", "codex": "codex", "copilot": "copilot", "agy": "agy", "evren": "ucli"}
ALL_FLAGS = ["--max-io-mib", "--stream", "--show-reasoning", "--max-context-kib", "--max-read-kib", "--allow-script",
             "--max-compactions", "--max-tool-calls", "--max-wall-secs", "--request-timeout-secs", "--max-output-tokens",
             "--usage-log", "--status-path", "--effort", "--partial-file", "--allow-create-dir"]
AGY_MODELS = ["gemini-3-pro-high", "gemini-3-flash"]
EFFORT_OK = {"low", "medium", "high", "xhigh", "max"}


def ok_out(mode, rep):
    return {"claude": CLAUDE(rep), "evren": json.dumps({"answer": rep})}.get(mode, rep)


S = []


def sc(name, kind, mode, **kw):
    d = dict(name=name, kind=kind, mode=mode, model=kw.pop("model", MODEL[mode]), slug="m1", fake=kw.pop("fake", {}),
             phase=kw.pop("phase", "alive"), timeout_minutes=kw.pop("timeout_minutes", 45), kill_grace=kw.pop("kill_grace", 1.0),
             review_slots=kw.pop("review_slots", "claude=1" if mode == "claude" else ""), claude_auth="subscription",
             real_clock=kw.pop("real_clock", False), cfg_none=kw.pop("cfg_none", False), busy=kw.pop("busy", False),
             pairs=kw.pop("pairs", []), rust=kw.pop("rust", None), keys=["ucli"], flags=ALL_FLAGS, agy_allow="", agy_jail=True)
    assert not kw, kw
    S.append(d)


def beh(mode, **b):
    return {BIN_OF[mode]: b}


def pair(mode="evren", project="proj", slug="m1", files=None, rec=None, model=None):
    return dict(mode=mode, project=project, slug=slug, model=model or MODEL[mode], files=files or {}, rec=rec or {})


def dead(path_ph="@PATH@", mode="evren", slug="m1", **extra):
    """Servis ölmeden önce yazılmış `detached` kaydı, süreç artık yok."""
    return dict(detached=True, report=path_ph, pid=DEAD_PID, proc_start="777",
                target={"mode": mode, "model": MODEL[mode], "slug": slug, "effort": "", "lens": ""}, agy_log_dir="@AGYLOG@", **extra)


# ── süreçli vektörler ────────────────────────────────────────────────────────────────────────────────────────
for m in ("agy", "claude", "codex", "copilot", "evren"):
    lab = {"agy_label": "gemini-3-pro-high"} if m == "agy" else {}
    sc(f"{m} canlı sahiplenme rapor", "proc", m, fake=beh(m, sleep=1.5, stdout=ok_out(m, REP2), **lab))
sc("evren canlı sahiplenme rc1", "proc", "evren", fake=beh("evren", sleep=1.5, stderr="boom: ters", rc=1))
sc("evren canlı sahiplenme ucli akışı", "proc", "evren",
   fake=beh("evren", pre_stdout="", pre_stderr="UnifiedCLI model: düşünüyor\n", sleep=1.5, stdout=json.dumps({"answer": REP})))
sc("claude canlı sahiplenme zaman aşımı", "proc", "claude", fake=beh("claude", sleep=30), timeout_minutes=0, real_clock=True, kill_grace=1.0)
sc("evren canlı SIGTERM yok sayan zaman aşımı", "proc", "evren", fake=beh("evren", ignore_term=True, sleep=4), timeout_minutes=0,
   real_clock=True, kill_grace=0.5)
sc("evren servis kapalıyken bitti", "proc", "evren", phase="finished", fake=beh("evren", stdout=json.dumps({"answer": REP})))
sc("codex servis kapalıyken bitti rc1", "proc", "codex", phase="finished", fake=beh("codex", stdout="", stderr="hata oldu", rc=1))
sc("evren servis kapalıyken sinyalle öldü", "proc", "evren", phase="killed",
   fake=beh("evren", pre_stdout=json.dumps({"answer": REP}), sleep=30))
sc("evren pid yeniden kullanıldı", "proc", "evren", phase="reused",
   fake=beh("evren", pre_stdout=json.dumps({"answer": REP}), sleep=2))

# ── el yapımı vektörler (süreçsiz) ───────────────────────────────────────────────────────────────────────────
EVREN_ANS = json.dumps({"answer": REP2})
sc("eski boru taslak kurtarma", "hand", "evren", pairs=[pair(files={".model.md": REP2})])
sc("eski boru partial kurtarma", "hand", "evren", pairs=[pair(files={".partial.json": json.dumps({"assistant_text": REP})})])
sc("eski boru sohbet kaydından kurtarma", "hand", "evren", pairs=[pair(files={".io.jsonl": "\n".join([
    json.dumps({"ts": 1, "role": "system", "kind": "system", "text": "başladı"}),
    json.dumps({"ts": 2, "role": "assistant", "kind": "delta", "text": "düşünüyorum\n## R-1 | P2 | x.py | Eski\n"}),
    json.dumps({"ts": 3, "role": "assistant", "kind": "delta", "text": "ilk gövde\n\n## R-1 | P1 | y.py | Son başlık\nson gövde"}),
    "bozuk satır", json.dumps({"ts": 4, "role": "tool", "kind": "x", "text": "yok sayılır"})]) + "\n"})])
sc("eski boru bulgu dosyaları kurtarma", "hand", "evren", pairs=[pair(files={".f01.md": REP, ".f02.md": "## R-2 | P3 | b | y\nikinci\n"})])
sc("eski boru kurtarılacak yok", "hand", "evren", pairs=[pair(files={".io.jsonl": json.dumps(
    {"ts": 1, "role": "system", "kind": "system", "text": "başladı"}) + "\n"})])
sc("eski boru rapor dosyası korunur", "hand", "evren", pairs=[pair(files={".md": "elle yazılmış rapor\n", ".model.md": REP})])
sc("eski boru bulgu yok taslağı", "hand", "evren", pairs=[pair(files={".model.md": "BULGU YOK\n"})])
sc("detached ama stdout yok", "hand", "evren", pairs=[pair(rec=dead(), files={".model.md": REP})])
sc("detached bozuk hedef", "hand", "evren", pairs=[pair(rec=dict(dead(), target="bozuk"), files={".stdout": ""})])
sc("cfg yok detached partial", "hand", "evren", cfg_none=True, pairs=[pair(rec=dead(), files={".stdout": json.dumps({"answer": REP}), ".rc": "0"})])
sc("meşgul anahtar atlanır", "hand", "evren", busy=True, pairs=[pair(files={".model.md": REP})])
sc("ölü pid rc0 rapor claude", "hand", "claude", review_slots="claude=1",
   pairs=[pair("claude", rec=dead(mode="claude"), files={".stdout": CLAUDE(REP), ".rc": "0"})])
sc("ölü pid rc dosyası yok", "hand", "evren", pairs=[pair(rec=dead(), files={".stdout": json.dumps({"answer": REP})})])
sc("ölü pid rc1 gövdesiz", "hand", "evren", pairs=[pair(rec=dead(), files={".stdout": "", ".stderr": "çöktü", ".rc": "1"})])
sc("ölü pid rc dosyası bozuk", "hand", "codex", pairs=[pair("codex", rec=dead(mode="codex"), files={".stdout": REP, ".rc": "bozuk"})])
sc("ölü pid ucli akış kaydı ile", "hand", "evren", pairs=[pair(rec=dead(), files={
    ".stdout": json.dumps({"answer": REP}), ".stderr": "UnifiedCLI model: eski\n", ".rc": "0",
    ".io.jsonl": json.dumps({"ts": 1, "role": "system", "kind": "system", "text": "başladı: eski"}) + "\n"})])
sc("iki çift eski boru + ölü pid", "hand", "evren", pairs=[
    pair(files={".model.md": REP}),
    pair("evren", project="proj2", slug="m1", rec=dead(), files={".stdout": json.dumps({"answer": REP}), ".rc": "0"})])
sc("eski boru belirsiz Unicode Python'a bırakılır", "hand", "evren", pairs=[pair(files={".model.md": REP + "漢字 kanji\n"})],
   rust={"deferred": True})


class FakeProv:
    def model_choices(self):
        return AGY_MODELS

    def model_effort_levels(self, m):
        return ["high"] if m.endswith("-high") else []

    def resolve_effort(self, m, req):
        return req


def reasoning(model, level):
    return level if level in EFFORT_OK and model != "gemma-4-31b" else None


class Abandon(BaseException):
    """Servis çöktü: izleyici iş parçacığı SONUÇ yazmadan ölür (`except Exception` yakalamaz)."""


_RealThread = threading.Thread


class NoFollow(_RealThread):
    """Çökmüş servisin kalp atışı/izleyici iş parçacıkları yok."""

    def start(self):
        if (self.name or "").startswith(("review-follow-", "review-hb-")):
            return
        super().start()


class Shim:
    """`wr.time`: yalnız `time()` donuk; gerisi gerçek."""

    def __init__(self, frozen):
        self._f = frozen

    def time(self):
        return NOW

    def __getattr__(self, n):
        return getattr(time, n)


def norm(x, root):
    if isinstance(x, str):
        return x.replace(root, "@ROOT@")
    if isinstance(x, list):
        return [norm(i, root) for i in x]
    if isinstance(x, dict):
        return {k: norm(v, root) for k, v in x.items()}
    return x


def rd(p):
    try:
        return open(p, "rb").read().decode("utf-8", "replace")
    except OSError:
        return None


def reset():
    for sub in ("state", "proj", "bin", "home", "agylogs"):
        shutil.rmtree(os.path.join(D, sub), ignore_errors=True)
    for sub in ("proj", "bin", "home"):
        os.makedirs(os.path.join(D, sub))
    wr._JOBS.clear()
    wr._ACTIVE.clear()
    wr._SWEEPING.clear()


def install(d):
    src = os.path.join(env.CRATE, "parity", "fake_cli.py")
    for n in ("claude", "codex", "copilot", "agy", "ucli"):
        dst = os.path.join(BIN, n)
        shutil.copyfile(src, dst)
        os.chmod(dst, 0o755)
    with open(os.path.join(BIN, "scn.json"), "w", encoding="utf-8") as f:
        json.dump(d["fake"], f)
    cdir = os.path.join(D, "home", ".claude", "claudeops")
    os.makedirs(cdir)
    fd = os.open(os.path.join(cdir, "ucli_api_key"), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    os.write(fd, b"sk-ADOPT-Zz9Yy8Xx7Ww6Vv5Uu4Tt3Ss2\n")
    os.close(fd)


def make_cfg(d):
    cfg = sw.Config()
    cfg.review_slots = d["review_slots"]
    cfg.review_evren_autoscale = "off"
    cfg.review_claude_auth = d["claude_auth"]
    cfg.review_timeout_minutes = d["timeout_minutes"]
    cfg.review_agy_allow = d["agy_allow"]
    cfg.review_agy_jail = d["agy_jail"]
    return cfg


def wait_pids_dead(pids, secs=25.0):
    end = time.time() + secs
    alive = [p for p in pids if os.path.exists(f"/proc/{p}")]
    while alive and time.time() < end:
        time.sleep(0.1)
        alive = [p for p in alive if os.path.exists(f"/proc/{p}")]
    return alive


def hist_norm(h, volatile):
    if not isinstance(h, dict):
        return h
    for rec in (h.get("pairs") or {}).values():
        if isinstance(rec.get("pid"), int) and rec["pid"] != DEAD_PID:
            rec["pid"] = "@PID@"
        if rec.get("proc_start") not in (None, "777", "1"):
            rec["proc_start"] = "@PS@"
    for b in (h.get("blocks") or {}).values():
        b.pop("set_at", None)
    if volatile:
        def z(x):
            if isinstance(x, dict):
                return {k: (0 if (k.endswith("_at") or k in ("seconds", "at")) and isinstance(v, (int, float)) else z(v)) for k, v in x.items()}
            if isinstance(x, list):
                return [z(v) for v in x]
            return x
        h = z(h)
    return h


def find_norm(x):
    if isinstance(x, dict):
        return {k: (0 if k.endswith("_at") and isinstance(v, (int, float)) else find_norm(v)) for k, v in x.items()}
    if isinstance(x, list):
        return [find_norm(v) for v in x]
    return x


SKIP_DIRS = ("agy_home", "claude_cfg")


def collect_tree(base):
    out = {}
    for dp, dns, fns in os.walk(base):
        dns[:] = sorted(n for n in dns if not n.startswith(SKIP_DIRS))
        rel = os.path.relpath(dp, base)
        if rel != ".":
            out[rel + "/"] = ["dir", os.stat(dp).st_mode & 0o777, None]
        for fn in sorted(fns):
            if fn.endswith(".io.jsonl") or fn.endswith(".lock") or fn in ("review_history.json", "findings.json"):
                continue
            fp = os.path.join(dp, fn)
            out[os.path.relpath(fp, base)] = ["file", os.stat(fp).st_mode & 0o777, rd(fp)]
    return out


def io_events(raw, root, volatile):
    evs, hb = [], 0
    for ln in (raw or "").splitlines():
        try:
            e = json.loads(ln)
        except ValueError:
            evs.append([0, "?", "?", ln])
            continue
        t = re.sub(r"pid \d+", "pid @PID@", norm(e["text"], root))
        if t.startswith("çalışıyor:"):
            hb += 1
            continue
        evs.append([0 if volatile else e["ts"], e["role"], e.get("kind"), t])
    return {"events": evs, "hb": 1 if hb else 0}


def snapshot(d, events, n, pids, volatile):
    sd = os.path.join(D, "state", "steward")
    hist = rd(os.path.join(sd, "review_history.json"))
    fnd = rd(os.path.join(sd, "findings.json"))
    io = None
    for dp, dn, fns in os.walk(sd):
        dn.sort()
        for fn in sorted(fns):
            if fn.endswith(".io.jsonl"):
                io = (io or "") + rd(os.path.join(dp, fn))   # tek koşu: tek dosya; çoklu çiftte birleşik
    tree = {}
    for k, v in collect_tree(sd).items():
        if v[2] is not None:
            v[2] = re.sub(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} proje=", "@TS@ proje=", norm(v[2], D))
        tree[k] = v
    evs = sorted(([e, f] for e, f in events), key=lambda x: json.dumps(x, ensure_ascii=False, sort_keys=True))
    return {
        "n": n,
        "history": norm(hist_norm(json.loads(hist), volatile), D) if hist else None,
        "findings": norm(find_norm(json.loads(fnd)), D) if fnd else None,
        "tree": norm(tree, D), "io": io_events(io, D, volatile) if io is not None else None,
        "events": evs,
        "after": {"jobs": sorted(wr._JOBS), "slots": wr.active_slots()},
    }


def pair_target(pr):
    return rv.ReviewTarget(pr["mode"], pr["model"], pr["slug"], "", "")


def build_hand(d, cfg):
    """El yapımı `running` kayıtlar (+ dosyalar). Dönen: {anahtar: yol}."""
    paths = sw.paths_for("default")
    out = {}
    for pr in d["pairs"]:
        t = pair_target(pr)
        path = rv.review_path(paths.reviews, pr["project"], t, NOW, rv.effort_for(cfg, t.mode, t))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        stem = path[:-3]
        rec = {k: (v.replace("@PATH@", path).replace("@AGYLOG@", os.path.join(D, "agylogs")) if isinstance(v, str) else
                   json.loads(json.dumps(v).replace("@PATH@", path).replace("@AGYLOG@", os.path.join(D, "agylogs"))) if isinstance(v, dict) else v)
               for k, v in pr["rec"].items()}
        rv.update_pair(paths, pr["project"], t, status="running", started_at=NOW, finished_at=None, file=None, error=None,
                       label_seen=None, pid=None, head="", manual=False)
        rv.update_pair(paths, pr["project"], t, io_file=stem + ".io.jsonl", **rec)
        for suf, content in pr["files"].items():
            with open(stem + suf, "w", encoding="utf-8", newline="") as f:
                f.write(content)
        out[rv.pair_key(pr["project"], t)] = path
    return out


def start_proc(d, cfg, events):
    """Python `run_job` GERÇEK sahte süreci başlatır; izleyici iş parçacığı terk edilir (servis çöktü)."""
    paths = sw.paths_for("default")
    target = rv.ReviewTarget(d["mode"], d["model"], d["slug"], "", "")
    procs = []

    class H:
        def __init__(self, p):
            self.p, self.pid, self.returncode = p, p.pid, None

        def wait(self, timeout=None):
            raise Abandon()

        def poll(self):
            return self.p.poll()

    def popen(*a, **k):
        p = subprocess.Popen(*a, **k)
        procs.append(p)
        return H(p)
    flags = set(d["flags"])
    kw = dict(now=lambda: NOW, ucli_bin=os.path.join(BIN, "ucli"), agy_bin=None, agy_models=AGY_MODELS, provider=FakeProv(),
              api_key=None, endpoint_fn=lambda: "http://evren.test/v1", supports_flag=lambda b, f: f in flags, lang="tr")
    wr.HEARTBEAT_SECONDS = 100.0
    wr.KILL_GRACE_SECONDS = d["kill_grace"]
    old_hook = threading.excepthook
    threading.excepthook = lambda a: None
    try:
        with mock.patch.object(wr, "_default_popen", popen), mock.patch.object(wr, "project_head", lambda c: ""), \
                mock.patch.object(wr, "copilot_quota_info", lambda t: None), mock.patch.object(up, "reasoning_effort_for", reasoning), \
                mock.patch.object(threading, "Thread", NoFollow):
            r = wr.run_job(paths, cfg, "proj", os.path.join(D, "proj"), target, **kw)
            assert r.get("ok"), r
            r["thread"].join(30)
            assert not r["thread"].is_alive()
    finally:
        threading.excepthook = old_hook
    assert len(procs) == 1
    return procs[0]


def run_one(d):
    reset()
    install(d)
    cfg = make_cfg(d)
    paths = sw.paths_for("default")
    events = []

    def logev(event, *, paths=None, **data):
        data = {k: ("@PID@" if k == "pid" else v) for k, v in data.items()}
        events.append([event, norm(data, D)])
    res = {"pre": None}
    volatile = d["real_clock"]
    proc = None
    keys = {}
    if d["kind"] == "proc":
        with mock.patch.object(sw, "log_event", logev):
            proc = start_proc(d, cfg, events)
        sd = os.path.join(D, "state", "steward")
        pid = proc.pid
        ph = d["phase"]
        end = time.time() + 20      # sahte süreç çağrı günlüğünü yazıp `started` bırakana dek (başlangıç kaydı oturur)
        while not os.path.exists(os.path.join(BIN, "started")) and time.time() < end:
            time.sleep(0.02)
        assert os.path.exists(os.path.join(BIN, "started")), "sahte süreç başlamadı"
        hist = json.loads(rd(os.path.join(sd, "review_history.json")))
        io_raw = ""
        for dp, dn, fns in os.walk(sd):
            dn.sort()
            for fn in fns:
                if fn.endswith(".io.jsonl"):
                    io_raw = rd(os.path.join(dp, fn))
        calls0 = json.loads((rd(os.path.join(BIN, "calls.jsonl")) or "{}").splitlines()[0]) if rd(os.path.join(BIN, "calls.jsonl")) else None
        if calls0:
            calls0 = {"bin": calls0["bin"], "argv": norm(calls0["argv"], D), "vals": norm(calls0["vals"], D)}
        hn = norm(hist_norm(json.loads(json.dumps(hist)), False), D)
        res["pre"] = {"history": hn, "io": io_events(io_raw, D, False), "io_raw": re.sub(r"pid \d+", "pid @PID@", norm(io_raw, D)),
                      "call": calls0}
        if ph == "finished":
            end = time.time() + 20
            while time.time() < end and not any(f.endswith(".rc") for dp, _d, fs in os.walk(sd) for f in fs):
                time.sleep(0.05)
            assert any(f.endswith(".rc") for dp, _d, fs in os.walk(sd) for f in fs), "süreç bitmedi"
            proc.wait(10)
        elif ph == "killed":
            os.killpg(pid, signal.SIGKILL)       # YALNIZ kendi başlattığımız grup
            proc.wait(10)
        elif ph == "reused":
            rv.update_pair(paths, "proj", rv.ReviewTarget(d["mode"], d["model"], d["slug"], "", ""), proc_start="1")
        pids = [pid]
    else:
        keys = build_hand(d, cfg)
        sd = os.path.join(D, "state", "steward")
        hist = json.loads(rd(os.path.join(sd, "review_history.json")))
        files = {}
        for dp, _dn, fns in os.walk(os.path.join(sd, "reviews")):
            for fn in fns:
                fp = os.path.join(dp, fn)
                files[os.path.relpath(fp, sd)] = rd(fp)
        res["pre"] = {"history": norm(hist_norm(json.loads(json.dumps(hist)), False), D), "files": norm(files, D)}
        pids = []
    # ── sahiplenme (Python kehaneti) ──
    wr.KILL_GRACE_SECONDS = d["kill_grace"]
    wr.HEARTBEAT_SECONDS = 100.0
    if d["busy"]:
        for k in keys:
            j = wr._Job(k)
            j.sid = "default"
            wr._JOBS[k] = j
    ctx = [mock.patch.object(sw, "log_event", logev), mock.patch.object(wr, "project_head", lambda c: ""),
           mock.patch.object(wr, "copilot_quota_info", lambda t: None), mock.patch.object(up, "reasoning_effort_for", reasoning)]
    if not d["real_clock"]:
        ctx.append(mock.patch.object(wr, "time", Shim(True)))
    for c in ctx:
        c.start()
    try:
        n = wr.recover_on_start(paths, now=lambda: NOW, cfg=None if d["cfg_none"] else cfg)
        ths = [t for t in threading.enumerate() if t.name.startswith("review-adopt-")]
        for t in ths:
            t.join(90)
            assert not t.is_alive(), "sahiplenen iş parçacığı bitmedi"
    finally:
        for c in reversed(ctx):
            c.stop()
    # kendi başlattığımız süreci/grubu temizle (zombi biçilsin, kalan grup ölsün)
    if proc is not None:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except OSError:
            pass
        try:
            proc.wait(10)
        except Exception:      # noqa: BLE001
            pass
    cl = rd(os.path.join(BIN, "calls.jsonl")) or ""
    calls_n = len([ln for ln in cl.splitlines() if ln.strip()])
    for ln in cl.splitlines():
        pids.append(json.loads(ln)["pid"])
    leaks = wait_pids_dead(sorted(set(pids)))
    post = snapshot(d, events, n, pids, volatile)
    post["calls_n"] = calls_n
    post["leaks"] = leaks
    res["post"] = post
    return res


VEC = []
for d in S:
    try:
        r = run_one(d)
    except Exception as e:      # noqa: BLE001
        import traceback
        traceback.print_exc()
        raise SystemExit(f"{d['name']}: {type(e).__name__}: {e}")
    VEC.append({"name": d["name"], "in": d, "py": r})
assert len({v["name"] for v in VEC}) == len(VEC), "yinelenen ad"
CFG_FIELDS = ("review_max_context_kib", "review_max_read_kib", "review_evren_script", "review_max_compactions", "review_max_tool_calls",
              "review_max_wall_secs", "review_request_timeout_secs", "review_max_output_tokens", "review_evren_effort",
              "review_claude_effort", "review_codex_effort", "review_copilot_effort")
cfg0 = sw.Config()
out = {"now": NOW, "dead_pid": DEAD_PID, "cfg": {k: getattr(cfg0, k) for k in CFG_FIELDS}, "vectors": VEC}
path = os.path.join(env.CRATE, "fixtures", "adopt.json")
text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        for a in sys.argv:
            if a.startswith("--dump="):
                open(a[7:], "w", encoding="utf-8").write(text)
        print("fixtures/adopt.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
from collections import Counter  # noqa: E402
print(len(VEC), "sahiplenme", dict(Counter(
    tuple(sorted({(r.get("status")) for r in ((v["py"]["post"]["history"] or {}).get("pairs") or {}).values()})) for v in VEC)))
