#!/usr/bin/env python3
"""D1 kehaneti (docs/rs-c9.md): `web_review.py` argv kurucuları + `run_job(_execute=yakalayıcı)` uçtan uca argv/ortam.
Python DEĞİŞMEZ; çıktı `fixtures/argv.json`. Kullanım: `python3 -I parity/argv_golden.py [--check]` (PYTHONHASHSEED=0, TZ=UTC)."""
import dataclasses, json, os, site, sys, threading
from types import SimpleNamespace as NS
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import env  # noqa: E402
TMP = env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
CHECK = "--check" in sys.argv
from claudeops import review as rv  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import settings as settings_mod  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402
from claudeops.providers import ucli_provider as up  # noqa: E402

HOME = os.environ["HOME"]
ROOT = os.path.realpath(os.path.join(TMP, "rev"))
os.makedirs(ROOT)
V = []


def norm(x):
    """Gerçek geçici yollar yer tutucuya (Rust testi kendi geçici dizinini koyar)."""
    if isinstance(x, str):
        return x.replace(ROOT, "@ROOT@").replace(HOME, "@HOME@")
    if isinstance(x, list):
        return [norm(i) for i in x]
    if isinstance(x, dict):
        return {k: norm(v) for k, v in x.items()}
    return x


def rec(fn, inp, out):
    V.append({"fn": fn, "in": norm(inp), "out": norm(out)})


# ── doğrudan çağrılar ────────────────────────────────────────────────────────
PROMPTS = ["incele", "-x ile başlayan", "çok satır\nünicode ğüşiöç", ""]
for b in ("claude", "/opt/bin/claude"):
    for model in ("claude-sonnet-5-5", "fable"):
        for eff in ("", "low", "max"):
            for jo in (True, False):
                p = PROMPTS[(len(V)) % 4]
                rec("claude_argv", dict(binary=b, model=model, effort=eff, prompt=p, json_out=jo),
                    wr.claude_argv(b, model, eff, p, json_out=jo))
for cwd in ("/p/q", "/p r/ü"):
    for model in ("gpt-5-codex", "o3"):
        for eff in ("", "low", "high"):
            p = PROMPTS[len(V) % 4]
            rec("codex_argv", dict(binary="codex", cwd=cwd, model=model, effort=eff, prompt=p), wr.codex_argv("codex", cwd, model, eff, p))
for model in ("gpt-5-mini", "claude-sonnet-4"):
    for eff in ("", "medium"):
        for p in PROMPTS[:3]:
            rec("copilot_argv", dict(binary="/usr/bin/copilot", model=model, effort=eff, prompt=p),
                wr.copilot_argv("/usr/bin/copilot", model, eff, p))
rec("copilot_consts", {}, {"allow": list(wr.COPILOT_ALLOW_SHELL), "deny_shell": list(wr.COPILOT_DENY_SHELL), "deny": list(wr.COPILOT_DENY)})

for sio in (True, False):
    for live in ([], ["--stream"], ["--stream", "--show-reasoning"]):
        for bud, cd in (([], ""), (["--max-wall-secs", "900"], "/r/dir")):
            p = PROMPTS[len(V) % 4]
            rec("evren_argv", dict(binary="ucli", cwd="/proj", model="glm/4.6", prompt=p, endpoint="https://e/v1", supports_io=sio,
                                   live_flags=live, budget_flags=bud, create_dir=cd),
                wr.evren_argv("ucli", "/proj", "glm/4.6", p, "https://e/v1", sio, live, bud, cd))
rec("evren_argv", dict(binary="u", cwd="/p", model="", prompt="x", endpoint="", supports_io=False, live_flags=[], budget_flags=[], create_dir=""),
    wr.evren_argv("u", "/p", "", "x", "", False))
# ucli_client.build_chat_argv ile aynı (satır içi kopya yok)
rec("evren_argv", dict(binary="u", cwd="/p", model="m", prompt="--prompt", endpoint="e", supports_io=True, live_flags=["--stream"], budget_flags=["--a", "1"], create_dir="/d"),
    wr.evren_argv("u", "/p", "m", "--prompt", "e", True, ["--stream"], ["--a", "1"], "/d"))


class FakeAgy:
    LEVELS = {"gemini-3-flash-high": ["high"], "gemini-3-flash": ["low", "high"], "gemini-pro": None, "claude-sonnet-4": ["low"],
              "gemini-nores": ["medium"], "gemini-empty": []}

    def model_effort_levels(self, model):
        return self.LEVELS.get(model)

    def resolve_effort(self, model, requested):
        return "" if model == "gemini-nores" else ("high" if model != "gemini-3-flash" else "low")


AGY_TABLE = {m: {"levels": l} for m, l in FakeAgy.LEVELS.items()}
for model in list(FakeAgy.LEVELS) + ["gemini-unknown"]:
    for p in PROMPTS[:2]:
        rec("agy_argv", dict(binary="agy", model=model, prompt=p, table=AGY_TABLE),
            wr.agy_argv("agy", model, p, FakeAgy()))
for argv in (["agy", "--print=x", "--model", "m", "--mode", "plan"], ["agy"], ["/a/agy", "-a", "b c"]):
    for home, bw in (("/h", "/usr/bin/bwrap"), ("/h/agy_home_3", "bwrap")):
        rec("bwrap_jail", dict(argv=argv, home=home, bwrap=bw), wr.bwrap_jail(argv, home, bw))

for wall, mins in [(0, 45), (-5, 45), (900, 45), (2700, 45), (3000, 45), (2700, 0), (2700, -1), (900, 1), (900, 2), (900, 5), (900, 10),
                   (900, 15), (900, 20), (30, 45), (60, 45), (59, 45), (100000, 45), (900, 0.5), (900, 0.01), (900, 1.5), (3600, 60),
                   (900, 4.5), (700, 15), (2000, 30), (1, 1000), (900, 45.9)]:
    rec("effective_wall_secs", dict(wall=wall, minutes=mins), wr.effective_wall_secs(wall, mins))

BASES = [
    [("PATH", "/bin"), ("HOME", "/h")],
    [("CLAUDE_CODE_SESSION", "s"), ("PATH", "/bin"), ("GEMINI_API_KEY", "g"), ("ANTIGRAVITY_X", "a"), ("ANTHROPIC_API_KEY", "ak"), ("LANG", "C")],
    [("claude_lower", "1"), ("XCLAUDE", "2"), ("CLAUDE", "3")],
    [],
]
EXTRAS = [None, {}, {"UCLI_API_KEY": "k1"}, {"PATH": "/x", "NEW": "n"}, {"ANTHROPIC_API_KEY": "kk", "CLAUDE_CONFIG_DIR": "/c", "DISABLE_AUTOUPDATER": "1"},
          {"HOME": "/agy", "TMPDIR": "/agy/tmp"}]
for base in BASES:
    for ex in EXTRAS:
        with mock.patch.dict(os.environ, dict(base), clear=True):
            out = wr.clean_env(ex)
        rec("clean_env", dict(base=[list(i) for i in base], extra=None if ex is None else [[k, v] for k, v in ex.items()]),
            [[k, v] for k, v in out.items()])


# ── doğrulayıcı ──────────────────────────────────────────────────────────────
def vcfg(**kw):
    d = dict(sid="rev", review_verify_provider="", review_verify_model="", review_claude_effort="", review_codex_effort="low",
             review_agy_allow="", review_agy_jail=True, review_codex_models="", review_evren_models="", review_agy_models="")
    d.update(kw)
    return NS(**d)


VCFGS = [
    {}, {"review_verify_provider": "codex"}, {"review_verify_provider": " CODEX ", "review_codex_models": "gpt-5@high,o3"},
    {"review_verify_provider": "evren", "review_evren_models": " glm/4.6@high , x"}, {"review_verify_provider": "evren"},
    {"review_verify_provider": "agy", "review_agy_models": "gemini-3-flash-high"}, {"review_verify_provider": "agy", "review_agy_models": ""},
    {"review_verify_provider": "bogus", "review_verify_model": "m"}, {"review_verify_provider": "claude", "review_claude_effort": "high"},
    {"review_verify_provider": "claude", "review_verify_model": "  fable  "}, {"review_verify_provider": "codex", "review_codex_effort": ""},
    {"review_verify_provider": "agy", "review_agy_models": "gemini-pro", "review_agy_allow": "off"},
    {"review_verify_provider": "agy", "review_agy_models": "gemini-pro", "review_agy_allow": "ls, cat,bad name", "review_agy_jail": False},
    {"review_verify_provider": "agy", "review_agy_models": "gemini-3-flash", "review_agy_allow": ""},
    {"review_verify_provider": "evren", "review_verify_model": "a/b", "review_evren_models": "z"},
    {"review_verify_provider": "codex", "review_codex_models": " , ,"},
]
for kw in VCFGS:
    c = vcfg(**kw)
    rec("verify_provider", dict(cfg=kw), wr.verify_provider(c))
    rec("verify_model", dict(cfg=kw), wr.verify_model(c))
for cwd in ("/nonexistent/a/b", "/nonexistent/a/../c", "/bin/ls", "/usr/bin/../lib/x", "/", "/ü/ñ", "//double//slash", "/a/./b", "/tmp/../tmp/nope"):
    rec("verify_agy_slot", dict(cwd=cwd), wr.verify_agy_slot(cwd))
    ENDPOINT = "https://evren.test/v1"
    for kw in VCFGS[:4] + VCFGS[5:6] + VCFGS[8:9] + VCFGS[11:14]:
        if cwd not in ("/nonexistent/a/b", "/bin/ls", "/a/./b"):
            continue
        c = vcfg(**kw)
        for key, bw, rustup in (("EKEY-1", "/usr/bin/bwrap", True), ("", None, False)):
            if rustup:
                os.makedirs(os.path.join(HOME, ".rustup", "toolchains"), exist_ok=True)
            elif os.path.isdir(os.path.join(HOME, ".rustup")):
                import shutil as _sh
                _sh.rmtree(os.path.join(HOME, ".rustup"))
            inp = dict(cfg=kw, cwd=cwd, prompt="doğrula", key=key, bwrap=bw, rustup=rustup, root=ROOT, home=HOME)
            with mock.patch.object(wr.shutil, "which", lambda n, bw=bw: bw), \
                    mock.patch.object(settings_mod, "resolved_binary", lambda n: "/b/" + n), \
                    mock.patch.object(wr.ucli_client, "resolve_binary", lambda b: "/f/ucli"), \
                    mock.patch.object(up, "endpoint", lambda: ENDPOINT), \
                    mock.patch("claudeops.providers.agy_provider.AgyProvider", FakeAgy), \
                    mock.patch.object(sw, "paths_for", lambda sid: NS(root=ROOT)):
                try:
                    argv, venv = wr.verify_argv(c, cwd, "doğrula", api_key=key)
                    out = {"argv": argv, "env": [[k, v] for k, v in venv.items()]}
                except RuntimeError as e:
                    out = {"err": str(e)}
            rec("verify_argv", inp, out)
import shutil as _sh  # noqa: E402
if os.path.isdir(os.path.join(HOME, ".rustup")):
    _sh.rmtree(os.path.join(HOME, ".rustup"))

# ── run_job uçtan uca (ucli bütçesi, claude, codex, copilot, agy) ────────────
base_paths = sw.paths_for("rev")
PATHS = dataclasses.replace(base_paths, root=ROOT, lock=os.path.join(ROOT, ".lock"), reviews=os.path.join(ROOT, "reviews"),
                            review_pool=os.path.join(ROOT, "review_pool.json"), review_history=os.path.join(ROOT, "review_history.json"),
                            findings=os.path.join(ROOT, "findings.json"))
CWD = os.path.join(ROOT, "proj")
os.makedirs(CWD)
ALL_FLAGS = ["--max-io-mib", "--stream", "--show-reasoning", "--max-context-kib", "--max-read-kib", "--allow-script", "--max-compactions",
             "--max-tool-calls", "--max-wall-secs", "--request-timeout-secs", "--max-output-tokens", "--usage-log", "--status-path",
             "--effort", "--partial-file", "--allow-create-dir"]
REASON = {"glm/4.6": ["low", "medium", "high"], "gemma-4-31b": [], "deepseek": ["high"]}
CAP = {}
PROMPTS0 = {}


def cap(job, p, cfg, project, target, argv, envd, cwd, path, t0, popen, agy_log_dir, now):
    base = wr.clean_env(None)
    CAP["r"] = dict(argv=list(argv), env={k: v for k, v in envd.items() if base.get(k) != v}, path=path, agy_log_dir=agy_log_dir,
                    prompt=job.prompt)


def run(target, cfg_kw, supports=ALL_FLAGS, lang="tr", key="K-" + "1234567890abcdef", agy_models=None, bwrap=None, rustup=False,
        agy_log_dir=None, agy_bin=None, anthropic_key_file_exists=None, slot_cfg=None):
    cfg = NS(review_timeout_minutes=45, review_claude_auth="api", review_agy_allow="", review_agy_jail=True, review_evren_effort="medium",
             review_claude_effort="low", review_codex_effort="low", review_copilot_effort="low")
    for k, v in cfg_kw.items():
        setattr(cfg, k, v)
    if rustup:
        os.makedirs(os.path.join(HOME, ".rustup", "toolchains"), exist_ok=True)
    elif os.path.isdir(os.path.join(HOME, ".rustup")):
        _sh.rmtree(os.path.join(HOME, ".rustup"))
    kw = {}
    if agy_log_dir is not None:
        kw["agy_log_dir"] = agy_log_dir
    sup = set(supports)
    with mock.patch.object(wr, "_execute", cap), \
            mock.patch.object(wr.shutil, "which", lambda n: bwrap), \
            mock.patch.object(settings_mod, "resolved_binary", lambda n: "/b/" + n), \
            mock.patch.object(up, "reasoning_effort_for", lambda m, l: l if l in REASON.get(m, []) else None):
        CAP.clear()
        res = wr.run_job(PATHS, cfg, "proj", CWD, target, ucli_bin="/f/ucli", agy_bin=agy_bin, agy_models=agy_models, provider=FakeAgy(),
                         api_key=key, endpoint_fn=lambda: "https://evren.test/v1", supports_flag=lambda b, f: f in sup, lang=lang,
                         now=lambda: 1_760_000_000.0, **kw)
        th = res.get("thread")
        if th is not None:
            th.join(5)
        wr._release_slot(rv.pair_key("proj", target))
        if wr._REVIEW_LOCK.locked():
            wr._REVIEW_LOCK.release()
        wr._JOBS.clear()
    prompt0 = rv.build_review_prompt("proj", CWD, lang, target.lens)
    PROMPTS0[f"{lang}|{target.lens}"] = norm(prompt0)
    inp = dict(cfg=cfg_kw, supports=sorted(sup), lang=lang, key=key, mode=target.mode, model=target.model, slug=target.slug,
               effort=target.effort, lens=target.lens, prompt0=f"{lang}|{target.lens}",
               agy_models=agy_models, bwrap=bwrap, rustup=rustup, agy_log_dir=agy_log_dir)
    if not res.get("ok"):
        out = {"err": res.get("error")}
    else:
        c = CAP["r"]
        assert c["prompt"].startswith(prompt0)
        out = {"argv": c["argv"], "env": c["env"], "file": res["file"], "prompt_suffix": c["prompt"][len(prompt0):], "agy_log_dir": c["agy_log_dir"]}
    # anahtar argv'de ve istemde YOK
    if "argv" in out and key:
        assert not any(key in a for a in out["argv"]), "anahtar argv'de"
    rec("run_job", inp, out)
    return out


EV = rv.ReviewTarget("evren", "glm/4.6", "glm-4.6")
for model, eff in (("glm/4.6", ""), ("glm/4.6", "high"), ("gemma-4-31b", ""), ("deepseek", "medium"), ("glm/4.6", "off"), ("glm/4.6", "  low  ")):
    run(rv.ReviewTarget("evren", model, rv.slug_model(model), eff), {})
# bayrak alt kümeleri (2^n'den seçilmiş ~24)
import random  # noqa: E402
rnd = random.Random(7)
subsets = [[], ALL_FLAGS[:], ALL_FLAGS[1:], ALL_FLAGS[:-1]] + [[f for f in ALL_FLAGS if f != x] for x in ALL_FLAGS] \
    + [[f for f in ALL_FLAGS if rnd.random() < 0.5] for _ in range(8)]
for sub in subsets:
    run(EV, dict(review_max_context_kib=2048, review_max_read_kib=4096, review_evren_script="read"), supports=sub)
CFGS = [
    dict(review_max_context_kib=512, review_max_read_kib=300), dict(review_max_context_kib=-1, review_max_read_kib=1024),
    dict(review_max_context_kib=0, review_max_read_kib=2000), dict(review_evren_script="READ "), dict(review_evren_script="write"),
    dict(review_evren_script="read", review_max_tool_calls=10), dict(review_evren_script="", review_max_tool_calls=10),
    dict(review_max_compactions=0, review_max_tool_calls=0), dict(review_max_compactions=-3, review_max_tool_calls=-9),
    dict(review_max_compactions=5, review_max_tool_calls=99),
    dict(review_max_wall_secs=None), dict(review_max_wall_secs=0), dict(review_max_wall_secs=-1), dict(review_max_wall_secs=5000),
    dict(review_max_wall_secs=2700, review_timeout_minutes=45), dict(review_max_wall_secs=2700, review_timeout_minutes=0),
    dict(review_max_wall_secs=900, review_timeout_minutes=5), dict(review_request_timeout_secs=None), dict(review_request_timeout_secs=0),
    dict(review_request_timeout_secs=77), dict(review_max_output_tokens=None), dict(review_max_output_tokens=0), dict(review_max_output_tokens=-4),
    dict(review_max_output_tokens=100), dict(review_evren_effort="high"), dict(review_evren_effort=""), dict(review_evren_effort="off"),
    dict(review_evren_effort="  "), dict(review_evren_effort="bogus"),
]
for kw in CFGS:
    run(EV, kw)
    run(rv.ReviewTarget("evren", "deepseek", "deepseek"), kw, lang="en")
# Evren boş anahtar, anthropic
run(EV, {}, key="")
for model, eff in (("claude-sonnet-5-5", ""), ("claude-sonnet-5-5", "xhigh"), ("claude-opus-5", "max"), ("claude-haiku-5", "off"),
                   ("claude-sonnet-5-5", "bogus"), ("claude-sonnet-5-5", "low")):
    run(rv.ReviewTarget("anthropic", model, rv.slug_model(model), eff), {"review_evren_effort": "high"})
run(rv.ReviewTarget("anthropic", "claude-sonnet-5-5", "claude-sonnet-5-5"), {"review_evren_effort": ""})
run(rv.ReviewTarget("anthropic", "claude-sonnet-5-5", "claude-sonnet-5-5"), {}, key="")
run(rv.ReviewTarget("anthropic", "claude-sonnet-5-5", "claude-sonnet-5-5"), dict(review_evren_script="read"), lang="en", supports=["--allow-script", "--max-tool-calls"])
for lens in ("", "dry"):
    run(rv.ReviewTarget("evren", "glm/4.6", "glm-4.6", "", lens), {}, lang="en")
# claude
for eff in ("", "high", "max"):
    for auth in ("api", "subscription", " Subscription "):
        run(rv.ReviewTarget("claude", "claude-sonnet-5-5", "claude-sonnet-5-5", eff), dict(review_claude_auth=auth))
run(rv.ReviewTarget("claude", "fable", "fable"), dict(review_claude_effort=""))
run(rv.ReviewTarget("claude", "fable", "fable"), dict(review_claude_effort="medium"))
run(rv.ReviewTarget("claude", "fable", "fable"), {}, key="")
# codex / copilot
for eff in ("", "high"):
    for cc in ("", "medium", "low"):
        run(rv.ReviewTarget("codex", "gpt-5-codex", "gpt-5-codex", eff), dict(review_codex_effort=cc))
        run(rv.ReviewTarget("copilot", "gpt-5-mini", "gpt-5-mini", eff), dict(review_copilot_effort=cc))
# agy
AGYM = ["gemini-3-flash-high", "gemini-3-flash", "gemini-pro", "claude-sonnet-4", "gemini-nores", "gemini-empty"]
for model in AGYM:
    for allow in ("", "off", "ls,wc", "ls,bad name"):
        for jail, bw, rust in ((True, "/usr/bin/bwrap", True), (False, "/usr/bin/bwrap", False), (True, None, False)):
            if allow not in ("", "off") and model not in ("gemini-3-flash", "gemini-pro"):
                continue
            run(rv.ReviewTarget("agy", model, model), dict(review_agy_allow=allow, review_agy_jail=jail), agy_models=AGYM, bwrap=bw, rustup=rust)
run(rv.ReviewTarget("agy", "nope", "nope"), {}, agy_models=AGYM)
run(rv.ReviewTarget("agy", "gemini-pro", "gemini-pro"), {}, agy_models=AGYM, agy_log_dir=os.path.join(ROOT, "customlog"), bwrap="/usr/bin/bwrap")
run(rv.ReviewTarget("agy", "gemini-pro", "gemini-pro"), {}, agy_models=AGYM, agy_log_dir=wr.AGY_LOG_DIR, bwrap="/usr/bin/bwrap")
run(rv.ReviewTarget("zzz", "m", "m"), {})
if os.path.isdir(os.path.join(HOME, ".rustup")):
    _sh.rmtree(os.path.join(HOME, ".rustup"))

out = {"agy_log_dir_default": norm(wr.AGY_LOG_DIR), "reasoning": REASON, "agy_table": AGY_TABLE, "prompts0": PROMPTS0, "vectors": V}
path = os.path.join(env.CRATE, "fixtures", "argv.json")
text = json.dumps(out, ensure_ascii=False, indent=0) + "\n"
if CHECK:
    cur = open(path, encoding="utf-8").read() if os.path.exists(path) else ""
    if cur != text:
        print("fixtures/argv.json güncel değil")
        sys.exit(1)
else:
    open(path, "w", encoding="utf-8").write(text)
print(len(V), "vektör")
