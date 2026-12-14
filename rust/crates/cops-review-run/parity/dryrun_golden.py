#!/usr/bin/env python3
"""D4 kehaneti (docs/rs-c9.md): GERÇEK `web_review.run_job` + `_execute` (BAĞIMSIZ kip: `popen is _default_popen`) SAHTE ikililerle.
GERÇEK claude/codex/copilot/agy/ucli/bwrap ÇALIŞMAZ: PATH yalnız geçici `bin/` dizinidir (`parity/fake_cli.py` kopyaları); ağ yok
(`reasoning_effort_for`/`endpoint`/`copilot_quota_info`/`project_head` yamalı). Python DEĞİŞMEZ. Çıktı `fixtures/dryrun.json`.
Karşılaştırılan: çağrı günlüğü (argv + ortam ADLARI + anahtar UZUNLUĞU; değer asla), review_history.json, findings.json, rapor/hata
günlüğü/usage/ders/agy HOME/claude_cfg ağacı, `.io.jsonl`, `sw.log_event` çağrıları, süreç sızıntısı.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/dryrun_golden.py [--check]`."""
import json, os, shutil, site, signal, subprocess, sys, threading, time
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
TMP = env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
CHECK = "--check" in sys.argv
# çocuk ortamı: yalnız bu adlar (Rust testi aynı adları verir); PATH senaryoda yalnız <D>/bin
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
from claudeops import ucli_client  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402
from claudeops.providers import ucli_provider as up  # noqa: E402

NOW = 1797000000.5
SK = "sk-DRYRUN-" + "Zz9Yy8Xx7Ww6Vv5Uu4Tt3Ss2"       # sahte anahtar; DEĞERİ hiçbir çıktıya girmez
REP = "## R-1 | P2 | a.py:3 | Başlık\nGövde metni var.\n"
REP2 = REP + "\n## R-2 | P3 | b.py | İkinci\nİkinci gövde ğüşiöç.\n"
BODYLESS = "## R-1 | P1 | a.py | b\n\n"
NOFIND = "BULGU YOK\n"
DAILY = "Error: daily_token_limit_exceeded for this key"
USAGE = "You've hit your usage limit. Resets in 2h30m."
RESOURCE = "RESOURCE_EXHAUSTED: Individual quota reached for gemini-3-pro. Resets in 5h10m."
CAP = "model_capacity_exhausted: upstream 503"
ALL_FLAGS = ["--max-io-mib", "--stream", "--show-reasoning", "--max-context-kib", "--max-read-kib", "--allow-script",
             "--max-compactions", "--max-tool-calls", "--max-wall-secs", "--request-timeout-secs", "--max-output-tokens",
             "--usage-log", "--status-path", "--effort", "--partial-file", "--allow-create-dir"]
AGY_MODELS = ["gemini-3-pro-high", "gemini-3-flash"]
MODEL = {"agy": "gemini-3-pro-high", "evren": "glm-5.3", "claude": "claude-sonnet-5-5", "codex": "gpt-5.5",
         "copilot": "gpt-5-mini", "anthropic": "claude-haiku-4-5"}
BIN_OF = {"claude": "claude", "codex": "codex", "copilot": "copilot", "agy": "agy", "evren": "ucli", "anthropic": "ucli"}
EFFORT_OK = {"low", "medium", "high", "xhigh", "max"}
CLAUDE = lambda r, **k: json.dumps({"type": "result", "result": r, "usage": {"input_tokens": 100, "output_tokens": 50,  # noqa: E731
                                                                          "cache_read_input_tokens": 30, "cache_creation_input_tokens": 5},
                                    "duration_ms": 12345, "total_cost_usd": 0.0123, **k})


def ok_out(mode, rep):
    return {"claude": CLAUDE(rep), "evren": json.dumps({"answer": rep}), "anthropic": json.dumps({"answer": rep})}.get(mode, rep)


S = []


def sc(name, mode, fake=None, **kw):
    d = dict(name=name, mode=mode, model=kw.pop("model", MODEL[mode]), slug="m1", effort=kw.pop("effort", ""), lens=kw.pop("lens", ""),
             fake=fake or {}, action=kw.pop("action", "run"), review_slots=kw.pop("review_slots", "claude=1" if mode == "claude" else ""),
             claude_auth=kw.pop("claude_auth", "subscription"), timeout_minutes=kw.pop("timeout_minutes", 45),
             heartbeat=kw.pop("heartbeat", 100.0), kill_grace=kw.pop("kill_grace", 1.0), agy_allow=kw.pop("agy_allow", ""),
             agy_jail=kw.pop("agy_jail", True), keys=kw.pop("keys", ["ucli", "anthropic"]), bwrap=kw.pop("bwrap", False),
             agy_tokens=kw.pop("agy_tokens", False), rustup=kw.pop("rustup", False), flags=kw.pop("flags", ALL_FLAGS),
             cwd_missing=kw.pop("cwd_missing", False), rust=kw.pop("rust", None), io_exact=kw.pop("io_exact", True))
    assert not kw, kw
    S.append(d)


def beh(mode, **b):
    return {BIN_OF[mode] if mode != "agy" else "agy": b}


for m in ("agy", "claude", "codex", "copilot", "evren", "anthropic"):
    lab = {"agy_label": "gemini-3-pro-high"} if m == "agy" else {}
    sc(f"{m} rapor", m, beh(m, stdout=ok_out(m, REP2), stderr="tokens used\n12,345\n" if m == "codex" else "", **lab))
    sc(f"{m} bulgu yok", m, beh(m, stdout=ok_out(m, NOFIND), **lab))
    sc(f"{m} rc1 stderr", m, beh(m, stdout="", stderr="boom: bir şey ters gitti", rc=1, **lab))
    sc(f"{m} zaman aşımı", m, beh(m, sleep=30, **lab), timeout_minutes=0, kill_grace=1.0)
    sc(f"{m} iptal öncesi", m, beh(m, sleep=30, **lab), action="cancel_before")
    sc(f"{m} iptal sırası", m, beh(m, pre_stdout=ok_out(m, REP) if m not in ("claude", "evren", "anthropic") else "", sleep=30, **lab),
       action="cancel_during")

sc("evren SIGTERM yok sayan iptal", "evren", beh("evren", pre_stdout="", ignore_term=True, sleep=4), action="cancel_during", kill_grace=0.5)
sc("claude SIGTERM yok sayan zaman aşımı", "claude", beh("claude", ignore_term=True, sleep=4), timeout_minutes=0, kill_grace=0.5)
sc("claude günlük limit", "claude", beh("claude", stderr=DAILY, rc=1))
sc("codex günlük limit", "codex", beh("codex", stderr=DAILY, rc=1))
sc("codex kullanım limiti", "codex", beh("codex", stderr=USAGE, rc=1))
sc("copilot kullanım limiti banner rc0", "copilot", beh("copilot", stdout=USAGE, rc=0))
sc("evren kota doldu", "evren", beh("evren", stdout=json.dumps({"error": RESOURCE}), rc=1))
sc("evren kapasite 429", "evren", beh("evren", stdout=json.dumps({"error": CAP}), rc=1))
sc("evren gövdesiz rapor ders", "evren", beh("evren", stdout=json.dumps({"answer": BODYLESS})))
sc("evren sağlayıcı hatası ders yok", "evren", beh("evren", stdout=json.dumps({"error": "502 Bad Gateway from upstream"}), rc=1))
sc("evren kısa hata ders yazılır", "evren", beh("evren", stdout=json.dumps({"error": "tool loop exceeded"}), rc=1))
sc("evren taslak kurtarılır", "evren", beh("evren", stdout=json.dumps({"error": "x"}), rc=1, draft=REP2))
sc("evren partial dosyası", "evren", beh("evren", stdout="", rc=1, partial=json.dumps({"assistant_text": REP})))
sc("evren bulgu dosyaları", "evren", beh("evren", stdout="", rc=1, findings=[[2, "## R-2 | P3 | b | y\nikinci\n"], [1, REP]]))
sc("evren sır maskelenir", "evren", beh("evren", stdout=json.dumps({"answer": REP + "anahtar " + SK + "\n"}), stderr="stderr " + SK))
sc("evren bayrak desteği yok", "evren", beh("evren", stdout=json.dumps({"answer": REP})), flags=["--max-io-mib", "--usage-log"])
sc("evren effort ve lens", "evren", beh("evren", stdout=json.dumps({"answer": REP})), effort="high", lens="dry")
sc("evren bilinmeyen mercek", "evren", beh("evren", stdout=json.dumps({"answer": REP})), lens="nope")
sc("evren kalp atışı", "evren", beh("evren", sleep=1.3, stdout=json.dumps({"answer": REP})), heartbeat=0.4)
sc("evren cwd yok", "evren", beh("evren", stdout=json.dumps({"answer": REP})), cwd_missing=True)
sc("evren anahtar yok", "evren", beh("evren", stdout=json.dumps({"answer": REP})), keys=["anthropic"])
sc("anthropic anahtar yok", "anthropic", beh("anthropic", stdout=json.dumps({"answer": REP})), keys=["ucli"])
sc("claude api kimliği", "claude", beh("claude", stdout=CLAUDE(REP)), claude_auth="api")
sc("claude api anahtar yok", "claude", beh("claude", stdout=CLAUDE(REP)), claude_auth="api", keys=["ucli"])
sc("claude bozuk usage istisnası", "claude", beh("claude", stdout=json.dumps({"type": "result", "result": REP, "usage": {"input_tokens": 1},
                                                                         "duration_ms": "abc"})))
sc("agy izin kapalı", "agy", beh("agy", stdout=REP), agy_allow="off")
sc("agy bwrap yok", "agy", beh("agy", stdout=REP, agy_label="gemini-3-pro-high"), agy_tokens=True, rustup=True)
sc("agy bwrap kafesi", "agy", {"agy": {"stdout": REP, "agy_label": "gemini-3-pro-high"}}, bwrap=True, agy_tokens=True)
sc("agy etiket uyuşmaz", "agy", beh("agy", stdout=REP, agy_label="gemini-3-flash"))
sc("agy model listede yok", "agy", beh("agy", stdout=REP), model="gemini-yok")
sc("tek iş kilidi meşgul", "evren", beh("evren", sleep=1.5, stdout=json.dumps({"answer": REP})), action="busy_second")
sc("yuva kipi aynı proje meşgul", "evren", beh("evren", sleep=1.5, stdout=json.dumps({"answer": REP})), action="busy_second",
   review_slots="evren=2")
sc("claude kapalı (0 yuva) Rust sertleştirmesi", "claude", beh("claude", stdout=CLAUDE(REP)), review_slots="",
   rust={"busy": "claude kapalı (0 yuva)"})
sc("evren belirsiz Unicode Python'a bırakılır", "evren", beh("evren", stdout=json.dumps({"answer": REP + "漢字 kanji\n"})),
   rust={"left_to_python": True})
sc("evren belirsiz Unicode stderr akışı", "evren", beh("evren", stdout=json.dumps({"answer": REP}),
                                                       stderr="UnifiedCLI model: 漢字 düşünüyor\n"),
   rust={"left_to_python": True})


class FakeProv:
    def model_choices(self):
        return AGY_MODELS

    def model_effort_levels(self, m):
        return ["high"] if m.endswith("-high") else []

    def resolve_effort(self, m, req):
        return req


def reasoning(model, level):
    return level if level in EFFORT_OK and model != "gemma-4-31b" else None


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


def install(d):
    names = {"claude", "codex", "copilot", "agy", "ucli"} | ({"bwrap"} if d["bwrap"] else set())
    src = os.path.join(env.CRATE, "parity", "fake_cli.py")
    for n in names:
        dst = os.path.join(BIN, n)
        shutil.copyfile(src, dst)
        os.chmod(dst, 0o755)
    with open(os.path.join(BIN, "scn.json"), "w", encoding="utf-8") as f:
        json.dump(d["fake"], f)
    cdir = os.path.join(D, "home", ".claude", "claudeops")
    os.makedirs(cdir)
    for k, fn in (("ucli", "ucli_api_key"), ("anthropic", "anthropic_review_key")):
        if k in d["keys"]:
            fd = os.open(os.path.join(cdir, fn), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            os.write(fd, (SK + "\n").encode())
            os.close(fd)
    if d["agy_tokens"]:
        td = os.path.join(D, "home", ".gemini", "antigravity-cli")
        os.makedirs(td)
        for n in ("antigravity-oauth-token", "installation_id"):
            open(os.path.join(td, n), "w").write("tok-" + n)
    if d["rustup"]:
        os.makedirs(os.path.join(D, "home", ".rustup", "toolchains"))


def make_cfg(d):
    cfg = sw.Config()
    cfg.review_slots = d["review_slots"]
    cfg.review_evren_autoscale = "off"
    cfg.review_claude_auth = d["claude_auth"]
    cfg.review_timeout_minutes = d["timeout_minutes"]
    cfg.review_agy_allow = d["agy_allow"]
    cfg.review_agy_jail = d["agy_jail"]
    return cfg


CFG_FIELDS = ("review_max_context_kib", "review_max_read_kib", "review_evren_script", "review_max_compactions", "review_max_tool_calls",
              "review_max_wall_secs", "review_request_timeout_secs", "review_max_output_tokens", "review_evren_effort",
              "review_claude_effort", "review_codex_effort", "review_copilot_effort")


def wait_pids_dead(pids, secs=20.0):
    end = time.time() + secs
    alive = [p for p in pids if os.path.exists(f"/proc/{p}")]
    while alive and time.time() < end:
        time.sleep(0.1)
        alive = [p for p in alive if os.path.exists(f"/proc/{p}")]
    return alive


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


def run_one(i, d):
    reset()
    install(d)
    cwd = os.path.join(D, "proj") if not d["cwd_missing"] else os.path.join(D, "proj-yok")
    cfg = make_cfg(d)
    paths = sw.paths_for("default")
    target = rv.ReviewTarget(d["mode"], d["model"], d["slug"], d["effort"], d["lens"])
    gate = threading.Event()
    if d["action"] != "cancel_before":
        gate.set()

    def gated(*a, **k):
        gate.wait(30)
        return subprocess.Popen(*a, **k)
    events = []

    def logev(event, *, paths=None, **data):
        events.append([event, norm({k: v for k, v in data.items()}, D)])
    flags = set(d["flags"])
    wr.HEARTBEAT_SECONDS = d["heartbeat"]
    wr.KILL_GRACE_SECONDS = d["kill_grace"]
    kw = dict(now=lambda: NOW, ucli_bin=os.path.join(BIN, "ucli"), agy_bin=None, agy_models=AGY_MODELS, provider=FakeProv(),
              api_key=None, endpoint_fn=lambda: "http://evren.test/v1", supports_flag=lambda b, f: f in flags, lang="tr")
    with mock.patch.object(wr, "_default_popen", gated), mock.patch.object(wr, "project_head", lambda c: ""), \
            mock.patch.object(wr, "copilot_quota_info", lambda t: None), mock.patch.object(sw, "log_event", logev), \
            mock.patch.object(up, "reasoning_effort_for", reasoning):
        r = wr.run_job(paths, cfg, "proj", cwd, target, **kw)
        r2 = None
        if r.get("ok"):
            if d["action"] == "cancel_before":
                assert wr.cancel_key(r["key"]) is True
                gate.set()
            elif d["action"] == "cancel_during":
                end = time.time() + 30
                while not os.path.exists(os.path.join(BIN, "started")) and time.time() < end:
                    time.sleep(0.02)
                assert os.path.exists(os.path.join(BIN, "started")), "sahte süreç başlamadı"
                assert wr.cancel_key(r["key"]) is True
            elif d["action"] == "busy_second":
                time.sleep(0.3)
                t2 = rv.ReviewTarget(d["mode"], d["model"], "m2", "", "")
                same = d["review_slots"] != ""
                r2 = wr.run_job(paths, cfg, "proj" if same else "proj2", cwd, t2, **kw)
            r["thread"].join(60)
            assert not r["thread"].is_alive(), "koşu iş parçacığı bitmedi"
    root = D
    calls = []
    cl = rd(os.path.join(BIN, "calls.jsonl")) or ""
    pids = []
    for ln in cl.splitlines():
        e = json.loads(ln)
        pids.append(e.pop("pid"))
        calls.append(norm(e, root))
    leaks = wait_pids_dead(pids)

    def hist_norm(h):
        if not isinstance(h, dict):
            return h
        for rec in (h.get("pairs") or {}).values():
            if isinstance(rec.get("pid"), int):
                rec["pid"] = "@PID@"
            if "proc_start" in rec:
                rec["proc_start"] = "@PS@"
        for b in (h.get("blocks") or {}).values():
            b.pop("set_at", None)
        return h

    def find_norm(x):
        if isinstance(x, dict):
            return {k: (0 if k.endswith("_at") and isinstance(v, (int, float)) else find_norm(v)) for k, v in x.items()}
        if isinstance(x, list):
            return [find_norm(v) for v in x]
        return x
    sd = os.path.join(D, "state", "steward")
    hist = rd(os.path.join(sd, "review_history.json"))
    fnd = rd(os.path.join(sd, "findings.json"))
    io = None
    for dp, _dn, fns in os.walk(sd):
        for fn in fns:
            if fn.endswith(".io.jsonl"):
                io = rd(os.path.join(dp, fn))
    iores = None
    if io is not None:
        evs, hb = [], 0
        for ln in io.splitlines():
            e = json.loads(ln)
            e["text"] = norm(e["text"], root)
            import re
            e["text"] = re.sub(r"pid \d+", "pid @PID@", e["text"])
            if e["text"].startswith("çalışıyor:"):
                hb += 1
                continue
            evs.append([e["ts"], e["role"], e.get("kind"), e["text"]])
        # stdout/stderr AYRI iş parçacığında izlenir: iki akış da doluysa olay sırası yarışa bağlıdır (çoklu küme sıralı saklanır);
        # kalp atışı SAYISI zamanlamaya bağlıdır (yalnız var/yok saklanır)
        fk = d["fake"].values()
        two = any(b.get("stdout") or b.get("pre_stdout") for b in fk) and any(b.get("stderr") or b.get("pre_stderr") for b in fk)
        if two:
            evs.sort(key=lambda e: json.dumps(e, ensure_ascii=False))
        iores = {"events": evs, "hb": 1 if hb else 0}
    tree = {}
    if os.path.isdir(sd):
        for k, v in collect_tree(sd).items():
            if v[2] is not None:
                import re as _re
                v[2] = _re.sub(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} proje=", "@TS@ proje=", norm(v[2], root))
            tree[k] = v
    ret = lambda x: None if x is None else {"ok": bool(x.get("ok")), "busy": bool(x.get("busy")), "error": norm(x.get("error"), root)}  # noqa: E731
    res = {
        "ret": ret(r), "ret2": ret(r2), "calls": calls,
        "history": norm(hist_norm(json.loads(hist)), root) if hist else None,
        "findings": norm(find_norm(json.loads(fnd)), root) if fnd else None,
        "tree": norm(tree, root), "io": iores, "events": events,
        "after": {"jobs": sorted(wr._JOBS), "slots": wr.active_slots(), "locked": wr._REVIEW_LOCK.locked()},
        "leaks": leaks,
    }
    return res


VEC = []
for i, d in enumerate(S):
    try:
        res = run_one(i, d)
    except Exception as e:      # noqa: BLE001
        import traceback
        traceback.print_exc()
        raise SystemExit(f"{d['name']}: {type(e).__name__}: {e}")
    VEC.append({"name": d["name"], "in": d, "py": res})
assert len({v["name"] for v in VEC}) == len(VEC), "yinelenen ad"
cfg0 = sw.Config()
out = {"now": NOW, "sk": "sk-DRYRUN-", "cfg": {k: getattr(cfg0, k) for k in CFG_FIELDS}, "vectors": VEC}
path = os.path.join(env.CRATE, "fixtures", "dryrun.json")
text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        print("fixtures/dryrun.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
from collections import Counter  # noqa: E402
print(len(VEC), "kuru koşu", dict(Counter((v["py"]["history"] or {"pairs": {}}).get("pairs", {}).get("proj|%s/m1" % v["in"]["mode"], {}).get("status") for v in VEC)))
