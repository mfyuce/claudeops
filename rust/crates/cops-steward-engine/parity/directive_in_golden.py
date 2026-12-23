#!/usr/bin/env python3
"""C8d dilim 44 (G5): `fixtures/directive_in_golden.json` = Python `web_steward.http_directive` (+ `_gate`/`_target`/`_brain_dry`, `_upper_model_gate`,
`_brain_directive_blocks`/`_brain_directive_defer`, `_extension_park_note`, `_no_work_directive_reopen`, `_register_brain_outcome`, `_todo_record_directive`,
`_queue_directive` arka plan gövdesi, `_DID_DONE`), `http_directive_status` (+ `_deliveries_*`, `_delivery_set`, `_todo_directive_state`), `http_restart`
(+ `_restart_dialog_refusal`), `http_stop`, `human_stop_with_ho`, `http_handover` (+ `_local_handover`) GERÇEK sonuçları: dönüş değeri, port çağrı günlükleri
(ask, `_give_directive`, `_act`, uzak durdur/devir, bildirim, `_remember_dry`), durum dosyaları (state/questions/log/projects/deliveries/PANIC,
`default` + `aux` kimlikleri) ve proje TODO.md dosyaları bayt bayt. Ağ, tmux ve gerçek süreç yok (portlar yamalı), saat ve rastgelelik sabit.

ORACLE = MAIN. Bu dosya `ORACLE_PY` ortam değişkeniyle gösterilen `py/` dizinini oracle alır (varsayılan: bu çalışma ağacı). main'in `py/`sini çıkarmak için:
  mkdir -p $SCR/oracle && git archive main py | tar -x -C $SCR/oracle   ->   ORACLE_PY=$SCR/oracle/py
Kullanım: `ORACLE_PY=... PYTHONHASHSEED=0 python3 -I parity/directive_in_golden.py`."""
import copy, json, os, shutil, site, subprocess, sys, tempfile, threading, types, uuid

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
if os.environ.get("ORACLE_PY"):
    env.PY = os.path.abspath(os.environ["ORACLE_PY"])
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from claudeops import hosts as hosts_mod  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/directive_in_golden.json")
STEW = sw.STEWARD_DIR
NOW = [1700000000.0]
T = 1700000000.0
QN = [0]
UN = [0]


def token_hex(k):
    QN[0] += 1
    return f"{QN[0]:0{2 * k}x}"


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = Clock()
sw.secrets = types.SimpleNamespace(token_hex=token_hex)


def fake_uuid4():
    UN[0] += 1
    return types.SimpleNamespace(hex=f"{UN[0]:012x}" + "0" * 20)


uuid.uuid4 = fake_uuid4

ROOT = os.path.realpath(tempfile.mkdtemp(prefix="dir-in-"))
PROJ = ("p1", "p2", "pd", "pn", "pb", "ph", "po", "pm", "pt", "ax")
CWDS = {}
for p in PROJ:
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
SETTINGS = os.path.join(os.environ["CLAUDEOPS_DIR"], "settings.json")
os.makedirs(os.path.dirname(SETTINGS), exist_ok=True)
with open(SETTINGS, "w", encoding="utf-8") as f:
    json.dump({"stewards": {"zed": {}}}, f)

# ---- sahte dış dünya --------------------------------------------------------------------------------------------------------
ST = {}
LOGS = {k: [] for k in ("ask", "give", "stop", "ho", "rstop", "rswait", "rho", "rsess", "notes", "shells", "dlg_open", "recent", "threads")}
PENDING = []
KNOWN = {"ulak_31", "yuhem"}
STATUS = {}
INST = {}
hosts_mod.get_host = lambda h: {"name": h} if h in KNOWN else None
ws.hosts_mod.get_host = hosts_mod.get_host
ws._remote = types.SimpleNamespace(status=lambda h: STATUS.get(h))
ws.inst_mod.get_instance = lambda n: INST.get(n)


class S:
    def __init__(self, name, pid, cli="claude", cwd="", sid=None):
        self.name, self.pid, self.cli, self.cwd, self.sid = name, pid, cli, cwd, sid


def sessions_of(spec):
    return [S(d["name"], d["pid"], d.get("cli", "claude"), d.get("cwd", ""), d.get("sid")) for d in spec]


def cfg_of(sid="default"):
    o = ST["cfg"]
    return sw.Config(mode=o.get("mode", "act"), sid=sid, lang=o.get("lang_" + sid, "en" if sid == "aux" else "tr"), brain_name="degnekci",
                     remote_actions=o.get("remote_actions", False), drain=o.get("drain", False), role=o.get("role", "steward"),
                     enabled=o.get("enabled", True))


ws.steward_config = cfg_of
ws._name_host = lambda name: ST["hosts"].get(name, "")
ws.quota_blocks_target = lambda name, cfg: ST["quota"]
ws._live_sessions = lambda name, sid="default": sessions_of(ST["live"].get(name, []))
ws._running = lambda name: S(name, 1) if name in ST["running"] else None
ws.subagent_active_for = lambda cwd, sid, now=None, name=None, cli="claude": name in ST["sub"]
ws._shell_only_stale = lambda cli, sid: False


def fake_bg(live):
    LOGS["shells"].append([x.name for x in live])
    return [tuple(t) for t in ST["bg"]]


ws.long_bg_shells = fake_bg


def fake_act(name, *a, **kw):
    if name == "status_payload":
        return copy.deepcopy(ST["payload"])
    if name == "fleet_status":
        return {n: {} for n in ST["fleet"]}
    if name == "stop":
        LOGS["stop"].append(a[0])
        return copy.deepcopy(ST["stop_res"])
    if name == "handover":
        LOGS["ho"].append([a[0], kw.get("extra", "")])
        return copy.deepcopy(ST["ho_res"])
    raise AssertionError(name)


ws._act = fake_act


def fake_ask(data, sid="default"):
    LOGS["ask"].append([copy.deepcopy(data), sid])
    q, _o = sw.add_question_ex(data["project"], data["text"], source=data["source"], options=data["options"], paths=sid)
    return {"ok": True, "id": q.id}


ws.http_ask = fake_ask


def fake_give(project, text, **kw):
    LOGS["give"].append([project.name, project.phase, text, kw.get("model"), kw.get("effort"), kw.get("start_if_stopped"), kw.get("reason"),
                         kw.get("session_name"), kw["cfg"].sid, kw.get("actor"), kw.get("verify")])
    g = ST["give"]
    spec = g[len(LOGS["give"]) - 1] if isinstance(g, list) else g
    if isinstance(spec, str) and spec.startswith("raise:"):
        raise RuntimeError(spec[6:])
    return copy.deepcopy(spec)


ws._give_directive = fake_give
ws._remote_edit_doc = lambda host, name, fname, fn, sid="default": "remote_denied"
ws._notify = lambda cfg, text, click="": LOGS["notes"].append([cfg.sid, text]) or True
ws.diag_log = lambda ev, **kw: None
ws.open_dialog_reason = lambda cli, cwd, sid, pid: ST["dlg_reason"].get(pid, "")
ws._session_waiting = lambda s: ST["waiting"].get(s.name, "")


def fake_still_open(name):
    LOGS["dlg_open"].append(name)
    if not ST["dlg_open"]:
        ws._DIALOG_STUCK.pop(name, None)
    return ST["dlg_open"]


ws._dialog_still_open = fake_still_open


def fake_remote_session(host, name, rt=None, world=None, sid="default", actor="", kind=""):
    LOGS["rsess"].append([host, name, actor, kind])
    spec = ST["rq"]
    if spec is None:
        return True, None, None
    return True, {"name": spec["name"], "waiting_for": ""}, None


ws._remote_session = fake_remote_session
ws._probe_facts = lambda host, names, t: ({}, {names[0]: {"question_open": ST["rq"]["open"], "waiting_for": ST["rq"].get("waiting_for", "")}})


def fake_rstop(name, host, world, sid, actor, rt=None):
    LOGS["rstop"].append([name, host, actor])
    return copy.deepcopy(ST["rstop"])


def fake_rswait(name, host, world, sid, actor, rt=None):
    LOGS["rswait"].append([name, host, actor])
    return copy.deepcopy(ST["rswait"])


def fake_rho(name, host, rt=None, *, sid="default", actor=""):
    LOGS["rho"].append([name, host, actor])
    return copy.deepcopy(ST["rho"])


ws._remote_stop, ws._remote_stop_and_wait, ws._remote_handover = fake_rstop, fake_rswait, fake_rho


class FakeThread:
    def __init__(self, target=None, daemon=None, name=None, **kw):
        self.t, self.n = target, name

    def start(self):
        PENDING.append(self.t)
        LOGS["threads"].append(self.n)


class Thr:
    def __getattr__(self, n):
        return getattr(threading, n)

    Thread = FakeThread


ws.threading = Thr()

# ---- başlangıç projeleri ----------------------------------------------------------------------------------------------------
for name, ph in (("p1", "planned"), ("p2", "paused"), ("pd", "done"), ("pn", "paused"), ("pb", "planned"), ("pm", "planned"), ("pt", "planned")):
    sw.upsert_project(name, phase=ph)
sw.upsert_project("ph", phase="planned", host="ulak_31")
sw.upsert_project("po", phase="planned", only_task=True)
sw.upsert_project("ax", phase="planned", paths="aux")
with open(os.path.join(STEW, "services.json"), "w", encoding="utf-8") as f:
    json.dump({"varaka": {"url": "http://x", "match": "prefix"}}, f)

FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "deliveries.json", "PANIC", "stewards/aux/state.json",
         "stewards/aux/questions.json", "stewards/aux/log.jsonl", "stewards/aux/projects.json"]
DOCS = [f"{p}/TODO.md" for p in PROJ]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = None
    return out


LAST = {}


def delta():
    now = snap()
    out = {f: t for f, t in now.items() if LAST.get(f, "<unset>") != t}
    LAST.update(now)
    return out


def docs_snap():
    out = {}
    for d in DOCS:
        p = os.path.join(ROOT, d)
        out[d] = open(p, encoding="utf-8", newline="").read() if os.path.exists(p) else None
    return out


DLAST = {}


def ddelta():
    now = docs_snap()
    out = {f: t for f, t in now.items() if DLAST.get(f, "<unset>") != t}
    DLAST.update(now)
    return out


for p in ("p1", "p2", "pd", "pn", "pb", "pm", "ax"):
    with open(os.path.join(ROOT, p, "TODO.md"), "w", encoding="utf-8") as f:
        f.write("# TODO\n")
SEED = snap()
LAST.update(SEED)
SEED_DOCS = docs_snap()
DLAST.update(SEED_DOCS)
cases = []


def setfiles(files):
    for f, t in (files or {}).items():
        p = os.path.join(STEW, f)
        if t is None:
            if os.path.exists(p):
                os.remove(p)
        else:
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "w", encoding="utf-8") as fh:
                fh.write(t)


def setdocs(docs):
    for f, t in (docs or {}).items():
        p = os.path.join(ROOT, f)
        if t is None:
            if os.path.exists(p):
                os.remove(p)
        else:
            with open(p, "w", encoding="utf-8", newline="") as fh:
                fh.write(t)


DEFAULTS = {"cfg": {}, "hosts": {}, "quota": False, "live": {}, "running": [], "inst": {}, "fleet": [], "sub": [], "bg": [], "payload": {},
            "give": {"ok": True, "name": "x"}, "stop_res": {"ok": True}, "ho_res": {"ok": True}, "dlg_stuck": {}, "dlg_open": True, "dlg_reason": {},
            "waiting": {}, "rq": None, "rstop": {"ok": True, "name": "rn"}, "rswait": None, "rho": {"ok": True, "name": "rn"}, "known": ["ulak_31", "yuhem"],
            "fresh": [], "fresh_proc": False, "qs": None, "qs_aux": None, "files": None, "docs": None, "unseen_dir": False}


def run(name, kind, fn, *, now, args, **spec):
    sp = dict(DEFAULTS)
    sp.update(spec)
    NOW[0] = now
    ST.update({k: copy.deepcopy(sp[k]) for k in ("cfg", "hosts", "quota", "live", "running", "sub", "bg", "payload", "give", "stop_res", "ho_res",
                                                 "dlg_open", "waiting", "rq", "rstop", "rswait", "rho")})
    ST["fleet"] = list(sp["fleet"])
    ST["dlg_reason"] = {int(k): v for k, v in sp["dlg_reason"].items()}
    INST.clear()
    INST.update(copy.deepcopy(sp["inst"]))
    KNOWN.clear()
    KNOWN.update(sp["known"])
    STATUS.clear()
    for h in sp["fresh"]:
        STATUS[h] = {"ok": True, "last_ok_at": now}
    ws._DIALOG_STUCK.clear()
    ws._DIALOG_STUCK.update(copy.deepcopy(sp["dlg_stuck"]))
    if sp["fresh_proc"]:
        ws._DELIVERIES.clear()
        ws._DELIVERIES_LOADED = False
        ws._DID_DONE.clear()
    if sp["qs"] is not None:
        sw.save_questions(sp["qs"])
    if sp["qs_aux"] is not None:
        sw.save_questions(sp["qs_aux"], "aux")
    setfiles(sp["files"])
    setdocs(sp["docs"])
    pre = delta()
    pre_docs = ddelta()
    for L in LOGS.values():
        del L[:]
    recent0 = len(ws._ctx(args.get("sid", "default")).recent)
    try:
        res = fn()
    except Exception as e:  # noqa: BLE001
        res = {"exc": f"{type(e).__name__}: {e}"}
    bg = []
    while PENDING:
        PENDING.pop(0)()
        bg.append(len(LOGS["give"]))
    rec = ws._ctx(args.get("sid", "default")).recent
    LOGS["recent"].extend(copy.deepcopy(rec[:max(0, len(rec) - recent0)]))
    cases.append({"name": name, "kind": kind, "now": now, "args": args, "spec": {k: sp[k] for k in DEFAULTS if k not in ("qs", "qs_aux", "files", "docs")},
                  "pre": pre, "pre_docs": pre_docs, "res": res, "bg": bg,
                  **{k: copy.deepcopy(v) for k, v in LOGS.items()}, "files": delta(), "docs": ddelta(),
                  "n_deliv": len(ws._DELIVERIES), "deliv_ids": list(ws._DELIVERIES)[:1] + list(ws._DELIVERIES)[-1:],
                  "did_done": [list(k) for k in ws._DID_DONE]})


tick = [0]


def at():
    tick[0] += 10
    return T + tick[0]


LIVE1 = {"p1": [{"name": "p120261215", "pid": 101}]}
LIVE_ALL = {"p1": [{"name": "p120261215", "pid": 101}], "p120261215": [{"name": "p120261215", "pid": 101}],
            "pb": [{"name": "pb", "pid": 102}], "pm": [{"name": "pm", "pid": 103}], "p2": [{"name": "p2", "pid": 104}],
            "pd": [{"name": "pd", "pid": 105}], "pn": [{"name": "pn", "pid": 106}], "degnekci": [{"name": "degnekci", "pid": 107}],
            "ax": [{"name": "ax", "pid": 108}]}


def d(name, data, sid="default", **kw):
    run(name, "directive", lambda: ws.http_directive(data, sid), now=kw.pop("now", at()), args={"data": data, "sid": sid}, **kw)


# ---- A) temel akış -------------------------------------------------------------------------------------------------------------
d("a_invalid_empty_name", {"name": "", "text": "x"})
d("a_invalid_bad_name", {"name": "bad name!", "text": "x"})
d("a_human_live_session_ok_todo_added", {"name": "p1", "text": "şu işi yap ve bitir"}, live=LIVE_ALL, give={"ok": True, "name": "p120261215", "chars": 10})
d("a_repeat_same_text_todo_duplicate", {"name": "p1", "text": "şu işi yap ve bitir"}, live=LIVE_ALL)
d("a_empty_text_skipped", {"name": "p1", "text": "   "}, live=LIVE_ALL)
d("a_text_stripped_name_stripped", {"name": "  p1  ", "text": "  başka bir iş yap  "}, live=LIVE_ALL)
d("a_long_text_summary_capped", {"name": "p1", "text": "u" * 600}, live=LIVE_ALL)
d("a_model_effort_reason_start_flag", {"name": "p1", "text": "model ile iş", "model": "claude-sonnet-5-5", "effort": "medium", "reason": "r1",
                                       "start_if_stopped": False}, live=LIVE_ALL)
d("a_start_if_stopped_zero_is_false", {"name": "p1", "text": "sıfır bayrak", "start_if_stopped": 0}, live=LIVE_ALL)
d("a_reason_default_brain_not_stripped", {"name": "p1", "text": "neden yok", "reason": " "}, live=LIVE_ALL)
d("a_restart_reason_skips_todo", {"name": "p1", "text": "restart metni", "reason": "restart: manual"}, live=LIVE_ALL)
d("a_review_verify_reason_skips_todo", {"name": "p1", "text": "doğrulama", "reason": "review_verify x"}, live=LIVE_ALL)
d("a_give_not_ok_still_decorated", {"name": "p1", "text": "başarısız teslim"}, live=LIVE_ALL, give={"ok": False, "error": "send failed"})
d("a_give_raises", {"name": "p1", "text": "istisna"}, live=LIVE_ALL, give="raise:boom")
d("a_give_returns_ok_skipped", {"name": "p1", "text": "atlanan"}, live=LIVE_ALL, give={"ok": True, "name": "p1", "skipped": "wake_repeat"})
d("a_unknown_session", {"name": "zzz", "text": "bilinmeyen"})
d("a_adhoc_running_session", {"name": "adhoc", "text": "kayıtsız oturum"}, running=["adhoc"])
d("a_adhoc_instance_exists", {"name": "adh2", "text": "instance"}, inst={"adh2": {"blueprint": ""}})
d("a_adhoc_in_fleet", {"name": "adh3", "text": "filo"}, fleet=["adh3"])
d("a_derived_session_name", {"name": "p120261215", "text": "tarihli oturum"}, live=LIVE_ALL)
d("a_nudge_human_not_skipped_devam", {"name": "p1", "text": "devam: bu işe"}, live=LIVE_ALL)
d("a_aux_sid", {"name": "ax", "text": "aux kimliği direktifi"}, sid="aux", live=LIVE_ALL)
d("a_numeric_text", {"name": "p1", "text": 12345}, live=LIVE_ALL)
d("a_no_todo_file_project", {"name": "pt", "text": "todo yok"}, live=LIVE_ALL, running=["pt"])
d("a_remote_project_remote_disabled", {"name": "ph", "text": "uzak proje"}, hosts={"ph": "ulak_31"})
d("a_remote_project_ok_fresh", {"name": "ph", "text": "uzak proje taze"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"])
d("a_remote_project_host_down", {"name": "ph", "text": "uzak proje bayat"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True})
d("a_host_mismatch_local_flag", {"name": "ph", "text": "yerel bayrak", "host": "local"}, hosts={"ph": "ulak_31"})
d("a_host_unknown", {"name": "p1", "text": "bilinmeyen host", "host": "nowhere"}, live=LIVE_ALL)
d("a_host_falsy_zero", {"name": "p1", "text": "sıfır host", "host": 0}, live=LIVE_ALL)

# ---- B) _did yinelenme ---------------------------------------------------------------------------------------------------------
d("b_did_bad_format", {"name": "p1", "text": "kötü did", "_did": "XYZ"}, live=LIVE_ALL)
d("b_did_first_ok_recorded", {"name": "p1", "text": "did işi bir", "_did": "aabbccddeeff"}, live=LIVE_ALL, give={"ok": True, "name": "p120261215"})
d("b_did_repeat_returns_duplicate", {"name": "p1", "text": "did işi bir", "_did": "aabbccddeeff"}, live=LIVE_ALL)
d("b_did_failed_not_recorded", {"name": "p1", "text": "did işi iki", "_did": "112233445566"}, live=LIVE_ALL, give={"ok": False, "error": "x"})
d("b_did_failed_retry_runs_again", {"name": "p1", "text": "did işi iki", "_did": "112233445566"}, live=LIVE_ALL)
d("b_did_other_sid_independent", {"name": "ax", "text": "aux did", "_did": "aabbccddeeff"}, sid="aux", live=LIVE_ALL)
d("b_did_fresh_proc_forgets", {"name": "p1", "text": "did işi bir", "_did": "aabbccddeeff"}, live=LIVE_ALL, fresh_proc=True)

# ---- C) aktör kapıları: drain/kota/panik/kuru kip --------------------------------------------------------------------------------
d("c_brain_drain", {"name": "p1", "text": "x", "actor": "brain"}, live=LIVE_ALL, cfg={"drain": True})
d("c_extension_drain", {"name": "p1", "text": "x", "actor": "extension"}, live=LIVE_ALL, cfg={"drain": True})
d("c_human_drain_allowed", {"name": "p1", "text": "insan drain açıkken"}, live=LIVE_ALL, cfg={"drain": True})
d("c_brain_quota", {"name": "p1", "text": "x", "actor": "brain"}, live=LIVE_ALL, quota=True)
d("c_extension_quota", {"name": "p1", "text": "x", "actor": "extension"}, live=LIVE_ALL, quota=True)
d("c_human_quota_allowed", {"name": "p1", "text": "kota insan"}, live=LIVE_ALL, quota=True)
d("c_brain_panic", {"name": "p1", "text": "x", "actor": "brain"}, live=LIVE_ALL, files={"PANIC": "1 test"})
d("c_extension_panic", {"name": "p1", "text": "x", "actor": "extension"}, live=LIVE_ALL)
d("c_human_panic_allowed", {"name": "p1", "text": "panik insan"}, live=LIVE_ALL, files={"PANIC": None})
d("c_brain_observe_dry", {"name": "p1", "text": "kuru kip", "actor": "brain", "reason": "r" * 300}, live=LIVE_ALL, cfg={"mode": "observe"})
d("c_brain_observe_dry_host_flag", {"name": "p1", "text": "kuru host", "actor": "brain", "host": "ulak_31"}, live=LIVE_ALL, cfg={"mode": "observe"})
d("c_brain_panic_draining", {"name": "p1", "text": "panik", "actor": "brain"}, live=LIVE_ALL, files={"PANIC": "x"})
d("c_human_panic_applies", {"name": "p1", "text": "insan panikte"}, live=LIVE_ALL)
d("c_after_panic", {"name": "p1", "text": "panik bitti", "actor": "brain"}, live=LIVE_ALL, files={"PANIC": None})
d("c_human_observe_applies", {"name": "p1", "text": "insan observe"}, live=LIVE_ALL, cfg={"mode": "observe"})
d("c_brain_target_denied_unregistered", {"name": "adhoc", "text": "x", "actor": "brain"}, running=["adhoc"])
d("c_brain_service_session", {"name": "varaka1", "text": "x", "actor": "brain"})
d("c_brain_remote_down_observe_dry", {"name": "ph", "text": "x", "actor": "brain"}, hosts={"ph": "ulak_31"}, cfg={"mode": "observe", "remote_actions": True})
d("c_brain_remote_disabled_observe_dry", {"name": "ph", "text": "x", "actor": "brain"}, hosts={"ph": "ulak_31"}, cfg={"mode": "observe"})
d("c_brain_remote_disabled_act_denied", {"name": "ph", "text": "x", "actor": "brain"}, hosts={"ph": "ulak_31"})
d("c_brain_reviewer_role", {"name": "p1", "text": "x", "actor": "brain"}, sid="aux", cfg={"role": "reviewer"})

# ---- D) üst model kapısı -------------------------------------------------------------------------------------------------------
OPUS = {"name": "pb", "text": "ağır iş", "actor": "brain", "model": "claude-opus-5-5", "effort": "high"}
d("d_non_generic_passes", OPUS, live=LIVE_ALL)
d("d_generic_opens_question", OPUS, live=LIVE_ALL, cfg={"role": "generic"})
d("d_generic_again_same_question", OPUS, live=LIVE_ALL, cfg={"role": "generic"})
d("d_generic_effort_only", {"name": "pb", "text": "ağır iş", "actor": "brain", "effort": "xhigh"}, live=LIVE_ALL, cfg={"role": "generic"})
d("d_generic_sonnet_passes", {"name": "pb", "text": "hafif", "actor": "brain", "model": "claude-sonnet-5-5", "effort": "medium"}, live=LIVE_ALL,
  cfg={"role": "generic"})
d("d_generic_human_bypass", {"name": "pb", "text": "insan opus", "model": "claude-opus-5-5"}, live=LIVE_ALL, cfg={"role": "generic"})
d("d_generic_extension_bypass", {"name": "pb", "text": "uzantı opus", "actor": "extension", "model": "claude-opus-5-5"}, live=LIVE_ALL,
  cfg={"role": "generic"})
d("d_generic_en_options", {"name": "ax", "text": "aux ağır", "actor": "brain", "model": "claude-fable-5"}, sid="aux", live=LIVE_ALL, cfg={"role": "generic"})
UPQ = sw.upper_tier_question_text("pm", "claude-opus-5-5", "high", "tr")
d("d_generic_approved_passes", {"name": "pm", "text": "onaylı ağır", "actor": "brain", "model": "claude-opus-5-5", "effort": "high"}, live=LIVE_ALL,
  cfg={"role": "generic"}, qs=[sw.Question(id="up1", project="", text=UPQ, created_at=T, status="answered", answer="onayla", source="upper_model", key="K1",
                                          answered_at=T + 5, answered_by="owner_panel")])
d("d_generic_rejected_answer", {"name": "pm", "text": "reddedilmiş", "actor": "brain", "model": "claude-opus-5-5", "effort": "low"}, live=LIVE_ALL,
  cfg={"role": "generic"}, qs=[sw.Question(id="up2", project="", text=sw.upper_tier_question_text("pm", "claude-opus-5-5", "low", "tr"), created_at=T,
                                          status="answered", answer="reddet", source="upper_model", key="K2", answered_at=T + 5, answered_by="owner_panel")])

# ---- E) beyin kapıları: only_task / owner_pending / erteleme --------------------------------------------------------------------
B = lambda **k: {"name": "pb", "text": "beyin işi yap", "actor": "brain", **k}
d("e_brain_only_task", {"name": "po", "text": "x", "actor": "brain"}, running=["po"], live={"po": [{"name": "po", "pid": 120}]})
d("e_brain_ok_idle", B(), live=LIVE_ALL, payload={"sessions": [{"name": "pb", "running": True, "busy": False, "host": ""}]})
d("e_brain_registers_outcome", B(text="sonuç kaydı yap"), live=LIVE_ALL, give={"ok": True, "name": "pb"})
d("e_brain_ok_skipped_not_registered", B(text="atla"), live=LIVE_ALL, give={"ok": True, "name": "pb", "skipped": "wake_repeat"})
d("e_brain_dry_not_registered", B(text="kuru sonuç"), live=LIVE_ALL, give={"ok": True, "dry": True})
d("e_brain_defer_busy", B(), live=LIVE_ALL, payload={"sessions": [{"name": "pb", "running": True, "busy": True, "host": ""}]})
d("e_brain_defer_busy_other_session_same_project", B(), live=LIVE_ALL,
  payload={"sessions": [{"name": "pb20261215", "running": True, "busy": True, "host": ""}]})
d("e_brain_defer_ignores_remote_and_stopped", B(), live=LIVE_ALL,
  payload={"sessions": [{"name": "pb", "running": True, "busy": True, "host": "ulak_31"}, {"name": "pb", "running": False, "busy": True, "host": ""}]})
d("e_brain_defer_busy_string_not_true", B(), live=LIVE_ALL, payload={"sessions": [{"name": "pb", "running": True, "busy": "yes", "host": ""}]})
d("e_brain_defer_recent_directive", B(), live=LIVE_ALL, payload={"sessions": [{"name": "pb", "running": True, "busy": False, "host": ""}]},
  files={"state.json": json.dumps({"last_directive_at": {"pb": T + 5000 - 30}})}, now=T + 5000)
d("e_brain_defer_recent_via_session_row", B(), live=LIVE_ALL, payload={"sessions": [{"name": "pb20261215", "running": True, "busy": False, "host": ""}]},
  files={"state.json": json.dumps({"last_directive_at": {"pb20261215": T + 5100 - 60}})}, now=T + 5100)
d("e_brain_defer_old_directive_ok", B(), live=LIVE_ALL, payload={"sessions": [{"name": "pb", "running": True, "busy": False, "host": ""}]},
  files={"state.json": json.dumps({"last_directive_at": {"pb": T + 5200 - 91}})}, now=T + 5200)
d("e_brain_defer_subagent", B(), live={"pb": [{"name": "pb", "pid": 102}]}, sub=["pb"], payload={"sessions": []})
d("e_brain_defer_bg_shells", B(), live={"pb": [{"name": "pb", "pid": 102}]}, sub=["pb"],
  bg=[("pb", "sleep 9999", 4000.0), ("pb", "tail -f x", 2000.0), ("pb", "cmd'quote", 1900.5), ("pb", "dördüncü", 1800.0)])
d("e_brain_defer_live_none_no_bg", B(), live={}, payload={"sessions": [{"name": "pb", "running": True, "busy": True, "host": ""}]})
d("e_brain_remote_host_skips_defer", {"name": "ph", "text": "uzak beyin", "actor": "brain"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"],
  payload={"sessions": [{"name": "ph", "running": True, "busy": True, "host": ""}]})
OQ = lambda: [sw.Question(id="op1", project="pb", text="reddedilen soru?", created_at=T, status="open", key="KOP1", source="")]
d("e_brain_owner_pending", B(), live=LIVE_ALL, payload={"sessions": []}, qs=OQ(),
  files={"state.json": json.dumps({"brain_denied": {"op1": T}})})
d("e_brain_owner_pending_by_source", B(), live=LIVE_ALL, payload={"sessions": []},
  qs=[sw.Question(id="op2", project="", text="kaynaklı soru?", created_at=T, status="open", key="KOP2", source="pb")],
  files={"state.json": json.dumps({"brain_denied": {"op2": T}})})
d("e_brain_owner_pending_answered_passes", B(), live=LIVE_ALL, payload={"sessions": []},
  qs=[sw.Question(id="op3", project="pb", text="cevaplanmış?", created_at=T, status="answered", key="KOP3", source="", answer="tamam")],
  files={"state.json": json.dumps({"brain_denied": {"op3": T}})})
d("e_brain_denied_other_project_passes", B(), live=LIVE_ALL, payload={"sessions": []},
  qs=[sw.Question(id="op4", project="p1", text="başka proje?", created_at=T, status="open", key="KOP4", source="")],
  files={"state.json": json.dumps({"brain_denied": {"op4": T}})})
d("e_brain_ad_hoc_name_project_key", {"name": "po20261215", "text": "x", "actor": "brain"}, running=["po20261215"])

# ---- F) uzantı park ---------------------------------------------------------------------------------------------------------------
X = lambda **k: {"name": "p1", "text": "okuma listesi notu", "actor": "extension", **k}
d("f_ext_live_session_normal_path", X(), live=LIVE_ALL)
d("f_ext_closed_session_parked", X(), live={})
d("f_ext_closed_session_parked_again_duplicate", X(), live={})
d("f_ext_paused_project_parked_even_if_live", X(name="p2", text="duran proje notu"), live=LIVE_ALL)
d("f_ext_done_project_parked", X(name="pd", text="biten proje notu"), live={})
d("f_ext_unregistered_closed", X(name="adhoc", text="kayıtsız"), live={}, running=["adhoc"], cfg={})
d("f_ext_remote_project_closed", X(name="ph", text="uzak"), hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"], live={})
d("f_ext_no_todo_closed", X(name="pt", text="todo yok"), live={})
d("f_ext_text_whitespace_collapsed", X(text="  çok   boşluklu\n\nmetin\t sonu "), live={})
d("f_ext_todo_no_trailing_newline", X(name="pm", text="satır sonu yok"), live={}, docs={"pm/TODO.md": "# TODO\n- [ ] eski"})
d("f_ext_todo_crlf", X(name="pm", text="crlf dosya"), live={}, docs={"pm/TODO.md": "# TODO\r\n"})
d("f_ext_todo_empty_file", X(name="pm", text="boş dosya"), live={}, docs={"pm/TODO.md": ""})
d("f_ext_unicode_file", X(name="pm", text="ünlü"), live={}, docs={"pm/TODO.md": "# TODO ü\n"})

# ---- G) iş yok yeniden açılışı + faz kuralları -------------------------------------------------------------------------------------
d("g_human_paused_reopens_phase", {"name": "p2", "text": "duran projeye yeni iş"}, live=LIVE_ALL)
d("g_human_done_reopens_phase", {"name": "pd", "text": "biten projeye yeni iş"}, live=LIVE_ALL)
sw.upsert_project("p2", phase="paused")
sw.upsert_project("pd", phase="done")
d("g_keep_phase_wrapup_text", {"name": "p2", "text": "toparla, commit+push+READY FOR HANDOVER yaz"}, live=LIVE_ALL)
d("g_keep_phase_flag", {"name": "pd", "text": "şunu yap", "keep_phase": True}, live=LIVE_ALL)
d("g_keep_phase_flag_truthy_not_true", {"name": "p2", "text": "şunu yap", "keep_phase": 1}, live=LIVE_ALL)
d("g_brain_paused_not_reopened", {"name": "p2", "text": "beyin duran projeye", "actor": "brain"}, live=LIVE_ALL, payload={"sessions": []})
sw.upsert_project("p2", phase="paused")
d("g_no_work_reopen_human", {"name": "pn", "text": "iş yok sonrası yeni iş"}, live=LIVE_ALL,
  files={"state.json": json.dumps({"no_work_paused": {"pn": T, "other": T}, "keep": 1})})
sw.upsert_project("pn", phase="paused")
d("g_no_work_reopen_brain_only_state_and_phase", {"name": "pn", "text": "beyin iş yok sonrası", "actor": "brain"}, live=LIVE_ALL, payload={"sessions": []},
  files={"state.json": json.dumps({"no_work_paused": {"pn": T}, "fresh_start": {"x": 1}})})
sw.upsert_project("pn", phase="paused")
d("g_no_work_not_listed_no_reopen_state", {"name": "pn", "text": "listede yok"}, live=LIVE_ALL, files={"state.json": json.dumps({"no_work_paused": {"zz": T}})})
d("g_no_work_keep_phase_skips", {"name": "pn", "text": "x", "keep_phase": True}, live=LIVE_ALL,
  files={"state.json": json.dumps({"no_work_paused": {"pn": T}})})
d("g_no_work_planned_project_no_reopen", {"name": "pb", "text": "planlı proje"}, live=LIVE_ALL,
  files={"state.json": json.dumps({"no_work_paused": {"pb": T}})})

# ---- H) kuyruklu yol ---------------------------------------------------------------------------------------------------------------
d("h_queue_no_session_queues", {"name": "p1", "text": "kuyruk işi bir", "queue": True}, live={}, give={"ok": True, "name": "p1", "started": True})
d("h_queue_give_fails_twice_failed_notified", {"name": "p1", "text": "kuyruk işi iki", "queue": True}, live={}, give=[{"ok": False, "error": "e1"}, {"ok": False, "error": "e2"}])
d("h_queue_first_fails_second_ok", {"name": "p1", "text": "kuyruk işi üç", "queue": True}, live={}, give=[{"ok": False, "error": "e1"}, {"ok": True, "name": "p1"}])
d("h_queue_draining_code_no_retry", {"name": "p1", "text": "kuyruk işi dört", "queue": True}, live={}, give={"ok": False, "code": "start_backoff", "error": "geri çekil"})
d("h_queue_give_raises", {"name": "p1", "text": "kuyruk işi beş", "queue": True}, live={}, give="raise:patladı")
d("h_queue_error_text_capped", {"name": "p1", "text": "kuyruk işi altı", "queue": True}, live={}, give={"ok": False, "error": "e" * 400})
d("h_queue_ok_skipped_todo_recorded", {"name": "p1", "text": "kuyruk işi yedi", "queue": True}, live={}, give={"ok": True, "name": "p1", "skipped": "ho_on_open"})
d("h_queue_client_did", {"name": "p1", "text": "kuyruk işi sekiz", "queue": True, "_did": "0a1b2c3d4e5f"}, live={}, give={"ok": True, "name": "p1"})
d("h_queue_client_did_duplicate", {"name": "p1", "text": "kuyruk işi sekiz", "queue": True, "_did": "0a1b2c3d4e5f"}, live={})
d("h_queue_bad_did", {"name": "p1", "text": "x", "queue": True, "_did": "nope"}, live={})
d("h_queue_session_live_direct_path", {"name": "p1", "text": "oturum var", "queue": True}, live=LIVE_ALL)
d("h_queue_actor_set_direct_path", {"name": "p1", "text": "aktörlü", "queue": True, "actor": "extension"}, live=LIVE_ALL)
d("h_queue_not_bool_true_direct", {"name": "p1", "text": "kuyruk 1", "queue": 1}, live={})
d("h_queue_start_if_stopped_false_direct", {"name": "p1", "text": "kuyruk sf", "queue": True, "start_if_stopped": False}, live={})
d("h_queue_remote_name_direct", {"name": "ph", "text": "uzak kuyruk", "queue": True}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"], live={})
d("h_queue_aux_sid", {"name": "ax", "text": "aux kuyruk", "queue": True}, sid="aux", live={}, give={"ok": True, "name": "ax"})
d("h_queue_name_empty_invalid", {"name": "", "text": "x", "queue": True}, live={})


def many():
    for i in range(203):
        ws.http_directive({"name": "p1", "text": f"toplu {i}", "queue": True}, "default")
    return None


run("h_queue_many_keeps_200", "many", many, now=at(), args={"n": 203, "sid": "default"}, live={}, give={"ok": True, "name": "p1"})

# ---- I) teslim durumu ---------------------------------------------------------------------------------------------------------------
LAST_DID = list(ws._DELIVERIES)[-1]
FIRST_DID = list(ws._DELIVERIES)[0]


def status(name, did, **kw):
    run(name, "status", lambda: ws.http_directive_status({"id": [did]} if did is not None else {}), now=kw.pop("now", at()), args={"id": did}, **kw)


status("i_status_unknown", "ffffffffffff")
status("i_status_known_last", LAST_DID)
status("i_status_known_first", FIRST_DID)
status("i_status_list_tail_20", None)
status("i_status_empty_id_is_list", "")
status("i_status_after_restart_queued_lost", None, fresh_proc=True,
       files={"deliveries.json": json.dumps({"aaaaaaaaaaaa": {"id": "aaaaaaaaaaaa", "name": "p1", "status": "queued", "at": 1.5},
                                             "bbbbbbbbbbbb": {"id": "bbbbbbbbbbbb", "name": "p1", "status": "delivered", "done_at": 2.5}, "cccccccccccc": 5,
                                             "dddddddddddd": {"id": "dddddddddddd", "name": "p9", "status": "failed", "reason": "x"}})})
status("i_status_lost_id", "aaaaaaaaaaaa")
status("i_status_corrupt_file_ignored", "aaaaaaaaaaaa", fresh_proc=True, files={"deliveries.json": "{bozuk"})
status("i_status_non_dict_file_ignored", None, fresh_proc=True, files={"deliveries.json": "[1,2]"})
status("i_status_file_missing", None, fresh_proc=True, files={"deliveries.json": None})
TODO_TXT = "# TODO\n- [ ] (2023-11-14, direktif t1t1t1t1t1t1) açık iş\n- [x] (2023-11-14, direktif t2t2t2t2t2t2) kapalı iş\n"
d("i_seed_todo_for_state", {"name": "p1", "text": "todo durumu için", "_did": "abcdef012345", "queue": True}, live={}, docs={"p1/TODO.md": TODO_TXT})
status("i_status_todo_open", "abcdef012345", docs={"p1/TODO.md": "# TODO\n- [ ] (2023-11-14, direktif abcdef012345) iş\n"})
status("i_status_todo_closed", "abcdef012345", docs={"p1/TODO.md": "# TODO\n- [x] (2023-11-14, direktif abcdef012345) iş\n"})
status("i_status_todo_missing_line", "abcdef012345", docs={"p1/TODO.md": "# TODO\n"})
status("i_status_todo_crlf_open", "abcdef012345", docs={"p1/TODO.md": "# TODO\r\n- [ ] (2023-11-14, direktif abcdef012345) iş\r\n"})
status("i_status_todo_no_file", "abcdef012345", docs={"p1/TODO.md": None})

# ---- J) restart --------------------------------------------------------------------------------------------------------------------
def rs(name, data, sid="default", **kw):
    run(name, "restart", lambda: ws.http_restart(data, sid), now=kw.pop("now", at()), args={"data": data, "sid": sid}, **kw)


docs_reset = {"p1/TODO.md": "# TODO\n"}
rs("j_invalid_name", {"name": "", "reason": "x"})
rs("j_local_live_stop_then_directive", {"name": "p1", "reason": "model değişimi", "text": "yeniden başla"}, live=LIVE_ALL, docs=docs_reset, give={"ok": True, "name": "p1"})
rs("j_local_two_live_sessions_stops_name", {"name": "p1", "reason": "x"}, live={"p1": [{"name": "p120261215", "pid": 101}, {"name": "p120261216", "pid": 109}]})
rs("j_local_no_live_just_directive", {"name": "p1", "reason": "kapalıydı"}, live={})
rs("j_local_stop_fails_returns_stop_res", {"name": "p1", "reason": "x"}, live=LIVE_ALL, stop_res={"ok": False, "error": "not tmux"})
rs("j_local_dialog_refusal_blocks", {"name": "p1", "reason": "x"}, live=LIVE_ALL, dlg_reason={"101": "permission_prompt"})
rs("j_local_dialog_refusal_force_human_bypass", {"name": "p1", "reason": "x", "force": True}, live=LIVE_ALL, dlg_reason={"101": "permission_prompt"})
rs("j_local_dialog_refusal_force_but_brain", {"name": "pb", "reason": "x", "force": True, "actor": "brain"}, live=LIVE_ALL, dlg_reason={"102": "trust"},
   payload={"sessions": []})
rs("j_local_dialog_second_session_blocks", {"name": "p1", "reason": "x"}, live={"p1": [{"name": "p120261215", "pid": 101}, {"name": "p120261216", "pid": 109}]},
   dlg_reason={"109": "choice"})
rs("j_brain_dialog_stuck_refused", {"name": "pb", "reason": "x", "actor": "brain", "model": ""}, live=LIVE_ALL, payload={"sessions": []},
   dlg_stuck={"pb": {"kind": "permission", "head": "H" * 300}}, dlg_open=True)
rs("j_brain_dialog_stuck_unknown_kind", {"name": "pb", "reason": "x", "actor": "brain"}, live=LIVE_ALL, payload={"sessions": []},
   dlg_stuck={"pb": {"kind": "", "head": ""}}, dlg_open=True)
rs("j_brain_dialog_stuck_closed_continues", {"name": "pb", "reason": "x", "actor": "brain"}, live=LIVE_ALL, payload={"sessions": []},
   dlg_stuck={"pb": {"kind": "trust", "head": "h"}}, dlg_open=False)
rs("j_human_dialog_stuck_ignored", {"name": "pb", "reason": "x"}, live=LIVE_ALL, dlg_stuck={"pb": {"kind": "trust", "head": "h"}}, dlg_open=True)
rs("j_upper_model_denied_before_stop", {"name": "pb", "reason": "x", "actor": "brain", "model": "claude-opus-5-5"}, live=LIVE_ALL, cfg={"role": "generic"})
rs("j_brain_blocks_before_stop_drain", {"name": "pb", "reason": "x", "actor": "brain"}, live=LIVE_ALL, cfg={"drain": True})
rs("j_brain_blocks_only_task", {"name": "po", "reason": "x", "actor": "brain"}, live={"po": [{"name": "po", "pid": 120}]})
rs("j_gate_denied_unregistered_brain", {"name": "adhoc", "reason": "x", "actor": "brain"}, running=["adhoc"])
rs("j_gate_observe_brain_dry", {"name": "pb", "reason": "x", "actor": "brain"}, live=LIVE_ALL, cfg={"mode": "observe"})
rs("j_remote_ok", {"name": "ph", "reason": "uzak", "text": "yeniden"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"])
rs("j_remote_stop_fails", {"name": "ph", "reason": "uzak"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"],
   rswait={"ok": False, "error": "stop sent but 'rn' still running on ulak_31 after 60 s", "code": "stop_not_confirmed", "host": "ulak_31"})
rs("j_remote_question_open", {"name": "ph", "reason": "uzak"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"],
   rq={"name": "ph20261215", "open": True})
rs("j_remote_waiting_for", {"name": "ph", "reason": "uzak"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"],
   rq={"name": "ph20261215", "open": False, "waiting_for": "permission"})
rs("j_remote_row_not_waiting_continues", {"name": "ph", "reason": "uzak"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"],
   rq={"name": "ph20261215", "open": False})
rs("j_remote_force_human_bypass", {"name": "ph", "reason": "uzak", "force": True}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"],
   rq={"name": "ph20261215", "open": True})
rs("j_remote_disabled_denied", {"name": "ph", "reason": "uzak"}, hosts={"ph": "ulak_31"})
rs("j_aux_sid", {"name": "ax", "reason": "aux", "text": "aux yeniden"}, sid="aux", live=LIVE_ALL)
rs("j_reason_none_text_none", {"name": "p1"}, live=LIVE_ALL)

# ---- K) stop ----------------------------------------------------------------------------------------------------------------------
def stp(name, data, sid="default", **kw):
    run(name, "stop", lambda: ws.http_stop(data, sid), now=kw.pop("now", at()), args={"data": data, "sid": sid}, **kw)


sw.upsert_project("p2", phase="paused")
stp("k_human_registered_project_handover_first", {"name": "p1", "reason": "panel"}, live=LIVE_ALL, ho_res={"ok": True, "name": "p120261215"})
stp("k_human_registered_handover_fails", {"name": "p1", "reason": "panel"}, live=LIVE_ALL, ho_res={"ok": False, "error": "question_open", "code": "question_open"})
stp("k_human_force_plain_stop", {"name": "p1", "reason": "zorla", "force": True}, live=LIVE_ALL)
stp("k_human_force_stop_fails", {"name": "p1", "reason": "zorla", "force": True}, live=LIVE_ALL, stop_res={"ok": False, "error": "no such"})
stp("k_human_unregistered_plain_stop", {"name": "adhoc", "reason": "x"}, running=["adhoc"], live={"adhoc": [{"name": "adhoc", "pid": 130}]})
stp("k_human_brain_session_plain_stop", {"name": "degnekci", "reason": "beyin"}, live=LIVE_ALL)
stp("k_brain_active_project_refused", {"name": "pb", "reason": "x", "actor": "brain"}, live=LIVE_ALL, payload={"sessions": []})
stp("k_brain_paused_project_handover_and_cooldown", {"name": "p2", "reason": "bitti", "actor": "brain"}, live=LIVE_ALL, ho_res={"ok": True, "name": "p2"})
stp("k_brain_done_project_handover", {"name": "pd", "reason": "bitti", "actor": "brain"}, live=LIVE_ALL)
stp("k_brain_cooldown_prunes_old", {"name": "pd", "reason": "tekrar", "actor": "brain"}, live=LIVE_ALL, now=T + 90000,
    files={"state.json": json.dumps({"brain_stopped": {"old": T, "fresh": T + 89000, "strn": str(T + 89500), "none": None}, "ho_pending": {"zz": 1.0}})})
stp("k_brain_waiting_refused", {"name": "pd", "reason": "bitti", "actor": "brain"}, live=LIVE_ALL, waiting={"pd": "permission"})
stp("k_brain_waiting_other_session_second", {"name": "p1", "reason": "x", "actor": "brain"},
    live={"p1": [{"name": "p120261215", "pid": 101}, {"name": "p120261216", "pid": 109}]}, waiting={"p120261216": "choice"})
stp("k_brain_stop_unregistered_plain", {"name": "adhoc", "reason": "x", "actor": "brain"}, running=["adhoc"], live={"adhoc": [{"name": "adhoc", "pid": 130}]})
stp("k_brain_target_denied_unregistered", {"name": "zzz", "reason": "x", "actor": "brain"})
stp("k_brain_brain_session_stop", {"name": "degnekci", "reason": "beyin", "actor": "brain"}, live=LIVE_ALL)
stp("k_brain_stop_fails_no_cooldown", {"name": "pd", "reason": "x", "actor": "brain"}, live=LIVE_ALL, ho_res={"ok": False, "error": "busy"}, files={"state.json": None})
stp("k_observe_brain_dry", {"name": "pd", "reason": "x", "actor": "brain"}, live=LIVE_ALL, cfg={"mode": "observe"})
stp("k_remote_ok", {"name": "ph", "reason": "uzak"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"])
stp("k_remote_brain_cooldown", {"name": "ph", "reason": "uzak", "actor": "brain"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"])
RKW = dict(hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"])
stp("k_remote_brain_waiting", {"name": "ph", "reason": "x", "actor": "brain"}, rq={"name": "ph20261215", "open": False, "waiting_for": "permission"}, **RKW)
sw.upsert_project("ph", phase="done")
stp("k_remote_brain_done_handover_then_close", {"name": "ph", "reason": "bitti", "actor": "brain"}, rho={"ok": True, "name": "ph20261215", "host": "ulak_31"}, **RKW)
stp("k_remote_brain_done_no_name", {"name": "ph", "reason": "bitti", "actor": "brain"}, rho={"ok": True, "host": "ulak_31"}, **RKW)
stp("k_remote_brain_done_handover_fails", {"name": "ph", "reason": "bitti", "actor": "brain"}, rho={"ok": False, "error": "question_open", "code": "question_open"}, **RKW)
stp("k_remote_human_done_plain", {"name": "ph", "reason": "uzak"}, **RKW)
sw.upsert_project("ph", phase="planned")
stp("k_remote_fails", {"name": "ph", "reason": "uzak"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"],
    rstop={"ok": False, "error": "host_down", "code": "host_down", "host": "ulak_31"})
stp("k_remote_disabled", {"name": "ph", "reason": "uzak"}, hosts={"ph": "ulak_31"})
stp("k_empty_name", {"name": "", "reason": "x"})
stp("k_aux_sid", {"name": "ax", "reason": "aux"}, sid="aux", live=LIVE_ALL)
stp("k_name_no_reason", {"name": "p1"}, live=LIVE_ALL)

# ---- L) panel durdur ----------------------------------------------------------------------------------------------------------------
def hs(name, nm, sid="default", **kw):
    run(name, "human_stop", lambda: ws.human_stop_with_ho(nm, sid), now=kw.pop("now", at()), args={"name": nm, "sid": sid}, **kw)


hs("l_registered_local_act", "p1", live=LIVE_ALL)
hs("l_observe_none", "p1", live=LIVE_ALL, cfg={"mode": "observe"})
hs("l_disabled_none", "p1", live=LIVE_ALL, cfg={"enabled": False})
hs("l_remote_none", "ph", hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"])
hs("l_brain_session_none", "degnekci", live=LIVE_ALL)
hs("l_unregistered_none", "adhoc", running=["adhoc"], live={"adhoc": [{"name": "adhoc", "pid": 130}]})
hs("l_handover_fails_returns_res", "p1", live=LIVE_ALL, ho_res={"ok": False, "error": "x"})

# ---- M) handover ---------------------------------------------------------------------------------------------------------------------
def hov(name, data, sid="default", **kw):
    run(name, "handover", lambda: ws.http_handover(data, sid), now=kw.pop("now", at()), args={"data": data, "sid": sid}, **kw)


Q_OPEN = lambda: [sw.Question(id="hq1", project="p1", text="açık soru burada?", created_at=T, status="open", key="KH1", source=""),
                  sw.Question(id="hq2", project="", text="kaynaklı?", created_at=T, status="open", key="KH2", source="p120261215"),
                  sw.Question(id="hq3", project="p1", text="cevaplanmış?", created_at=T, status="answered", key="KH3", source="", answer="x")]
hov("m_local_ok_no_questions", {"name": "p1"}, live=LIVE_ALL, qs=[], ho_res={"ok": True, "name": "p120261215"})
hov("m_local_ok_with_open_questions_extra", {"name": "p1"}, live=LIVE_ALL, qs=Q_OPEN(), ho_res={"ok": True, "name": "p120261215"})
hov("m_local_en_lang_extra", {"name": "ax"}, sid="aux", live=LIVE_ALL, qs_aux=[sw.Question(id="hq9", project="ax", text="aux open question?", created_at=T, status="open", key="KH9", source="")],
    ho_res={"ok": True, "name": "ax"})
hov("m_local_fails_no_pending", {"name": "p1"}, live=LIVE_ALL, ho_res={"ok": False, "error": "question_open", "code": "question_open"})
hov("m_local_two_sessions_name_as_is", {"name": "p1"}, live={"p1": [{"name": "p120261215", "pid": 101}, {"name": "p120261216", "pid": 109}]},
    ho_res={"ok": True})
hov("m_local_unregistered_name", {"name": "adhoc", "actor": "human"}, running=["adhoc"], live={"adhoc": [{"name": "adhoc", "pid": 130}]})
hov("m_brain_target_denied_unregistered", {"name": "adhoc", "actor": "brain"}, running=["adhoc"])
hov("m_brain_panic_dry", {"name": "p1", "actor": "brain"}, live=LIVE_ALL, files={"PANIC": "x"})
hov("m_human_panic_applies", {"name": "p1"}, live=LIVE_ALL)
stp("m_brain_panic_stop_dry", {"name": "pd", "reason": "x", "actor": "brain"}, live=LIVE_ALL)
rs("m_brain_panic_restart_dry", {"name": "pb", "reason": "x", "actor": "brain"}, live=LIVE_ALL, files={"PANIC": "x"})
hov("m_brain_after_panic", {"name": "p1", "actor": "brain"}, live=LIVE_ALL, files={"PANIC": None})
hov("m_brain_observe_dry", {"name": "p1", "actor": "brain"}, live=LIVE_ALL, cfg={"mode": "observe"})
hov("m_brain_registered_ok", {"name": "pb", "actor": "brain"}, live=LIVE_ALL, payload={"sessions": []})
hov("m_remote_ok", {"name": "ph"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"], rho={"ok": True, "name": "ph20261215", "host": "ulak_31"})
hov("m_remote_ok_no_name", {"name": "ph"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"], rho={"ok": True, "host": "ulak_31"})
hov("m_remote_fails", {"name": "ph"}, hosts={"ph": "ulak_31"}, cfg={"remote_actions": True}, fresh=["ulak_31"], rho={"ok": False, "error": "host_down", "code": "host_down"})
hov("m_remote_disabled", {"name": "ph"}, hosts={"ph": "ulak_31"})
hov("m_empty_name", {"name": ""})
hov("m_aux_sid_pending_in_aux_state", {"name": "ax"}, sid="aux", live=LIVE_ALL)

shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "seed_docs": SEED_DOCS, "settings": {"stewards": {"zed": {}}}, "services": {"varaka": {"url": "http://x", "match": "prefix"}},
           "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases))
for c in cases:
    r = json.dumps(c["res"], ensure_ascii=False)
    print(c["name"], r[:150])
