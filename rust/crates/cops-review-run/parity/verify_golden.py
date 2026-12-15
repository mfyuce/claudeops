#!/usr/bin/env python3
"""D5 kehaneti (docs/rs-c9.md): GERÇEK `web_review.self_verify` / `_self_verify_run` / `_self_verify_fail` / `recover_self_verify` /
`verify_busy` SAHTE doğrulayıcı ikilisiyle. GERÇEK claude/codex/agy/ucli ÇALIŞMAZ (PATH yalnız geçici `bin/`; `parity/fake_cli.py`
kopyaları), ağ yok, abonelik/kota yanmaz. Python DEĞİŞMEZ. Çıktı `fixtures/verify.json`: dönüş, `findings.json`, `log_event` çağrıları,
çağrı günlüğü (argv + ortam ADLARI + anahtar UZUNLUĞU), süreç sızıntısı.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/verify_golden.py [--check]`."""
import json, os, re, shutil, site, sys, threading, time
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
SK = "sk-VERIFY-" + "Zz9Yy8Xx7Ww6Vv5Uu4Tt3Ss2"       # sahte anahtar; DEĞERİ hiçbir çıktıya girmez
REP2 = ("## R-1 | P2 | a.py:3 | Başlık bir\nGövde metni var.\n\n## R-2 | P3 | b.py | İkinci bulgu\nİkinci gövde ğüşiöç.\n"
        "\n## R-3 | P1 | c.py:9 | Üçüncü bulgu\nÜçüncü gövde.\n")
CLAUDE_FILE = "reviews/proj/claude/claude-sonnet-5-5/default/20261211144000/20261211144000.md"
EVREN_FILE = "reviews/proj/evren/glm-5.3/default/20261211144000/20261211144000.md"
EFFORT_OK = {"low", "medium", "high", "xhigh", "max"}


class FakeProv:
    def model_choices(self):
        return ["gemini-3-pro-high", "gemini-3-flash"]

    def model_effort_levels(self, m):
        return ["high"] if m.endswith("-high") else []

    def resolve_effort(self, m, req):
        return req


def V(fid, verdict, reason):
    return f"{rv.VERDICT_MARK} {fid} {verdict} {reason}\n"


S = []


def sc(name, **kw):
    d = dict(name=name, provider=kw.pop("provider", "claude"), model=kw.pop("model", ""), lang=kw.pop("lang", "tr"),
             effort=kw.pop("effort", ""), review_file=kw.pop("review_file", EVREN_FILE), tries=kw.pop("tries", {}),
             states=kw.pop("states", {}), fake=kw.pop("fake", None), action=kw.pop("action", "run"), timeout=kw.pop("timeout", 900.0),
             cwd_missing=kw.pop("cwd_missing", False), keys=kw.pop("keys", True), no_bin=kw.pop("no_bin", False),
             codex_models=kw.pop("codex_models", ""), evren_models=kw.pop("evren_models", "glm-5.3"), agy_models=kw.pop("agy_models", "gemini-3-pro-high"),
             rows_n=kw.pop("rows_n", None), seed=kw.pop("seed", None), jobs=kw.pop("jobs", []), agy_allow=kw.pop("agy_allow", ""))
    assert not kw, kw
    S.append(d)


# fake: ids (sıralı kimlikler) -> {ikili: davranış}
def lines(*vs):
    return lambda ids: {"default": {"stdout": "Düşünüyorum.\n" + "".join(V(ids[i], v, r) for i, v, r in vs)}}


sc("claude üç karar", fake=lines((0, "verified", "kodda var"), (1, "refuted", "koda aykırı"), (2, "unclear", "emin değilim")))
sc("claude iki karar biri eksik", fake=lines((0, "verified", "kodda var"), (2, "refuted", "yok")))
sc("claude karar yok", fake=lambda ids: {"default": {"stdout": "bir şey demedim\n"}})
sc("claude rc1", fake=lambda ids: {"default": {"stdout": "", "stderr": "çöktü", "rc": 1}})
sc("claude rc1 yarım karar satırı", fake=lambda ids: {"default": {"stdout": V(ids[0], "verified", "x"), "rc": 3}})
sc("claude zaman aşımı", fake=lambda ids: {"default": {"sleep": 30}}, timeout=1.0)
sc("claude ikili yok", fake=lambda ids: {}, no_bin=True)
sc("claude deneme sayacı dolar", tries={0: 2, 1: 2}, fake=lambda ids: {"default": {"stdout": "karar yok\n"}})
sc("claude deneme sayacı dolar uzun neden", tries={0: 2}, fake=lines((1, "verified", "tamam")))
sc("claude aynı model doğruladı", review_file=CLAUDE_FILE, fake=lines((0, "verified", "var"), (1, "refuted", "yok"), (2, "verified", "var")))
sc("claude bilinmeyen kimlik ve uzun gerekçe", fake=lambda ids: {"default": {"stdout": V("f_yok_000000000000", "verified", "x") +
                                                                          V(ids[0], "verified", "u" * 700) + V(ids[1], "bilinmez", "z")}})
sc("claude kod bloğu içi karar sayılmaz", fake=lambda ids: {"default": {"stdout": "```\n" + V(ids[0], "verified", "blok içi") + "```\n" +
                                                                            V(ids[1], "refuted", "gerçek")}})
sc("claude ingilizce istem ve effort", lang="en", effort="high", fake=lines((0, "verified", "ok"), (1, "verified", "ok"), (2, "verified", "ok")))
sc("claude kimliksiz bulgu durumu", states={1: "approved"}, fake=lines((0, "verified", "ok"), (2, "verified", "ok")))
sc("hiçbiri doğrulanabilir değil", states={0: "approved", 1: "rejected", 2: "exported"}, fake=lambda ids: {})
sc("codex doğrulayıcı", provider="codex", model="gpt-5.5", fake=lines((0, "verified", "ok"), (1, "refuted", "no"), (2, "verified", "ok")))
sc("evren doğrulayıcı", provider="evren", fake=lines((0, "verified", "ok"), (1, "unclear", "belki"), (2, "refuted", "yok")))
sc("evren anahtar yok", provider="evren", keys=False, fake=lambda ids: {})
sc("evren meşgul", provider="evren", jobs=["proj2|evren/m1"], fake=lambda ids: {})
sc("agy doğrulayıcı", provider="agy", fake=lines((0, "verified", "ok"), (1, "verified", "ok"), (2, "refuted", "no")))
sc("agy izin kapalı", provider="agy", agy_allow="off", fake=lines((0, "verified", "ok"), (1, "verified", "ok"), (2, "refuted", "no")))
sc("doğrulayıcı modeli yok", provider="codex", codex_models="", fake=lambda ids: {})
sc("klasör yok", cwd_missing=True, fake=lambda ids: {})
sc("satır yok", rows_n=0, fake=lambda ids: {})
sc("proje başına tek canlı doğrulama", action="twice", fake=lambda ids: {"default": {"sleep": 1.5, "stdout": V(ids[0], "verified", "ok")}})
sc("açılışta kurtarma", action="recover", seed="stuck", fake=lambda ids: {})
sc("açılışta kurtarma deneme dolar", action="recover", seed="stuck_full", fake=lambda ids: {})
sc("açılışta kurtarma canlı iş parçacığı korunur", action="recover_live", seed="stuck",
   fake=lambda ids: {"default": {"sleep": 1.5, "stdout": V(ids[0], "verified", "ok")}})


def reset():
    for sub in ("state", "proj", "bin", "home"):
        shutil.rmtree(os.path.join(D, sub), ignore_errors=True)
    for sub in ("proj", "bin", "home"):
        os.makedirs(os.path.join(D, sub))
    with wr._SELF_VERIFY_LOCK:
        wr._SELF_VERIFY.clear()
        wr._SELF_VERIFY_RESERVED.clear()
    wr._JOBS.clear()
    wr._ACTIVE.clear()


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


def find_norm(x):
    if isinstance(x, dict):
        return {k: (0 if k.endswith("_at") and isinstance(v, (int, float)) else find_norm(v)) for k, v in x.items()}
    if isinstance(x, list):
        return [find_norm(v) for v in x]
    return x


def wait_pids_dead(pids, secs=20.0):
    end = time.time() + secs
    alive = [p for p in pids if os.path.exists(f"/proc/{p}")]
    while alive and time.time() < end:
        time.sleep(0.1)
        alive = [p for p in alive if os.path.exists(f"/proc/{p}")]
    return alive


def seed(d, paths):
    """`findings.json` tohumu: 3 bulgu (R-1 P2, R-2 P3, R-3 P1) `new`; sonra senaryo ayarları."""
    review_file = os.path.join(D, "state", "steward", d["review_file"])
    rv.add_findings(paths, "proj", review_file, rv.parse_findings(REP2))
    data = rv.load_findings(paths)
    ids = sorted(data, key=lambda k: data[k]["ref"])
    for i, st in d["states"].items():
        data[ids[int(i)]]["state"] = st
    for i, n in d["tries"].items():
        data[ids[int(i)]]["verify_tries"] = n
    if d["seed"] in ("stuck", "stuck_full"):
        # başka projede (proj2) takılı `verify_sent` self + remote; proj'un 0. bulgusu da self (canlı iş parçacığı vakasında korunur)
        for k, (proj, sess, tries) in enumerate([("proj2", "self", 2 if d["seed"] == "stuck_full" else 0),
                                                 ("proj2", "remote", 0), ("proj3", "self", 1)]):
            fid = f"f_{k:012d}"
            data[fid] = dict(project=proj, ref="R-9", severity="P3", where="z.py", title=f"takılı {k}", state="verify_sent",
                             verify_session=sess, verify_sent_at=NOW, verify_baseline="", verify_tries=tries, review_file=review_file)
    rv.save_findings(paths, data)
    return ids


def run_one(d):
    reset()
    src = os.path.join(env.CRATE, "parity", "fake_cli.py")
    names = ("claude", "codex", "agy", "ucli", "copilot")
    for n in names:
        if d["no_bin"] and n == "claude":
            continue
        dst = os.path.join(BIN, n)
        shutil.copyfile(src, dst)
        os.chmod(dst, 0o755)
    cdir = os.path.join(D, "home", ".claude", "claudeops")
    os.makedirs(cdir)
    if d["keys"]:
        fd = os.open(os.path.join(cdir, "ucli_api_key"), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        os.write(fd, (SK + "\n").encode())
        os.close(fd)
    paths = sw.paths_for("default")
    cfg = sw.Config()
    cfg.review_verify_provider = d["provider"]
    cfg.review_verify_model = d["model"]
    cfg.review_claude_effort = d["effort"]
    cfg.review_codex_models = d["codex_models"]
    cfg.review_evren_models = d["evren_models"]
    cfg.review_agy_models = d["agy_models"]
    cfg.review_agy_allow = d["agy_allow"]
    cfg.lang = d["lang"]
    ids = seed(d, paths)
    fake = d["fake"](ids) if callable(d["fake"]) else (d["fake"] or {})
    d = dict(d, fake=fake, ids=ids)
    with open(os.path.join(BIN, "scn.json"), "w", encoding="utf-8") as f:
        json.dump(fake, f)
    pre = rv.load_findings(paths)
    cwd = os.path.join(D, "proj-yok") if d["cwd_missing"] else os.path.join(D, "proj")
    events = []

    def logev(event, *, paths=None, **data):
        events.append([event, norm(data, D)])
    for jk in d["jobs"]:
        j = wr._Job(jk)
        j.sid = cfg.sid
        wr._JOBS[jk] = j
    rows = wr.verify_candidates(cfg, "proj")
    if d["rows_n"] is not None:
        rows = rows[:d["rows_n"]]
    ret, ret2, recovered, n = None, None, None, None
    with mock.patch.object(sw, "log_event", logev), mock.patch.object(wr, "review_cwd", lambda p: cwd), \
            mock.patch.object(up, "reasoning_effort_for", lambda m, lv: lv if lv in EFFORT_OK else None), \
            mock.patch.object(up, "endpoint", lambda: "http://evren.test/v1"), \
            mock.patch.object(wr, "SELF_VERIFY_TIMEOUT", d["timeout"]):
        if d["action"] == "run":
            ret = wr.self_verify(cfg, "proj", rows, now=lambda: NOW, background=False)
        elif d["action"] == "twice":
            ret = wr.self_verify(cfg, "proj", rows, now=lambda: NOW, background=True)
            ret2 = wr.self_verify(cfg, "proj", rows, now=lambda: NOW, background=True)
            wr._SELF_VERIFY["proj"].join(60)
        elif d["action"] == "recover":
            n = wr.recover_self_verify(paths)
        elif d["action"] == "recover_live":
            ret = wr.self_verify(cfg, "proj", rows, now=lambda: NOW, background=True)
            n = wr.recover_self_verify(paths)
            wr._SELF_VERIFY["proj"].join(60)
            assert not wr._SELF_VERIFY["proj"].is_alive()
    root = D
    calls, pids = [], []
    for ln in (rd(os.path.join(BIN, "calls.jsonl")) or "").splitlines():
        e = json.loads(ln)
        pids.append(e.pop("pid"))
        calls.append(norm(e, root))
    leaks = wait_pids_dead(pids)
    fnd = rv.load_findings(paths)
    slot = wr.verify_agy_slot(cwd)

    def slotn(x):
        return json.loads(json.dumps(x, ensure_ascii=False).replace(f"agy_home_{slot}", "agy_home_@SLOT@"))
    res = {
        "ret": None if ret is None else {k: ret.get(k) for k in ("ok", "code", "error", "project", "session", "findings")},
        "ret2": None if ret2 is None else {k: ret2.get(k) for k in ("ok", "code", "error", "project", "session", "findings")},
        "n": n, "calls": slotn(calls), "findings": norm(find_norm(fnd), root), "events": slotn(events),
        "leaks": leaks, "jobs": sorted(wr._JOBS),
        "agy_home": sorted(x for x in os.listdir(os.path.join(D, "state", "steward")) if x.startswith("agy_home")) if
        os.path.isdir(os.path.join(D, "state", "steward")) else [],
    }
    res["agy_home"] = [x.replace(f"agy_home_{slot}", "agy_home_@SLOT@") for x in res["agy_home"]]
    pre = norm(find_norm(pre), root)
    return d, pre, res


VEC = []
for d0 in S:
    try:
        d, pre, res = run_one(d0)
    except Exception as e:      # noqa: BLE001
        import traceback
        traceback.print_exc()
        raise SystemExit(f"{d0['name']}: {type(e).__name__}: {e}")
    d.pop("seed_fn", None)
    VEC.append({"name": d["name"], "in": d, "pre": pre, "py": res})
assert len({v["name"] for v in VEC}) == len(VEC), "yinelenen ad"
cfg0 = sw.Config()
out = {"now": NOW, "sk": "sk-VERIFY-", "cfg": {k: getattr(cfg0, k) for k in ("review_codex_effort", "review_agy_jail")}, "vectors": VEC}
path = os.path.join(env.CRATE, "fixtures", "verify.json")
text = json.dumps(out, ensure_ascii=False, indent=0, sort_keys=False) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        for a in sys.argv:
            if a.startswith("--dump="):
                open(a[7:], "w", encoding="utf-8").write(text)
        print("fixtures/verify.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
from collections import Counter  # noqa: E402
print(len(VEC), "doğrulama", dict(Counter(
    (v["py"]["ret"] or {}).get("code") or ("ok" if (v["py"]["ret"] or {}).get("ok") else "-") for v in VEC)))
