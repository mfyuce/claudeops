#!/usr/bin/env python3
"""C8d G8d: `fixtures/brainlife_golden.json` = Python `web_steward.brain_start`, `brain_stop`, `brain_restart_for_stuck_input` ve
`http_brain` GERÇEK akışı: bağımlılıklar (`_running`, spawn, günlük, bildirim, kill yolu, saat...) kayıt tutan sahtelerle değiştirilir,
sonuç + ÇAĞRI SIRASI (trace) kaydedilir (`tests/brainlife_parity.rs`). Gerçek süreç/tmux/ağ yok. TZ=UTC.
Kullanım: `PYTHONHASHSEED=0 python3 -I parity/brainlife_golden.py`."""
import contextlib, itertools, json, os, site, sys, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/brainlife_golden.json")
TR = []
S = {}


def nxt(key, default=None):
    seq = S.get(key)
    if not seq:
        return default
    return seq.pop(0) if len(seq) > 1 else seq[0]


class Sess:
    def __init__(self, name):
        self.name, self.cli, self.pid = name, "claude", 1


def f_running(name):
    r = bool(nxt("running", False))
    TR.append(["running", name, r])
    return Sess(name) if r else None


def f_waiting(s):
    if s is None:
        return ""
    r = nxt("waiting", "")
    TR.append(["session_waiting", s.name, r])
    return r


class Prov:
    def __init__(self, cli):
        self.cli = cli

    def permission_modes(self):
        return list(S["modes"])


def f_get_provider(cli):
    TR.append(["provider", cli])
    return Prov(cli)


def f_ensure(cfg):
    TR.append(["ensure_workspace"])
    if S["ensure"] == "oserr":
        raise OSError("ws")
    return "/ws/CLAUDE.md"


def f_ucli(cfg, provider, model, workspace):
    r = S["ucli"]
    TR.append(["ucli_opts", model, workspace])
    return dict(r[0]), r[1], r[2]


class Inst:
    @staticmethod
    def record_instance(name, **kw):
        TR.append(["record_instance", name, {k: kw[k] for k in sorted(kw)}])

    @staticmethod
    def mark_started(name, **kw):
        TR.append(["mark_started", name, {k: kw[k] for k in sorted(kw)}])


@contextlib.contextmanager
def f_guard(timeout=None):
    TR.append(["guard", timeout])
    if S["spawn"] == "lock_timeout":
        raise TimeoutError("guard lock busy")
    yield


def f_scan():
    TR.append(["scan_invalidate"])


def f_spawn(**kw):
    kw = dict(kw)
    kw["mcp_server"] = "SPEC"
    TR.append(["spawn", {k: kw[k] for k in sorted(kw)}])
    sp = S["spawn"]
    if sp == "timeout":
        raise TimeoutError("spawn slow")
    if sp == "value":
        raise ValueError("no key")
    if sp == "other":
        raise RuntimeError("boom")
    return sp.split(":", 1)[1]


def f_ready(name, cli, timeout=None):
    TR.append(["wait_ready", name, cli])
    return bool(nxt("ready", True))


def f_verify(cfg, since):
    r = bool(nxt("verify", True))
    TR.append(["verify", since, r])
    return r


def f_notify(cfg, text, click=""):
    TR.append(["notify", text])
    return True


def f_close(cfg):
    r = bool(nxt("note", True))
    TR.append(["close_note", r])
    return r


def f_act(name, *a, **kw):
    r = dict(nxt("stop", {"ok": True}))
    TR.append(["act_stop", name, a[0] if a else None, kw.get("lang"), kw.get("exact") is True, r])
    return r


def f_log(event, *, paths=None, **data):
    TR.append(["log", event, paths, data])


def f_brain_spec(sid):
    return "SPEC"


class Clock:
    def time(self):
        S["t"] += 1.0
        TR.append(["time", S["t"]])
        return S["t"]

    def sleep(self, s):
        TR.append(["sleep", s])


ws._running = f_running
ws._session_waiting = f_waiting
ws.get_provider = f_get_provider
ws.ensure_workspace = f_ensure
ws._brain_ucli_opts = f_ucli
ws.inst_mod = Inst
ws.guard_lock = f_guard
ws._scan_invalidate = f_scan
ws.spawn_session = f_spawn
ws.detect_display = lambda: "DISP"
ws.brain_spec = f_brain_spec
ws._wait_ready = f_ready
ws._verify_brain_mcp = f_verify
ws._notify = f_notify
ws._brain_close_note = f_close
ws._act = f_act
ws.default_model_for = lambda prov: f"dm-{prov.cli}"
ws.default_effort_for = lambda prov: f"de-{prov.cli}"
ws.time = Clock()
sw.log_event = f_log
ws.steward_config = lambda sid="default": S["cfg"]

BASE = dict(sid="default", role="steward", enabled=False, brain_name="degnekci", brain_cli="claude", brain_model="", brain_effort="high",
            brain_permission="allow-edit")
SCN = dict(modes=["auto", "plan"], ensure="ok", ucli=[{}, "um", ""], spawn="ok:tmux", t=100.0)


def run(name, op, cfgd=None, fresh=True, **scn):
    S.clear()
    S.update({k: (list(v) if isinstance(v, list) else v) for k, v in SCN.items()})
    for k, v in scn.items():
        S[k] = list(v) if isinstance(v, list) and k in ("running", "waiting", "ready", "verify", "note", "stop") else v
    cd = dict(BASE, **(cfgd or {}))
    cfg = sw.Config(**{k: cd[k] for k in ("sid", "role", "enabled", "brain_name", "brain_cli", "brain_model", "brain_effort", "brain_permission")})
    S["cfg"] = cfg
    TR.clear()
    exc = None
    res = None
    try:
        if op == "start":
            res = ws.brain_start(cfg, fresh=fresh)
        elif op == "stop":
            res = ws.brain_stop(cfg)
        elif op == "restart":
            res = ws.brain_restart_for_stuck_input(cfg)
        elif op in ("control_start", "control_stop", "control_other"):
            res = ws.http_brain({"action": {"control_start": "start", "control_stop": "stop", "control_other": "x"}[op]}, cd["sid"])
    except Exception as e:  # noqa: BLE001
        exc = type(e).__name__
    scn_out = {k: S.get(k) for k in ("running", "waiting", "ready", "verify", "note", "stop")}
    # Python'un `running` dizisi tüketilir: özgün senaryoyu yeniden kur
    orig = {k: scn[k] for k in scn}
    return {"name": name, "op": op, "cfg": cd, "fresh": fresh, "scn": {**{k: SCN[k] for k in SCN}, **orig}, "trace": [list(t) for t in TR],
            "res": res, "exc": exc, "workspace": str(sw.paths_for(cd["sid"]).workspace)}


cases = []
A = cases.append
R = lambda *v: list(v)  # noqa: E731
# ── start: kapılar ──
A(run("reviewer", "start", {"role": "reviewer", "sid": "rv"}))
A(run("reviewer_default", "start", {"role": "reviewer"}))
A(run("disabled_other", "start", {"sid": "ab", "enabled": False}))
A(run("enabled_other", "start", {"sid": "ab", "enabled": True, "brain_name": "ab_brain"}, running=R(False), verify=R(True)))
A(run("disabled_default_ok", "start", {"enabled": False}, running=R(False)))
A(run("already_running", "start", running=R(True)))
A(run("ensure_oserr", "start", running=R(False), ensure="oserr"))
# ── start: claude yolu ──
for cli in ("claude", "codex", "agy", "bogus", "", "ucli", "shell"):
    for model in ("", "mx"):
        for effort in ("", "low"):
            for fresh in (True, False):
                A(run(f"start:{cli or 'empty'}:{model or 'nomodel'}:{effort or 'noeffort'}:{fresh}", "start",
                      {"brain_cli": cli, "brain_model": model, "brain_effort": effort}, fresh=fresh, running=R(False)))
for perm in ("allow-edit", "read-only", "zzz", ""):
    for modes in (["auto", "plan"], ["read-only", "allow-edit", "allow-create"], []):
        A(run(f"perm:{perm}:{len(modes)}", "start", {"brain_cli": "ucli", "brain_permission": perm}, modes=modes, running=R(False),
              ucli=[{"service": "claude"}, "m1", ""]))
        A(run(f"perm_claude:{perm}:{len(modes)}", "start", {"brain_permission": perm}, modes=modes, running=R(False)))
# ── ucli seçenekleri ──
A(run("ucli_err", "start", {"brain_cli": "ucli"}, running=R(False), ucli=[{}, "m", "beyin ucli seçenekleri geçersiz: x"]))
A(run("ucli_opts_empty", "start", {"brain_cli": "ucli"}, running=R(False), ucli=[{}, "m2", ""]))
A(run("ucli_opts_full", "start", {"brain_cli": "ucli"}, running=R(False), ucli=[{"service": "claude", "max_cost_usd": 0.5}, "m3", ""]))
A(run("ucli_value_err", "start", {"brain_cli": "ucli"}, running=R(False), spawn="value", ucli=[{"service": "x"}, "m", ""]))
A(run("claude_value_err", "start", {"brain_cli": "claude"}, running=R(False), spawn="value"))
# ── spawn sonuçları ──
for sp in ("ok:tmux", "ok:resumed", "lock_timeout", "timeout", "other"):
    A(run(f"spawn:{sp}", "start", running=R(False), spawn=sp))
for ready in (True, False):
    A(run(f"ready:{ready}", "start", running=R(False), ready=R(ready), verify=R(True)))
# ── MCP doğrulama / yeniden deneme ──
A(run("mcp_ok", "start", running=R(False), verify=R(True)))
A(run("mcp_missing_waiting", "start", running=R(False, True), waiting=R("trust dialog"), verify=R(False)))
A(run("mcp_missing_retry_ok", "start", running=R(False, False, True, False, False), waiting=R(""), verify=R(False, True), stop=R({"ok": True})))
A(run("mcp_missing_retry_still", "start", running=R(False, True, True, False, False, True), waiting=R(""), verify=R(False, False)))
A(run("mcp_missing_retry_notrunning", "start", running=R(False, False, False, False), verify=R(False, False)))
A(run("mcp_missing_retry_waiting2", "start", running=R(False, True, True, False, False, True), waiting=R("", "dlg"), verify=R(False, False)))
A(run("mcp_missing_other_sid", "start", {"sid": "ab", "enabled": True, "brain_name": "ab_b"}, running=R(False, False, False, False), verify=R(False, False)))
A(run("mcp_retry_param", "start", running=R(False), verify=R(False), waiting=R("dlg")))
# ── stop ──
A(run("stop_notrunning", "stop", running=R(False)))
for note in (True, False):
    for st in ({"ok": True}, {"ok": False, "error": "x"}, {}, {"ok": 0}, {"ok": True, "extra": [1]}, {"ok": False, "error": "no_exact_match"}):
        A(run(f"stop:{note}:{json.dumps(st)}", "stop", running=R(True), note=R(note), stop=R(st)))
# ── restart ──
A(run("restart_notrunning_stopfail", "restart", running=R(False), stop=R({"ok": False, "error": "e"})))
A(run("restart_waiting", "restart", running=R(True), waiting=R("trust dialog")))
A(run("restart_stop_fail", "restart", running=R(True), waiting=R(""), stop=R({"ok": False, "error": "kill failed"})))
A(run("restart_already_closed", "restart", running=R(True, False), waiting=R(""), stop=R({"ok": False, "error": "no_exact_match"})))
A(run("restart_ok", "restart", running=R(True, False), waiting=R(""), stop=R({"ok": True}), verify=R(True)))
A(run("restart_ok_start_running", "restart", running=R(True, True), waiting=R(""), stop=R({"ok": True})))
A(run("restart_ok_ucli", "restart", {"brain_cli": "ucli"}, running=R(True, False), waiting=R(""), stop=R({"ok": True}), ucli=[{"service": "claude"}, "m", ""]))
A(run("restart_other_sid", "restart", {"sid": "ab", "enabled": True, "brain_name": "ab_b"}, running=R(True, False), waiting=R(""), stop=R({"ok": True})))
A(run("restart_reviewer", "restart", {"role": "reviewer"}, running=R(True, False), waiting=R(""), stop=R({"ok": True})))
# ── http_brain (brain_control) ──
for op in ("control_start", "control_stop", "control_other"):
    A(run(f"{op}:running", op, running=R(True), note=R(True), stop=R({"ok": True})))
    A(run(f"{op}:notrunning", op, running=R(False), verify=R(True)))
    A(run(f"{op}:reviewer", op, {"role": "reviewer"}, running=R(False)))
    A(run(f"{op}:ensure_oserr", op, running=R(False), ensure="oserr"))
json.dump({"cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), sum(1 for c in cases if c["exc"]))
