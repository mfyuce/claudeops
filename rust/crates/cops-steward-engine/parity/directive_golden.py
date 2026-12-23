#!/usr/bin/env python3
"""C8d dilim 29: `fixtures/directive_golden.json` = Python `_give_directive` (yerel kol) + uyandırma kapısının (`_maintain_owned`, `_sync_tbd_questions`,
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

OUT = os.path.join(HERE, "../fixtures/directive_golden.json")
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
ROOT = tempfile.mkdtemp(prefix="dir-")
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
import tempfile  # noqa: E402
QA = tempfile.mkdtemp(prefix="dirqa-")
os.makedirs(QA + "/p1-prv")
open(QA + "/p1-prv/SORU-CEVAP.md", "w").write("# QA\n")

S = lambda name, pid=100, cli="claude": _t.SimpleNamespace(name=name, cli=cli, pid=pid, sid=None, cwd="/w")
ST = {"live": [], "live_after": None, "waiting": False, "ho_done": False, "refusal": None, "stop": None, "ensure": {"ok": True, "started": True},
      "backed": True, "born": 1700.0, "reason": "", "send_ok": True}
SENT = []
CALLS = []
phase = {"after": False}


def live_sessions(name, sid="default"):
    lst = ST["live_after"] if (phase["after"] and ST["live_after"] is not None) else ST["live"]
    return [S(*x) for x in lst]


ws._live_sessions = live_sessions
ws._running = lambda name: (live_sessions(name) or [None])[0]
ws._session_waiting = lambda s: ST["waiting"]
ws._live_ho_done = lambda s: ST["ho_done"]
ws._start_refusal = lambda name, sid="default", exact=False: ST["refusal"]
ws._stop_exact_and_wait = lambda name, target, lang, sid: (CALLS.append(("stop", name)), ST["stop"])[1]
ws._main_model_effort = lambda *a, **k: ("m1", "e1")
ws._ensure_running = lambda target, **kw: (CALLS.append(("ensure", target, kw.get("model"), kw.get("effort"), bool(kw.get("fresh")))), phase.update(after=True), dict(ST["ensure"]))[2]
ws.is_tmux_backed = lambda pid: ST["backed"]
ws._proc_born = lambda pid: ST["born"]
ws.open_dialog_reason = lambda cli, cwd, sid, pid: ST["reason"]
from claudeops import qa_log  # noqa: E402
qa_log.time = ws.time      # append_qa(now=None) gerçek saati okurdu: golden belirleyici olsun
LASTRAW = [""]
ws._send = lambda name, cli, text, sid="default": (SENT.append((name, text.replace(STEW, "<STEW>").replace(QA, "<QA>"))), LASTRAW.__setitem__(0, text), ST["send_ok"])[2]
ws.tmux_capture = lambda name: (LASTRAW[0] if ST.get("pane") == "echo" else "")
import functools  # noqa: E402
ws._send_verified = functools.partial(ws._send_verified, sleep=lambda s: None)
ws._name_host = lambda n: ""
ws._cwd_resolver = lambda: (lambda n: "")
cfg_for = lambda gate: sw.Config(mode="act", sid="default", lang="tr", brain_name="degnekci", wake_gate=gate, wake_repeat_minutes=240,
                                 wake_max_per_day=2, brain_wake_max_per_day=6)
sw.upsert_project("p1", phase="planned", goal="hedef", local_path=QA + "/p1")
sw.add_question_ex("p1", "Soru bir?", source="x", paths=None)
q1 = sw.load_questions(None)[0]
sw.answer_question(q1.id, "evet yap", None)
q2, _ = sw.add_question_ex("p1", "Soru iki?", source="x", paths=None)
sw.answer_question(q2.id, "tamam", None)
SEED = {k: v.replace(QA, "<QA>") for k, v in snap().items()}
T = 1700000000.0
cases = []


def case(name, now, text="yap", reason="", answer=False, more=False, start=True, session_name="", gate="dry", actor="", dlg="", verify=False, prime=None, **st):
    if prime:
        s0 = sw.load_state(None); s0.update(prime); sw.save_state(s0, None)
    NOW[0] = now
    del SENT[:]; del CALLS[:]
    phase["after"] = False
    ST.update({"live": [], "live_after": None, "waiting": False, "ho_done": False, "refusal": None, "stop": None, "ensure": {"ok": True, "started": True},
               "backed": True, "born": 1700.0, "reason": dlg, "send_ok": True, "pane": "blank"})
    ST.update(st)
    qs = sw.load_questions(None)
    ans = next((q for q in qs if q.id == q1.id), None) if answer else None
    mr = [next(q for q in qs if q.id == q2.id)] if more else None
    p = sw.load_projects(None)["p1"]
    res = ws._give_directive(p, text, answer=ans, more=mr, start_if_stopped=start, reason=reason, session_name=session_name,
                             cfg=cfg_for(gate), host="", actor=actor, verify=verify)
    cases.append({"name": name, "now": now, "text": text, "reason": reason, "answer": q1.id if answer else None,
                  "more": [q2.id] if more else [], "start": start, "session_name": session_name, "gate": gate, "actor": actor,
                  "st": dict(st), "dlg": dlg, "verify": verify, "prime": prime, "res": res, "sent": [list(x) for x in SENT], "calls": [list(c) for c in CALLS],
                  "files": {k: v.replace(STEW, "<STEW>").replace(QA, "<QA>") for k, v in snap().items()},
                  "qa": open(QA + "/p1-prv/SORU-CEVAP.md").read().replace(STEW, "<STEW>").replace(QA, "<QA>")})


case("send_full_preamble", T, live=[("p1x", 101)], born=1700.0)
case("send_compact_same_life", T + 10, live=[("p1x", 101)], born=1700.0)
case("new_life_full_again", T + 20, live=[("p1x", 101)], born=1800.0)
case("answer_and_more_delivered", T + 30, live=[("p1x", 101)], born=1800.0, answer=True, more=True, reason="answer")
case("answer_already_marked_resend_is_new_directive", T + 35, live=[("p1x", 101)], born=1800.0, answer=True)
case("send_fails", T + 40, live=[("p1x", 101)], send_ok=False)
case("not_running_no_start", T + 50, live=[], start=False)
case("not_running_start_ok", T + 60, live=[], live_after=[("p1x", 102)], ensure={"ok": True, "started": True}, born=1900.0)
case("start_fails", T + 70, live=[], ensure={"ok": False, "error": "no spawn"})
case("start_ho_on_open", T + 80, live=[], ensure={"ok": True, "started": True, "ho_on_open": True})
case("start_ok_but_no_process", T + 90, live=[], live_after=[], ensure={"ok": True, "started": True})
case("ambiguous", T + 100, live=[("p1x", 101), ("p1y", 102)])
case("ho_done_stops_and_fresh_starts", T + 110, live=[("p1x", 101)], ho_done=True, live_after=[("p1z", 103)], born=2000.0)
case("ho_done_stop_refused", T + 120, live=[("p1x", 101)], ho_done=True, stop={"ok": False, "error": "waiting_for", "code": "waiting_for"})
case("ho_done_but_start_refused_writes_to_open_session", T + 125, live=[("p1x", 101)], ho_done=True, born=1800.0,
     refusal={"ok": False, "code": "start_backoff", "error": "start backoff: retry in 60s", "retry_in": 60})
case("ho_done_but_waiting_box_untouched", T + 130, live=[("p1x", 101)], ho_done=True, waiting=True, born=1800.0)
case("not_tmux", T + 140, live=[("p1x", 101)], backed=False)
case("dialog_refusal", T + 150, live=[("p1x", 101)], dlg="session:permission")
case("job_reason_non_entry", T + 160, live=[("p1x", 101)], reason="job", born=1800.0)
case("wake_due_first_goes", T + 200, live=[("p1x", 101)], reason="due", born=1800.0, gate="dry", text="ayni")
case("wake_due_repeat_dry_still_sends", T + 260, live=[("p1x", 101)], reason="due", born=1800.0, gate="dry", text="ayni")
case("wake_due_repeat_act_skips", T + 320, live=[("p1x", 101)], reason="due", born=1800.0, gate="act", text="ayni")
case("wake_brain_actor", T + 400, live=[("p1x", 101)], reason="brain", actor="brain", born=1800.0, gate="act", text="beyin")
case("verify_delivered", T + 450, live=[("p1x", 101)], born=1800.0, verify=True, pane="echo", reason="brain")
case("verify_unconfirmed_resends", T + 460, live=[("p1x", 101)], born=1800.0, verify=True, pane="blank", actor="human", reason="ho")
case("verify_send_fails", T + 470, live=[("p1x", 101)], born=1800.0, verify=True, pane="echo", send_ok=False)
case("session_name_target", T + 500, live=[("p1x", 101)], session_name="p1x", born=1800.0)
# P1-03/P1-06: ho_on_open metni saklanır (`start_ho_on_open`), devir sürerken gitmez, devirden sonra bir kez gider; bayrak yalnız gerçek başlatmada tüketilir
case("ho_on_open_same_text_held_once", T + 600, live=[], text="yap", ensure={"ok": True, "started": True, "ho_on_open": True})
case("ho_on_open_second_text_held", T + 610, live=[], text="ikinci is", ensure={"ok": True, "started": True, "ho_on_open": True})
case("held_not_sent_while_handover_pending", T + 620, live=[("p1x", 101)], text="ara", born=1800.0, prime={"ho_pending": {"p1x": T + 610}})
case("held_kept_when_send_fails", T + 630, live=[("p1x", 101)], text="", born=1800.0, send_ok=False, prime={"ho_pending": {}})
case("held_sent_with_respawn", T + 640, live=[("p1x", 101)], text="", reason="respawn", born=2100.0)
case("held_gone_after_send", T + 650, live=[("p1x", 101)], text="son", born=2100.0)
case("fresh_flag_kept_on_failed_start", T + 660, live=[], ensure={"ok": False, "error": "no spawn"}, prime={"fresh_start": {"p1": T}})
case("fresh_flag_consumed_on_start", T + 670, live=[], live_after=[("p1x", 104)], born=2200.0)
case("fresh_flag_gone", T + 680, live=[], live_after=[("p1x", 105)], born=2300.0)
shutil.rmtree(ROOT, ignore_errors=True)
shutil.rmtree(QA, ignore_errors=True)
json.dump({"seed": SEED, "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
print("ok", len(cases), [(c["name"][:20], c["res"].get("error") or c["res"].get("skipped") or "ok") for c in cases])
