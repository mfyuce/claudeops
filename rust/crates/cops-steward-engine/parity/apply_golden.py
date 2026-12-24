#!/usr/bin/env python3
"""C8d: `fixtures/apply_golden.json` = Python `web_steward._apply`in SAHTE yan etkilerle (hepsi yamalı, disk/ağ/tmux YOK) verdiği
çağrı günlüğü + dönüş değeri. Rust `tests/apply_parity.rs` aynı vakaları `apply::Recorder` ile koşar, günlük ve dönüş BİREBİR eşit olmalı.
Kullanım: `python3 -I parity/apply_golden.py`."""
import json, os, site, sys, types
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(HERE, "../../cops-steward-core/parity"))
import env  # noqa: E402
env.isolate()
if sys.flags.isolated:
    at = next((i for i, p in enumerate(sys.path) if p.endswith("-packages")), len(sys.path))
    sys.path.insert(at, site.getusersitepackages())
from claudeops import steward as sw  # noqa: E402
from claudeops import steward_lessons as sl  # noqa: E402
from claudeops import steward_jobs as sj  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

OUT = os.path.join(HERE, "../fixtures/apply_golden.json")
CFG = {"sid": "default", "lang": "tr", "brain_name": "degnekci"}
EN = dict(CFG, lang="en")
SETUP0 = {"host": "", "tmux": [], "dialog": None, "typed": False, "send_ok": True, "denied": None, "remote_denied": None,
          "notify_ok": True, "known_questions": [], "unknown_projects": [], "questions": [], "now": 1700000000.0,
          "directive_res": {"ok": True}, "kept": "", "fail_note": [1, False], "lesson_wrote": True,
          "ask_result": ["open", False, "new"], "ask_extra": "", "gate": None, "fast": None, "escalate_text": None,
          "undelivered": False, "jobs": [], "already": False, "attempts": 0, "lessons_sent": [], "tour_fail": 0, "tour_res": None, "brain_ok": False}


def A(_k, name="s", reason="", **payload):
    return {"kind": _k, "name": name, "reason": reason, "payload": payload}


def Q(id, project="p", answer="evet", delivered_at=0.0, answered_at=0.0):
    return {"id": id, "project": project, "answer": answer, "delivered_at": delivered_at, "answered_at": answered_at}


def JOB(**kw):
    return dict({"id": 7, "project": "p", "kind": "embed", "state": "done", "service": "varaka", "file": "a.txt"}, **kw)


CASES = [
    ("auto_answer gone", CFG, {}, A("auto_answer", "p", question_id="q2", answer="a")),
    ("auto_answer ok", CFG, {"known_questions": ["q1"]}, A("auto_answer", "p", question_id="q1", answer="a")),
    ("auto_answer handover", CFG, {"known_questions": ["q1"]}, A("auto_answer", "p", question_id="q1", answer="a", handover=True)),
    ("close_negative held", CFG, {}, A("close_negative_answer", "proj", question_id="q1", held="bekle")),
    ("close_negative plain", CFG, {}, A("close_negative_answer", "proj", question_id="q1")),
    ("idea", CFG, {}, A("idea", "s", text="fikir")),
    ("set_phase", CFG, {}, A("set_phase", "p", phase="paused")),
    ("keepwarm ok", CFG, {"tmux": ["s"]}, A("keepwarm", "s", project="p", age_min=5, tokens=10, n=1)),
    ("keepwarm typed", CFG, {"tmux": ["s"], "typed": True}, A("keepwarm", "s")),
    ("keepwarm dialog", CFG, {"tmux": ["s"], "dialog": {"ok": False, "error": "dialog"}}, A("keepwarm", "s")),
    ("keepwarm no tmux", CFG, {}, A("keepwarm", "s")),
    ("keepwarm send fails", CFG, {"tmux": ["s"], "send_ok": False}, A("keepwarm", "s", text="x")),
    ("keepwarm denied", CFG, {"tmux": ["s"], "denied": {"ok": False, "error": "no"}}, A("keepwarm", "s")),
    ("keepwarm remote", CFG, {"tmux": ["s"], "host": "acme"}, A("keepwarm", "s")),
    ("keepwarm remote denied", CFG, {"host": "acme", "remote_denied": {"ok": False, "error": "host_down"}}, A("keepwarm", "s")),
    ("idle_nudge", CFG, {"tmux": ["s"]}, A("idle_nudge", "s", text="a\n  b", project="p", idle_secs=9, threshold=5, n=2, next="x")),
    ("idle_nudge en", EN, {"tmux": ["s"]}, A("idle_nudge", "s")),
    ("owner_todo_move", CFG, {"tmux": ["s"]}, A("owner_todo_move", "s", text="taşı")),
    ("todo_triage typed", CFG, {"tmux": ["s"], "typed": True}, A("todo_triage", "s")),
    ("nudge", CFG, {"tmux": ["s"]}, A("nudge", "s", "why", n=2)),
    ("nudge brain first", CFG, {"tmux": ["degnekci"]}, A("nudge", "degnekci", "why", n=1)),
    ("nudge brain first en fail", EN, {"tmux": ["degnekci"], "send_ok": False}, A("nudge", "degnekci", "why", n=1)),
    ("nudge confirm", CFG, {"tmux": ["s"]}, A("nudge", "s", "why", n=1, confirm=True, text="bitti mi")),
    ("nudge typed", CFG, {"tmux": ["s"], "typed": True}, A("nudge", "s")),
    ("nudge not running", CFG, {}, A("nudge", "s")),
    ("api_outage", CFG, {}, A("api_outage", "s", names=["a", "b"])),
    ("api_outage en", EN, {"notify_ok": False}, A("api_outage", "s", names=["a"])),
    ("api_recovered", CFG, {}, A("api_recovered", "s")),
    ("api_giveup en", EN, {}, A("api_giveup", "s", "r")),
    ("loop_break h", CFG, {}, A("loop_break", "s", kind="keepwarm", n=3, pause_h=2, last_reason="r")),
    ("loop_break min en", EN, {}, A("loop_break", "s", kind="idle_nudge", n=4, pause_min=30, last_reason="x")),
    ("ho_halted", CFG, {}, A("ho_halted", "s", "why", phase="paused", step="s1")),
    ("wait_notice", CFG, {}, A("wait_notice", "s", "izin kutusu", minutes=42)),
    ("wait_notice en", EN, {}, A("wait_notice", "s", "perm", minutes=7)),
    ("handover_deferred", CFG, {}, A("handover_deferred", "s", "busy", handover_reason="subagent")),
    ("lesson_ack bad", CFG, {}, A("lesson_ack", "s", text="zzz")),
    ("lesson_ack ok", CFG, {}, A("lesson_ack", "s", text="[0123456789ab] done iyi")),
    ("close_stale plain", CFG, {}, A("close_stale_answer", "p", question_id="q1")),
    ("close_stale reason", CFG, {"undelivered": True, "kept": "written"}, A("close_stale_answer", "p", question_id="q1", reason="eski")),
    ("close_stale failed", CFG, {"undelivered": True, "kept": "err"}, A("close_stale_answer", "p", question_id="q1")),
    ("ask_user new", CFG, {}, A("ask_user", "s", text="ne?", project="p")),
    ("ask_user woken with extra", CFG, {"ask_result": ["open", False, "promoted"], "ask_extra": "yeni ek?"}, A("ask_user", "s", text="ne?", project="p")),
    ("ask_user same", CFG, {"ask_result": ["open", False, "same"]}, A("ask_user", "s", text="ne?", project="p")),
    ("ask_user reasked", CFG, {"ask_result": ["answered", False, "new"]}, A("ask_user", "s", text="ne?")),
    ("ask_user routine", CFG, {}, A("ask_user", "s", text="x", routine=True)),
    ("ask_user routine fast", CFG, {"fast": {"ok": True, "fast": 1}}, A("ask_user", "s", text="x", routine=True)),
    ("escalate gone", CFG, {}, A("escalate_routine", "p", question_id="q1")),
    ("escalate blocked", CFG, {"escalate_text": "Takıldım: x"}, A("escalate_routine", "p", question_id="q1")),
    ("deliver_answer ok", CFG, {"questions": [Q("q1")]}, A("deliver_answer", "s", question_id="q1")),
    ("deliver_answer stale+more", CFG, {"questions": [Q("q1", answered_at=1.0), Q("q2", answered_at=0.0)]},
     A("deliver_answer", "s", question_id="q1", more_ids=["q2", "qx"])),
    ("deliver_answer stale en", EN, {"questions": [Q("q1", answered_at=86400.0 * 3)]}, A("deliver_answer", "s", question_id="q1")),
    ("deliver_answer gone", CFG, {}, A("deliver_answer", "s", question_id="q1")),
    ("deliver_answer unknown proj fail", CFG,
     {"questions": [Q("q1")], "unknown_projects": ["p"], "directive_res": {"ok": False, "error": "send failed"}, "kept": "written"},
     A("deliver_answer", "s", question_id="q1")),
    ("deliver_answer unknown proj fail en", EN,
     {"questions": [Q("q1")], "unknown_projects": ["p"], "directive_res": {"ok": False}, "kept": "x"}, A("deliver_answer", "s", question_id="q1")),
    ("deliver_answer fail alert", CFG, {"questions": [Q("q1")], "directive_res": {"ok": False, "error": "x"}, "fail_note": [3, True]},
     A("deliver_answer", "s", question_id="q1")),
    ("deliver_answer fail quiet", CFG, {"questions": [Q("q1")], "directive_res": {"ok": False, "error": "x"}, "fail_note": [1, False]},
     A("deliver_answer", "s", question_id="q1")),
    ("deliver_answer question_open", CFG, {"questions": [Q("q1")], "directive_res": {"ok": False, "code": "question_open"}},
     A("deliver_answer", "s", question_id="q1")),
    ("deliver_answer remote denied", CFG, {"questions": [Q("q1")], "host": "acme", "remote_denied": {"ok": False, "error": "h"}},
     A("deliver_answer", "s", question_id="q1")),
    ("deliver_job gone", CFG, {}, A("deliver_job", "s", job_id=7, service="varaka", stage="result")),
    ("deliver_job delivered", CFG, {"jobs": [JOB(delivered=True)]}, A("deliver_job", "s", job_id=7, service="varaka", stage="result")),
    ("deliver_job stage mismatch", CFG, {"jobs": [JOB()]}, A("deliver_job", "s", job_id=7, service="varaka", stage="approval")),
    ("deliver_job unknown proj", CFG, {"jobs": [JOB()], "unknown_projects": ["p"]}, A("deliver_job", "s", job_id=7, service="varaka", stage="result")),
    ("deliver_job already sent", CFG, {"jobs": [JOB()], "already": True}, A("deliver_job", "s", job_id=7, service="varaka", stage="result")),
    ("deliver_job ok", CFG, {"jobs": [JOB()]}, A("deliver_job", "s", job_id=7, service="varaka", stage="result")),
    ("deliver_job ok en", EN, {"jobs": [JOB()]}, A("deliver_job", "s", job_id=7, service="varaka")),
    ("deliver_job fail max", CFG, {"jobs": [JOB()], "directive_res": {"ok": False, "error": "e"}, "attempts": 5}, A("deliver_job", "s", job_id=7, service="varaka", stage="result")),
    ("deliver_job fail low", CFG, {"jobs": [JOB()], "directive_res": {"ok": False, "error": "e"}, "attempts": 1}, A("deliver_job", "s", job_id=7, service="varaka", stage="result")),
    ("deliver_job question_open", CFG, {"jobs": [JOB()], "directive_res": {"ok": False, "code": "question_open"}, "attempts": 9}, A("deliver_job", "s", job_id=7, service="varaka", stage="result")),
    ("deliver_lesson ok", CFG, {}, A("deliver_lesson", "s", project="p", hashes=["a", "b"], lines=["l1", "l2"])),
    ("deliver_lesson partial", CFG, {"lessons_sent": ["a"]}, A("deliver_lesson", "s", project="p", hashes=["a", "b"], lines=["l1", "l2"])),
    ("deliver_lesson all sent", CFG, {"lessons_sent": ["a", "b"]}, A("deliver_lesson", "s", project="p", hashes=["a", "b"], lines=["l1", "l2"])),
    ("deliver_lesson already", CFG, {"already": True}, A("deliver_lesson", "s", project="p", hashes=["a"], lines=["l1"])),
    ("deliver_lesson fail", CFG, {"directive_res": {"ok": False, "error": "e"}}, A("deliver_lesson", "s", project="p", hashes=["a"], lines=["l1"])),
    ("deliver_lesson empty", CFG, {}, A("deliver_lesson", "s", project="p", hashes=[], lines=[])),
    ("deliver_findings ok", CFG, {}, A("deliver_findings", "s", project="p", rows=[{"id": "f1", "title": "T", "file": "a.py", "line": 3}, {"id": "f2", "title": "U"}, {"x": 1}])),
    ("deliver_findings en", EN, {}, A("deliver_findings", "s", project="p", rows=[{"id": "f1", "title": "T"}])),
    ("deliver_findings already", CFG, {"already": True}, A("deliver_findings", "s", project="p", rows=[{"id": "f1"}])),
    ("deliver_findings fail", CFG, {"directive_res": {"ok": False}}, A("deliver_findings", "s", project="p", rows=[{"id": "f1"}])),
    ("deliver_findings none", CFG, {}, A("deliver_findings", "s", project="p", rows=[])),
    ("no_work_reopen", CFG, {"questions": [Q("q1")]}, A("no_work_reopen", "p", project="p", trigger="todo", question_id="q1")),
    ("no_work_reopen unknown", CFG, {"unknown_projects": ["p"]}, A("no_work_reopen", "p", trigger="todo")),
    ("tour ok reset", CFG, {"tour_fail": 1}, A("tour", "degnekci", items=[])),
    ("tour fail restart", CFG, {"tour_fail": 1, "tour_res": {"ok": False, "error": "e"}, "brain_ok": True}, A("tour", "degnekci", items=[])),
    ("tour fail first", CFG, {"tour_fail": 0, "tour_res": {"ok": False, "error": "e"}}, A("tour", "degnekci", items=[])),
    ("tour waiting", CFG, {"tour_res": {"ok": False, "code": "waiting_for"}}, A("tour", "degnekci", items=[])),
]


class Rec:
    def __init__(self, setup):
        self.s = dict(SETUP0, **setup)
        self.calls = []
        self.undelivered_ids = set()

    def j(self, *a):
        self.calls.append(list(a))


def run_case(cfgd, setup, action):
    r = Rec(setup)
    s = r.s
    cfg = sw.Config(sid=cfgd["sid"], lang=cfgd["lang"], brain_name=cfgd["brain_name"])
    projects = {n: sw.Project(name=n) for n in ("p", "proj", "s", "degnekci") if n not in s["unknown_projects"]}
    qs = [sw.Question(id=q["id"], project=q["project"], text="t", created_at=0.0, status="answered", answer=q["answer"],
                      delivered_at=q["delivered_at"], answered_at=q["answered_at"]) for q in s["questions"]]
    ws._ANSWER_FAILS.clear()
    tour_fail = {"n": s.get("tour_fail", 0)}

    def fake_running(name):
        return types.SimpleNamespace(name=name, cli="claude", pid=1) if name in s["tmux"] else None

    def send(name, cli, text, sid="default"):
        r.j("send", name, text)
        return s["send_ok"]

    def notify(c, text, click=""):
        r.j("notify", text)
        return s["notify_ok"]

    def log_event(event, paths=None, **f):
        r.j("log", event, f)

    def answer_question(id, answer, paths=None, by=""):
        r.j("answer", id, answer, by)
        return types.SimpleNamespace(id=id) if id in s["known_questions"] else None

    def add_question(project, text, source="", options=None, routine=False, paths=None, detail=""):
        r.j("add_question", project, text, source, routine)

    def add_question_ex(project, text, source="", options=None, routine=False, paths=None, detail=""):
        r.j("add_question_ex", project, text, source, routine, detail)
        st, rt, out = s["ask_result"]
        return sw.Question(id="q9", project=project, text=text, created_at=0.0, status=st, routine=rt,
                           extra_texts=["eski ek", s["ask_extra"]] if s["ask_extra"] else []), out

    def give_directive(p, text, **kw):
        a = kw.get("answer")
        r.j("directive", p.name, text, a.id if a is not None else None, [m.id for m in kw.get("more") or []],
            kw.get("start_if_stopped", True), kw.get("reason", ""), kw.get("session_name", ""), kw.get("host") or "", kw.get("actor", ""))
        return dict(s["directive_res"])

    def escalate(id, paths=None):
        r.j("escalate", id)
        t = s.get("escalate_text")
        return sw.Question(id=id, project="p", text=t, created_at=0.0) if t else None

    def preserve(q, cfg_, paths, projects_):
        r.j("preserve", q.id)
        return s["kept"]

    def fail_bump(*a):
        return None

    def tour(items, **kw):
        r.j("run_tour")
        return dict(s.get("tour_res") or {"ok": True})

    def load_state(paths=None):
        return {"tour_fail": tour_fail["n"], "lessons_sent": list(s["lessons_sent"])}

    def save_state(st, paths=None):
        if action["kind"] == "tour":
            r.j("tour_fail_set", int(st.get("tour_fail", 0)))
            tour_fail["n"] = int(st.get("tour_fail", 0))
        else:
            r.j("state_save")

    stale_q = []
    if s.get("undelivered"):
        stale_q = [sw.Question(id="q1", project="p", text="t", created_at=0.0, status="answered", answer="a")]
    allq = qs + stale_q
    import contextlib
    with contextlib.ExitStack() as es:
        P = lambda o, n, v: es.enter_context(mock.patch.object(o, n, v))
        P(ws, "_locate", lambda name, projects_, world=None: (s["host"], None))
        P(ws, "_target", lambda *a, **k: s["remote_denied"] if k.get("host") else s["denied"])
        P(ws, "_running", fake_running)
        P(ws, "is_tmux_backed", lambda pid: True)
        P(ws, "_dialog_refusal", lambda sess, sid: s["dialog"])
        P(ws, "_box_has_typed_input", lambda n, c="": s["typed"])
        P(ws, "_send", send)
        P(ws, "_send_fail_result", lambda n: {"ok": False, "error": "send failed " + n})
        P(ws, "_notify", notify)
        P(ws, "_ask_prefix", lambda project, sid: f"[{project}]")
        P(ws, "_give_directive", give_directive)
        P(ws, "_preserve_undelivered_answer", preserve)
        P(ws, "_auto_detail", lambda q, paths: r.j("auto_detail", q.id))
        P(ws, "_job_marker_gate", lambda *a, **k: s["gate"])
        P(ws, "_job_fast_path", lambda *a, **k: s["fast"])
        P(ws, "_remote_nudge", lambda name, host, action_, *a: (r.j("remote_nudge", host), {"ok": True, "host": host})[1])
        P(ws, "_transient_host_error", lambda res: False)
        P(ws, "run_tour", tour)
        P(ws, "brain_restart_for_stuck_input", lambda c: (r.j("brain_restart"), {"ok": s.get("brain_ok", False)})[1])
        P(ws, "_world", lambda *a, **k: sw.World() if hasattr(sw, "World") else None)
        P(ws, "_already_sent", lambda mark, sid, what, ident: (r.j("already_sent", what, str(ident)), s["already"])[1])
        P(ws, "_mark_after_send", lambda mark, sid, what, ident, attempts=2: r.j("mark_after_send", what, str(ident)))
        P(sj, "load_jobs", lambda paths=None: [dict(j) for j in s["jobs"]])
        P(sj, "mark_attempt", lambda jid, svc, paths=None: s["attempts"])
        P(sl, "mark_failed", lambda hashes, paths=None: r.j("lesson_failed", list(hashes)))
        P(sw, "log_event", log_event)
        P(sw, "answer_question", answer_question)
        P(sw, "mark_delivered", lambda id, paths=None: r.j("delivered", id))
        P(sw, "mark_undeliverable", lambda id, why, paths=None: r.j("undeliverable", id, why))
        P(sw, "add_question", add_question)
        P(sw, "add_question_ex", add_question_ex)
        P(sw, "add_idea", lambda text, source="", paths=None: (r.j("add_idea", text, source), types.SimpleNamespace(id="i1"))[1])
        P(sw, "upsert_project", lambda name, paths=None, **kw: r.j("phase", name, kw.get("phase")))
        P(sw, "load_questions", lambda paths=None: list(allq))
        P(sw, "escalate_routine", escalate)
        P(sw, "load_state", load_state)
        P(sw, "save_state", save_state)
        P(sw, "steward_lock", lambda paths=None: contextlib.nullcontext())
        P(sl, "mark_done", lambda id, st, note, session, now, paths: (r.j("lesson_done", id, st, note, session), s["lesson_wrote"])[1])
        P(ws.time, "time", lambda: s["now"])
        if "fail_note" in s and s["fail_note"][0] > 0:
            ws._ANSWER_FAILS.clear()
            for q in qs:
                ws._ANSWER_FAILS[q.id] = s["fail_note"][0] - 1 if s["fail_note"][1] else 0
        if action["kind"] == "ask_user" and s.get("escalate_text") is None:
            pass
        act = sw.Action(action["kind"], action["name"], action["reason"], dict(action["payload"]))
        res = ws._apply(act, cfg, projects)
    return r.calls, res


def main():
    out = []
    for name, cfgd, setup, action in CASES:
        calls, res = run_case(cfgd, setup, action)
        out.append({"name": name, "cfg": cfgd, "setup": dict(SETUP0, **setup), "action": action, "calls": calls, "result": res})
    with open(OUT, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1, sort_keys=True)
        f.write("\n")
    print(len(out), "cases")


main()
