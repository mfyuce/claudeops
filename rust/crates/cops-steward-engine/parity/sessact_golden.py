#!/usr/bin/env python3
"""C8d dilim 30: `fixtures/sessact_golden.json` = Python `_apply` yerel oturum kolları (handover/respawn/start/stop/idle_close) (`_maintain_owned`, `_sync_tbd_questions`,
`_check_outcomes`, bu sırayla) GERÇEK dosya sonucu: state/questions/log + bildirimler. Girdi: SessionView listesi, projelerin TOBEDECIDED.md
metinleri (gerçek dosya), `outcome_pending`. Rust `tests/tickprep_parity.rs` `run_pre_steps` ile aynı adımları koşar; her adımdan sonra üç
dosya BİREBİR eşit olmalı. Kullanım: `python3 -I parity/tickprep_golden.py`."""
import dataclasses, json, os, shutil, site, sys, tempfile, types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
import time as _time  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import tbd_questions as tq  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/sessact_golden.json")
STEW = sw.STEWARD_DIR
N = [0]
NOW = [1700000000.0]


def token_hex(k):
    N[0] += 1
    return f"{N[0]:0{2 * k}x}"


class Clock:
    def __getattr__(self, n):
        return getattr(_time, n)

    def time(self):
        return NOW[0]

    def strftime(self, fmt, t=None):
        return _time.strftime(fmt, _time.gmtime(NOW[0]) if t is None else t)


sw.time = ws.time = Clock()
sw.secrets = types.SimpleNamespace(token_hex=token_hex)
NOTES = []
ws._notify = lambda cfg, text, click="": NOTES.append(text) or True
ROOT = tempfile.mkdtemp(prefix="sess-")
CWDS = {}
for p in ("p1", "p2"):
    CWDS[p] = os.path.join(ROOT, p)
    os.makedirs(CWDS[p])
    sw.upsert_project(p, phase="planned")
ws._cwd_resolver = lambda: (lambda n: CWDS.get(n, ""))
IDLE = []
ws._idle_confirmed_of = lambda now: (lambda name: name in IDLE)
ws._todo_owned_by_other = lambda *a, **k: False
FILES = ["state.json", "questions.json", "log.jsonl", "projects.json", "labels.json"]


def snap():
    out = {}
    for f in FILES:
        try:
            out[f] = open(os.path.join(STEW, f), encoding="utf-8").read()
        except OSError:
            out[f] = ""
    return out





import types as _t  # noqa: E402

S = lambda name, pid=100: _t.SimpleNamespace(name=name, cli="claude", pid=pid, sid=None, cwd="/w")
ST = {"running": {}, "waiting": {}, "act": {}, "resolved": {}, "ensure": {"ok": True}, "brain": {"ok": True, "started": True},
      "give": {"ok": True, "name": "x"}, "label": False}
CALLS = []
ws._running = lambda name: S(name) if name in ST["running"] else None
ws._session_waiting = lambda s: "" if s is None else ST["waiting"].get(s.name, "")
ws._resolved_local_name = lambda name, sid="default": ST["resolved"].get(name, name)
ws._act = lambda verb, name, **kw: (CALLS.append(["act", verb, name, kw.get("extra", ""), bool(kw.get("exact"))]), dict(ST["act"].get(verb, {"ok": True})))[1]
ws.brain_start = lambda cfg, **kw: (CALLS.append(["brain_start", bool(kw.get("fresh"))]), dict(ST["brain"]))[1]
ws._main_model_effort = lambda p, cfg, name="", *a, **k: ("m1", "e1")
ws._ensure_running = lambda name, **kw: (CALLS.append(["ensure", name, kw.get("model"), kw.get("effort"), bool(kw.get("fresh")), bool(kw.get("exact"))]), dict(ST["ensure"]))[1]
sw.mark_card_stale = lambda name, paths=None: (CALLS.append(["card_stale", name]), True)[1]
ws.labels.labels_of = lambda name: (["periodic"] if ST["label"] else [])
ws._give_directive = lambda p, text, **kw: (CALLS.append(["give", p.name, text, getattr(kw.get("answer"), "id", None), kw.get("reason"), kw.get("session_name", ""), kw.get("host"), kw.get("actor", "")]), dict(ST["give"]))[1]
ws._cwd_resolver = lambda: (lambda n: "")
inst = {}
ws.inst_mod.get_instance = lambda n: None
sw.upsert_project("p1", phase="planned", goal="g1")
sw.upsert_project("p2", phase="planned", cadence_minutes=60, only_task=True)
sw.upsert_project("p3", phase="planned", cadence_minutes=60)
sw.upsert_project("p4", phase="paused", cadence_minutes=60)
sw.add_question_ex("p1", "Acik soru?", source="p120261214", paths=None)
SEED = snap()
T = 1700000000.0
cases = []
cfg = sw.Config(mode="act", sid="default", lang="tr", brain_name="degnekci")
ws.steward_config = lambda sid="default": cfg


def case(name, now, kind, tname, payload=None, reason="r", prime=None, **st):
    NOW[0] = now
    del NOTES[:]; del CALLS[:]
    ST.update({"running": {}, "waiting": {}, "act": {}, "resolved": {}, "ensure": {"ok": True}, "brain": {"ok": True, "started": True},
               "give": {"ok": True, "name": "x"}, "label": False})
    ST.update(st)
    if prime:
        s = sw.load_state(None); s.update(prime); sw.save_state(s, None)
    pre = snap()["state.json"]
    hex_n = N[0]
    projects = sw.load_projects(None)
    world = ws._world("default", cfg)
    if MID:      # tick başladıktan SONRA sahip not/faz yazdı: `projects` kopyası bayat
        sw.upsert_project(MID["project"], **MID["fields"])
    res = ws._apply(sw.Action(kind, tname, reason, dict(payload or {})), cfg, projects, world)
    cases.append({"name": name, "now": now, "kind": kind, "tname": tname, "payload": payload or {}, "reason": reason,
                  "st": {k: v for k, v in st.items()}, "pre_state": pre, "hex_n": hex_n, "res": res, "calls": [list(c) for c in CALLS],
                  "notes": list(NOTES), "files": snap(), "mid": dict(MID)})
    MID.clear()


MID = {}
R = lambda *names: {n: True for n in names}
case("handover_ok_with_open_question", T, "handover", "p120261214", running=R("p120261214"), resolved={"p120261214": "p120261214"})
case("handover_resolves_project_name", T + 1, "handover", "p1", resolved={"p1": "p120261214"})
case("handover_denied_target", T + 2, "handover", "zzz")
case("handover_question_open_undoes", T + 3, "handover", "p120261214", act={"handover": {"ok": False, "code": "question_open", "error": "q"}},
     prime={"ho_pending": {"p120261214": 5.0, "x": 1.0}, "ho_close": {"p120261214": "p1"}, "ho_pause": {"p120261214": "r"}})
case("respawn_ok", T + 10, "respawn", "p120261214", {"card_note": "devir notu"}, running=R("p120261214"))
case("respawn_stop_fails", T + 11, "respawn", "p120261214", running=R("p120261214"), act={"stop": {"ok": False, "error": "kill refused"}})
case("respawn_not_running_ensure_fails_try1", T + 12, "respawn", "p120261214", ensure={"ok": False, "error": "no spawn"})
case("respawn_ensure_fails_try2", T + 13, "respawn", "p120261214", ensure={"ok": False, "error": "no spawn"})
case("respawn_ensure_fails_try3_notifies", T + 14, "respawn", "p120261214", ensure={"ok": False, "error": "no spawn"})
case("respawn_directive_fails_alive", T + 15, "respawn", "p120261214", running=R("p120261214"), give={"ok": False, "error": "send failed"})
case("respawn_waiting_refused", T + 16, "respawn", "p120261214", running=R("p120261214"), waiting={"p120261214": "permission"})
case("respawn_brain", T + 17, "respawn", "degnekci", running=R("degnekci"))
case("respawn_start_backoff_not_counted", T + 18, "respawn", "p120261214", ensure={"ok": False, "error": "wait", "code": "start_backoff"})
case("start_with_answer", T + 20, "start", "p1", {"question_id": sw.load_questions(None)[0].id}, reason="due")
case("start_unknown_project", T + 21, "start", "zzz")
case("stop_plain", T + 30, "stop", "p120261214", running=R("p120261214"))
case("stop_waiting_refused", T + 31, "stop", "p120261214", running=R("p120261214"), waiting={"p120261214": "plan"})
case("stop_pause_no_work_paused", T + 32, "stop", "p320261214", {"pause": {"project": "p3", "reason": "iş yok"}}, running=R("p320261214"))
case("stop_pause_no_work_periodic_only_task", T + 33, "stop", "p220261214", {"pause": {"project": "p2", "reason": "iş yok"}}, running=R("p220261214"))
case("stop_pause_keepwarm_chain_not_paused", T + 34, "stop", "p120261214", {"pause": {"project": "p1", "reason": "keepwarm zinciri"}}, running=R("p120261214"))
case("stop_pause_owner_paused_no_trace", T + 35, "stop", "p420261214", {"pause": {"project": "p4", "reason": "iş yok"}}, running=R("p420261214"))
case("stop_pause_stop_fails", T + 36, "stop", "p320261214", {"pause": {"project": "p3", "reason": "iş yok"}}, running=R("p320261214"), act={"stop": {"ok": False, "error": "x"}})
case("idle_close_handover", T + 40, "idle_close", "p120261214", {"mode": "handover", "project": "p1", "idle_secs": 99, "marker": "m", "n": 1}, running=R("p120261214"), resolved={"p120261214": "p120261214"})
case("idle_close_stop_pause", T + 41, "idle_close", "p320261214", {"mode": "stop", "project": "p3", "pause": {"project": "p3", "reason": "iş yok"}}, running=R("p320261214"))
case("idle_close_stop_turn_failed_asks", T + 42, "idle_close", "p120261214", {"mode": "stop", "project": "p1", "marker": "turn_failed", "pause": True, "n": 3}, running=R("p120261214"))
case("idle_close_unsupported", T + 43, "idle_close", "p120261214", {"mode": "nope"})
# P2-01: mesajın gitmediği kesin olan retler izi geri alır; oturumun bulunamadığı ve gönderimin yarım kaldığı ret almaz
HO3 = {"ho_pending": {"p120261214": 5.0, "x": 1.0}, "ho_close": {"p120261214": "p1"}, "ho_pause": {"p120261214": "r"}}
for i, code in enumerate(("not_tmux_backed", "no_conversation", "ambiguous_name", "not_running", "handover_send_failed", "handover_switch_blocked")):
    case(f"handover_{code}", T + 50 + i, "handover", "p120261214", act={"handover": {"ok": False, "code": code, "error": code}}, prime=HO3)
case("handover_gate_denied_undoes", T + 57, "handover", "zzz", prime={"ho_pending": {"zzz": 5.0, "x": 1.0}, "ho_close": {}, "ho_pause": {}, "pause_close": {}})
# P2-15: kapanış notu tick başındaki kopyadan değil, güncel kayıttan yazılır
sw.upsert_project("p3", phase="planned", notes="eski")
MID.update(project="p3", fields={"notes": "sahibin yeni notu", "phase": "paused"})
case("stop_pause_note_written_during_tick", T + 60, "stop", "p320261214", {"pause": {"project": "p3", "reason": "iş yok"}}, running=R("p320261214"), prime={"no_work_paused": {}})
# gönderim kapısı retleri (`send_gate`): yazılmadığı kesin olanlar izi geri alır, `send_busy` "ulaşmış olabilir" işaretler
for i, code in enumerate(("secret_prompt", "input_draft", "send_busy")):
    case(f"handover_{code}", T + 70 + i, "handover", "p120261214", act={"handover": {"ok": False, "code": code, "error": code}}, prime=HO3)
shutil.rmtree(ROOT, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:22], c["res"].get("code") or c["res"].get("error") or ("ok" if c["res"].get("ok") else c["res"])) for c in cases])
