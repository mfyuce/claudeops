"""`Project.only_task` ("yalnız görev", sahip 29 Kas: kültür/buweb turu başka işler yapmaya başlamıştı): periyodik görevli projede
değnekçi TODO.md'deki açık maddeleri oturuma iş diye VERMEZ. İzinli: cadence turu, sahip cevabı, sahip/cops direktifi, güvenlik ve
teknik akışlar. Bayrak kapalıyken davranış birebir aynı (her sınıfta kontrol vakası). Canlı servis/tmux YOK."""
import contextlib
import io
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import settings, steward as sw  # noqa: E402
from claudeops import steward_advance as sa  # noqa: E402
from claudeops import steward_keepwarm as skw  # noqa: E402
from claudeops import steward_lessons as sl  # noqa: E402
from claudeops import steward_nowork as snw  # noqa: E402
from claudeops.commands import mcp_steward  # noqa: E402
from claudeops.commands import steward as cli  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

NOW = 1_800_000_000.0
NONE = "Hepsi bitti.\nSTEWARD-NEXT: yok"
PLAIN = "Rapor yazıldı."
CTX = {"open_q": set(), "open_q_since": {}, "answer_pending": {}, "review": {}, "jobs": set(), "errors": []}


def proj(only=True, phase="planned", cadence=720, name="p", **kw):
    return sw.Project(name=name, phase=phase, cadence_minutes=cadence, only_task=only, **kw)


def view(name="p", txt=PLAIN, idle_min=55, **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0, last_activity=NOW - idle_min * 60,
                last_assistant=txt)
    base.update(kw)
    return sw.SessionView(name=name, **base)


class Setting(_Tmp):
    def test_default_off_and_bool_roundtrip(self):
        self.assertFalse(sw.Project(name="p").only_task)
        sw.upsert_project("p", phase="planned")
        self.assertIs(sw.load_projects()["p"].only_task, False)
        sw.upsert_project("p", only_task=True)
        self.assertIs(sw.load_projects()["p"].only_task, True)
        sw.upsert_project("p", goal="g")                       # verilmeyen alan korunur
        self.assertIs(sw.load_projects()["p"].only_task, True)
        sw.upsert_project("p", only_task=False)
        self.assertIs(sw.load_projects()["p"].only_task, False)

    def test_text_and_number_forms_are_coerced(self):
        for value, want in (("on", True), ("off", False), ("true", True), ("false", False), ("1", True), ("0", False), (1, True), (0, False),
                            (" ON ", True)):
            with self.subTest(value=value):
                sw.upsert_project("p", only_task=value)
                self.assertIs(sw.load_projects()["p"].only_task, want)

    def test_bad_type_is_rejected_before_writing(self):
        sw.upsert_project("p", only_task=True, goal="eski")
        for bad in (5, -1, "evet belki", "", [], {}, 1.5):
            with self.subTest(bad=bad):
                with self.assertRaises(ValueError):
                    sw.upsert_project("p", only_task=bad, goal="yeni")
        p = sw.load_projects()["p"]
        self.assertEqual((p.only_task, p.goal), (True, "eski"))

    def test_hand_edited_record_is_normalized_on_load(self):
        sw.upsert_project("p")
        paths = sw.paths_for("default")
        for raw, want in (("false", False), ("on", True), ("saçma", False), (None, False), (1, True), ([1], False)):
            with self.subTest(raw=raw):
                data = sw._load_json(paths.projects, {})
                data["p"]["only_task"] = raw
                sw._save_json(paths.projects, data)
                self.assertIs(sw.load_projects()["p"].only_task, want)


class Directive(unittest.TestCase):
    def test_planned_phase_text_is_replaced(self):
        for lang, banned, wanted in (("tr", "SIRADAKİ işi al", ("YALNIZ periyodik görevini", "TODO.md", "PLAN.md", "STEWARD-NEXT: yok", "DONE.md", "commit+push")),
                                     ("en", "Take the NEXT item", ("ONLY your periodic task", "TODO.md", "PLAN.md", "STEWARD-NEXT: yok", "DONE.md", "commit+push"))):
            for compact in (False, True):
                with self.subTest(lang=lang, compact=compact):
                    text = sw.build_directive(proj(goal="12 saatte bir ödev oku"), lang=lang, compact=compact)
                    self.assertNotIn(banned, text)
                    self.assertNotIn(sw.MARK_DONE_CONFIRMED, text.split(sw._PROTOCOL_TR if lang == "tr" else sw._PROTOCOL_EN)[0])
                    for w in wanted:
                        self.assertIn(w, text)

    def test_flag_off_keeps_next_item_text(self):
        self.assertIn("SIRADAKİ işi al", sw.build_directive(proj(False)))
        self.assertIn("SIRADAKİ işi al", sw.build_directive(proj(False), compact=True))

    def test_extra_and_planning_unchanged(self):
        self.assertEqual(sw.build_directive(proj(), extra="şunu yap"), sw.build_directive(proj(False), extra="şunu yap"))
        self.assertEqual(sw.build_directive(proj(phase="planning")), sw.build_directive(proj(False, phase="planning")))

    def test_compact_answer_path_gives_no_todo_job(self):
        q = sw.Question(id="q1", project="p", text="soru?", created_at=1.0, status="answered", answer="evet")
        text = sw.build_directive(proj(), answer=q, compact=True)
        self.assertNotIn("TODO", text)

    def test_stale_note_is_not_rewritten_into_a_todo_job(self):
        p = proj(notes="sıradaki: haftalık kültür raporunu derleyip yayınla")
        todo = "- [x] haftalık kültür raporunu derleyip yayınla\n"
        self.assertIs(sw.without_stale_note(p, todo), p)
        off = proj(False, notes=p.notes)
        self.assertIn("TODO.md", sw.without_stale_note(off, todo).notes)

    def test_respawn_card_note_keeps_the_restriction(self):
        note = sw.respawn_note(proj(), "eski oturumun son mesajı", "tr")
        self.assertIn("YALNIZ periyodik görevini", note)
        self.assertTrue(note.endswith("eski oturumun son mesajı"))
        self.assertEqual(sw.respawn_note(proj(), "", "tr"), "")
        self.assertEqual(sw.respawn_note(proj(False), "n", "tr"), "n")
        self.assertEqual(sw.respawn_note(None, "n", "tr"), "n")


class ClaudeIdle(unittest.TestCase):
    CASES = {
        "stated_next": ("Bitti.\nSTEWARD-NEXT: ikinci bölümü yaz", {}),
        "plain": (PLAIN, {}),
        "triage": (NONE, {}),
        "owner_todo": (PLAIN, {"owner_todo": lambda _p: 3}),
        "owner_claim": ("Bu iş sahibin kararında, sahipte.", {"open_work": lambda _p: 0, "has_question": lambda _p: False, "idle_min": 90}),
        "none_rejected": (NONE, {"state": {"todo_triage": {"p": {"sha": "aaa", "mode": "act"}}}}),
    }

    def plan(self, only, txt, extra):
        extra = dict(extra)
        projs = {"p": proj(only)}
        cfg = sw.Config(enabled=True, mode="act", claude_idle="act")
        state = extra.pop("state", {})
        views = [view(txt=txt, idle_min=extra.pop("idle_min", 55))]
        kw = dict(open_work=lambda _p: 5, todo_sha=lambda _p: "aaa", oldest_open=lambda _p: "en eski madde")
        kw.update(extra)
        return sw.plan_claude_idle(views, projs, state, cfg, NOW, [], **kw), state

    def test_no_nudge_of_any_kind(self):
        for name, (txt, extra) in self.CASES.items():
            with self.subTest(name):
                (acts, st), before = self.plan(True, txt, extra)
                self.assertEqual(acts, [])
                self.assertEqual(st, before)

    def test_control_flag_off_nudges(self):
        for name, (txt, extra) in self.CASES.items():
            with self.subTest(name):
                (acts, _), _b = self.plan(False, txt, extra)
                self.assertEqual(len(acts), 1, name)


class UcliIdle(unittest.TestCase):
    def view(self, txt, **kw):
        return view(txt=txt, cli="ucli", idle_since=NOW - 4000, idle_min=66, **kw)

    def plan(self, only, txt, state=None):
        cfg = sw.Config(enabled=True, mode="act", ucli_idle="act")
        projs = {"p": proj(only, notes="sıradaki: raporu yaz")}
        return sw.plan_ucli_idle([self.view(txt)], projs, state or {}, cfg, NOW, [], open_work=lambda _p: 4)

    def test_no_nudge(self):
        self.assertEqual(self.plan(True, PLAIN), ([], {}))
        self.assertEqual([a.kind for a in self.plan(False, PLAIN)[0]], ["idle_nudge"])

    def test_marker_closes_with_stop_and_no_pause(self):
        for txt in ("Devir yazıldı.\nREADY FOR HANDOVER", "STEWARD-DONE", "yapacak iş yok"):
            with self.subTest(txt=txt):
                acts, st = self.plan(True, txt)
                self.assertEqual([a.kind for a in acts], ["idle_close"])
                self.assertEqual((acts[0].payload["mode"], acts[0].payload["pause"], acts[0].payload["next"]), ("stop", False, ""))
                self.assertNotIn("ho_pending", st)
                self.assertNotIn("ho_close", st)
        off, _ = self.plan(False, "Devir yazıldı.\nREADY FOR HANDOVER")
        self.assertEqual(off[0].payload["mode"], "respawn")

    def test_failed_turn_chain_close_does_not_pause(self):
        state = {"ucli_idle": {"p": {"at": NOW - 5000, "n": 2, "mode": "act"}}}
        failed = "This turn failed: HTTP 404"
        self.assertTrue(sw.turn_failed(failed))
        on, _ = self.plan(True, failed, state)
        self.assertEqual((on[0].payload["marker"], on[0].payload["pause"]), ("turn_failed", False))
        off, _ = self.plan(False, failed, state)
        self.assertIs(off[0].payload["pause"], True)


class Keepwarm(unittest.TestCase):
    def plan(self, only, state=None):
        cfg = sw.Config(enabled=True, mode="act", keepwarm="act", keepwarm_chain_close="act")
        v = view(idle_min=55, context_tokens=200_000, txt="STEWARD-NEXT: raporu yaz")
        return skw.plan_keepwarm([v], {"p": proj(only)}, state or {}, cfg, NOW, [], open_work=lambda _p: 3, owner_projects={"p"})

    def test_no_keepwarm_and_no_chain_close(self):
        self.assertEqual(self.plan(True), ([], {}))
        chain = {"keepwarm": {"p": {"at": NOW - 55 * 60, "n": 3}}}
        self.assertEqual(self.plan(True, chain)[0], [])
        self.assertEqual([a.kind for a in self.plan(False)[0]], ["keepwarm"])
        self.assertEqual([a.kind for a in self.plan(False, chain)[0]], ["idle_close"])


class Tick(unittest.TestCase):
    def tick(self, p, state=None, views=(), questions=(), todo="bbb", n_open=3, n_tbd=0):
        cfg = sw.Config(enabled=True, mode="act")
        return sw.plan_tick(list(views), {"p": p}, state or {}, cfg, NOW, list(questions), [], open_work=lambda _p: n_open,
                            open_tbd=lambda _p: n_tbd, todo_sha=lambda _p: todo, open_work_real=lambda _p: n_open)

    def kinds(self, acts):
        return [(a.kind, a.reason) for a in acts if a.kind in ("start", "set_phase", "ask_user")]

    def test_todo_change_does_not_open_early(self):
        seen = {"todo_seen": {"p": "aaa"}}
        self.assertEqual(self.kinds(self.tick(proj(last_visit=NOW - 60), seen)[0]), [])
        self.assertEqual(self.kinds(self.tick(proj(False, last_visit=NOW - 60), seen)[0]), [("start", "due")])

    def test_done_and_paused_are_not_touched_by_todo(self):
        for state in ({}, {"todo_seen": {"p": "aaa"}}, {"todo_seen": {"p": "bbb"}}):
            for phase in ("done", "paused"):
                with self.subTest(phase=phase, state=state):
                    self.assertEqual(self.kinds(self.tick(proj(phase=phase), state)[0]), [])
                    self.assertTrue(self.kinds(self.tick(proj(False, phase=phase), state)[0]))

    def test_cadence_round_still_starts(self):
        self.assertEqual(self.kinds(self.tick(proj(last_visit=NOW - 721 * 60))[0]), [("start", "due")])
        self.assertEqual(self.kinds(self.tick(proj(last_visit=NOW - 60))[0]), [])

    def test_only_tbd_left_does_not_suppress_the_round_or_ask(self):
        for n_open in (0, 3):
            acts, st = self.tick(proj(), n_open=n_open, n_tbd=4)
            self.assertEqual(self.kinds(acts), [("start", "due")])
            self.assertNotIn("tbd_asked", st)
        off, _ = self.tick(proj(False), n_open=0, n_tbd=4)
        self.assertEqual(self.kinds(off), [("ask_user", "yalnız TBD kaldı")])

    def test_owner_answer_still_starts_and_follows_phase_rules(self):
        q = sw.Question(id="q1", project="p", text="soru?", created_at=NOW - 60, status="answered", answer="Aç")
        for phase, want in (("planned", [("start", "answer → start")]),
                            ("paused", [("set_phase", "sahip cevabı geldi"), ("start", "answer → start")]),
                            ("done", [("set_phase", "sahip cevabı geldi"), ("start", "answer → start")])):
            with self.subTest(phase=phase):
                self.assertEqual(self.kinds(self.tick(proj(phase=phase, last_visit=NOW), questions=[q])[0]), want)

    def test_tour_item_has_flag_and_no_directive_push(self):
        v = view(txt="STEWARD-NEXT: ikinci bölüm")
        cfg = sw.Config(enabled=True, mode="act")
        on = sw.review_items([v], {"p": proj()}, cfg, NOW, [], [])
        self.assertEqual([(i["kind"], i.get("only_task"), i.get("contradictions"), i.get("stated_next")) for i in on],
                         [("idle", True, None, None)])
        off = sw.review_items([v], {"p": proj(False)}, cfg, NOW, [], [])
        self.assertTrue(off[0]["contradictions"])
        self.assertNotIn("only_task", off[0])
        for lang, word in (("tr", "yalnız görev"), ("en", "task only")):
            self.assertIn(word, sw.build_tour_prompt(on, lang=lang, now=NOW))
            self.assertNotIn(word, sw.build_tour_prompt(off, lang=lang, now=NOW))


class NoWork(unittest.TestCase):
    def res(self, only, v=None, ctx=None, state=None, n_open=5, notes="sıradaki: raporu yaz"):
        cfg = sw.Config(enabled=True, mode="act", no_work_close="act")
        return snw.check_session(v or view(txt=PLAIN), proj(only, notes=notes), state or {}, cfg, NOW, lambda _p: n_open, ctx or CTX)

    def test_open_todo_note_and_stated_next_do_not_keep_the_round_open(self):
        self.assertTrue(self.res(True)["close"])
        self.assertEqual(self.res(False)["why"], "no_work")
        v = view(txt="STEWARD-NEXT: başka iş")
        self.assertTrue(self.res(True, v=v)["close"])
        self.assertFalse(self.res(False, v=v)["close"])

    def test_undeliverable_review_items_and_owner_claim_do_not_block(self):
        ctx = dict(CTX, review={"p": "bulgu:ilerletme"})
        self.assertTrue(self.res(True, ctx=ctx)["close"])
        self.assertEqual(self.res(False, ctx=ctx, n_open=0, notes="")["why"], "no_review_item:bulgu:ilerletme")
        claim = view(txt="Bu iş sahipte.")
        self.assertTrue(self.res(True, v=claim)["close"])
        self.assertEqual(self.res(False, v=claim, n_open=0, notes="")["why"], "no_question")

    def test_questions_jobs_idle_and_subagent_still_block(self):
        self.assertEqual(self.res(True, ctx=dict(CTX, open_q={"p"}))["why"], "no_question")
        self.assertEqual(self.res(True, ctx=dict(CTX, answer_pending={"p": "q1"}))["why"], "no_question")
        self.assertEqual(self.res(True, ctx=dict(CTX, jobs={"p"}))["why"], "no_review_item")
        self.assertEqual(self.res(True, v=view(idle_min=5))["why"], "idle")
        self.assertEqual(self.res(True, v=view(subagent_active=True))["why"], "no_subagent")

    def test_reopen_only_on_owner_answer(self):
        paused = {"no_work_paused": {"p": {"at": NOW, "sha": "aaa"}}}

        def trig(only, ctx):
            acts = snw.plan_no_work_reopen({"p": proj(only, phase="paused")}, paused, NOW, ctx, lambda _p: "bbb")
            return [a.payload["trigger"] for a in acts]
        review = dict(CTX, review={"p": "ders:bekliyor"})
        self.assertEqual((trig(True, CTX), trig(False, CTX)), ([], ["todo_changed"]))
        self.assertEqual((trig(True, review), trig(False, review)), ([], ["review:ders:bekliyor"]))
        self.assertEqual(trig(True, dict(review, answer_pending={"p": "q1"})), ["answer"])


class Deliveries(unittest.TestCase):
    def test_review_findings_are_not_pushed(self):
        cands = [{"id": "f1", "project": "p", "severity": "P1", "where": "a", "title": "t", "todo": "open", "file": ""}]
        v = [view()]
        self.assertEqual(sa.plan_advance_deliveries(v, {"p": proj()}, cands, {}, NOW, [])[0], [])
        self.assertEqual([a.kind for a in sa.plan_advance_deliveries(v, {"p": proj(False)}, cands, {}, NOW, [])[0]], ["deliver_findings"])

    def test_lessons_are_not_pushed(self):
        lessons = [("h1", "- [otomatik] ders")]
        v = [view()]
        self.assertEqual(sl.plan_lesson_deliveries(v, {"p": proj()}, lessons, {}, NOW, "p", [])[0], [])
        self.assertEqual([a.kind for a in sl.plan_lesson_deliveries(v, {"p": proj(False)}, lessons, {}, NOW, "p", [])[0]],
                         ["deliver_lesson"])


class Explain(unittest.TestCase):
    def why(self, p, views, state=None, lang="tr"):
        cfg = sw.Config(enabled=True, mode="act", claude_idle="act", lang=lang)
        return sw.explain_idle(p, views, {"p": p}, state or {}, cfg, NOW, [], open_work=lambda _p: 5)

    def test_idle_session_reason(self):
        for lang, word in (("tr", "yalnız görev"), ("en", "task only")):
            for cli_name in ("claude", "ucli"):
                r = self.why(proj(), [view(cli=cli_name)], lang=lang)
                self.assertEqual(r["code"], "only_task")
                self.assertIn(word, r["text"])
        self.assertEqual(self.why(proj(False), [view()])["code"], "nudging")

    def test_waiting_cadence_says_why_todo_does_not_open_it(self):
        p = proj(last_visit=NOW - 60)
        r = self.why(p, [])
        self.assertEqual(r["code"], "cadence_wait")
        self.assertIn("yalnız görev", r["detail"])
        self.assertNotIn("yalnız görev", self.why(proj(False, last_visit=NOW - 60), [])["detail"])
        self.assertIn("task only", self.why(p, [], lang="en")["detail"])


class Apply(_Tmp):
    def close(self, name):
        cfg = sw.Config(enabled=True, mode="act")
        projects = sw.load_projects()
        act = sw.Action("stop", name, "t", {"pause": {"project": name, "reason": snw.NO_WORK_REASON}})
        with mock.patch.object(ws, "_act", lambda *a, **k: {"ok": True}), mock.patch.object(ws, "_target", lambda *a, **k: None):
            ws._apply(act, cfg, projects)

    def test_no_work_close_keeps_cadence_project_planned(self):
        sw.upsert_project("k", phase="planned", cadence_minutes=720, only_task=True)
        self.close("k")
        self.assertEqual(sw.load_projects()["k"].phase, "planned")
        self.assertNotIn("k", sw.load_state().get("no_work_paused") or {})
        self.assertTrue(ws._consume_fresh_start("k", "default"))

    def test_without_cadence_it_is_paused(self):
        sw.upsert_project("z", phase="planned", cadence_minutes=0, only_task=True)
        self.close("z")
        self.assertEqual(sw.load_projects()["z"].phase, "paused")

    def test_failed_turn_question_does_not_claim_pause(self):
        sw.upsert_project("p", phase="planned", only_task=True)
        a = sw.Action("idle_close", "p", "t", {"project": "p", "mode": "stop", "pause": False, "marker": "turn_failed", "n": 2})
        with mock.patch.object(ws, "_act", lambda *a_, **k: {"ok": True}), mock.patch.object(ws, "_target", lambda *a_, **k: None):
            ws._apply(a, sw.Config(enabled=True, mode="act"), sw.load_projects())
        self.assertEqual(sw.load_projects()["p"].phase, "planned")
        qs = sw.open_questions()
        self.assertEqual(len(qs), 1)
        self.assertNotIn("projeyi paused yaptım", qs[0].text)
        self.assertNotIn("--phase planned", qs[0].text)

    def test_respawn_with_card_note_carries_restriction(self):
        sw.upsert_project("p", phase="planned", only_task=True)
        sent = []
        with mock.patch.object(ws, "_running", lambda n: None), mock.patch.object(ws, "_target", lambda *a, **k: None), \
                mock.patch.object(ws, "_ensure_running", lambda *a, **k: {"ok": True}), \
                mock.patch.object(ws, "_main_model_effort", lambda *a, **k: ("", "")), \
                mock.patch.object(ws, "_give_directive", lambda p, text, **kw: sent.append(text) or {"ok": True}):
            ws._apply(sw.Action("respawn", "p", "t", {"card_note": "son mesaj"}), sw.Config(enabled=True, mode="act"), sw.load_projects())
        self.assertIn("YALNIZ periyodik görevini", sent[0])
        self.assertIn("son mesaj", sent[0])
        # uzak yeniden açma yolu da aynı
        with mock.patch.object(ws, "_remote_stop_and_wait", lambda *a, **k: None), \
                mock.patch.object(ws, "_main_model_effort", lambda *a, **k: ("", "")), \
                mock.patch.object(ws, "_ensure_running_remote", lambda *a, **k: {"ok": True, "name": "p"}), \
                mock.patch.object(ws, "_give_directive", lambda p, text, **kw: sent.append(text) or {"ok": True}):
            ws._remote_respawn("p", "uzak", sw.load_projects()["p"], sw.Config(enabled=True, mode="act"), sw.World(), note="uzak mesaj")
        self.assertIn("YALNIZ periyodik görevini", sent[1])
        self.assertIn("uzak mesaj", sent[1])


class Brain(_Tmp):
    def setUp(self):
        super().setUp()
        self.sent = []
        for name, fn in (("_give_directive", lambda p, text, **kw: self.sent.append((p.name, text)) or {"ok": True}),
                         ("_brain_directive_defer", lambda *a, **k: None),
                         ("_running", lambda n: types.SimpleNamespace(name=n)),
                         ("_live_sessions", lambda n, sid="default": []),
                         ("_todo_record_directive", lambda *a, **k: "skipped:test")):
            pt = mock.patch.object(ws, name, fn)
            pt.start()
            self.addCleanup(pt.stop)
        gi = mock.patch.object(ws.inst_mod, "get_instance", lambda n: None)
        gi.start()
        self.addCleanup(gi.stop)
        settings.save_settings({"steward": {"mode": "act"}})
        sw.upsert_project("p", phase="planned", only_task=True)
        sw.upsert_project("serbest", phase="planned")

    def post(self, path, **body):
        return ws.http_post("/api/steward/" + path, body)

    def test_brain_directive_and_restart_are_refused(self):
        for path in ("directive", "restart"):
            for name in ("p", "p20261129", "p20261129_2"):
                with self.subTest(path=path, name=name):
                    r = self.post(path, name=name, text="TODO'daki ilk işi yap", actor="brain", reason="boş")
                    self.assertEqual((r["ok"], r.get("code")), (False, "only_task"), r)
        self.assertEqual(self.sent, [])
        self.assertTrue([e for e in sw.tail_log(50) if e["event"] == "directive_denied" and e.get("reason") == "only_task"])

    def test_brain_directive_to_other_project_passes(self):
        self.assertTrue(self.post("directive", name="serbest", text="yap", actor="brain")["ok"])
        self.assertEqual(self.sent, [("serbest", "yap")])

    def test_owner_and_cops_directives_pass(self):
        for body in ({}, {"actor": "cops"}, {"actor": "cli"}):
            with self.subTest(body=body):
                self.assertTrue(self.post("directive", name="p", text="şunu yap", **body)["ok"])
        self.assertEqual(len(self.sent), 3)

    def test_brain_cannot_change_the_setting(self):
        for value in (False, True, "off", None):
            with self.subTest(value=value):
                r = self.post("project", name="p", only_task=value, actor="brain")
                self.assertFalse(r["ok"], r)
        self.assertTrue(sw.load_projects()["p"].only_task)
        self.assertTrue([e for e in sw.tail_log(50) if e["event"] == "project_denied" and e.get("field") == "only_task"])
        # başka alanı güncellemek serbest ve bayrağı bozmaz
        self.assertTrue(self.post("project", name="p", priority=2, actor="brain")["ok"])
        self.assertTrue(sw.load_projects()["p"].only_task)

    def test_mcp_tool_does_not_forward_the_setting(self):
        sent = []
        with mock.patch.object(mcp_steward, "_api", lambda port, m, path, body=None: sent.append(body) or {"ok": True}):
            mcp_steward._set_project(1, {"name": "p", "only_task": False, "priority": 1})
        self.assertNotIn("only_task", sent[0])

    def test_owner_paths_change_the_setting_and_state_shows_it(self):
        for body in ({}, {"actor": "cops"}):
            r = self.post("project", name="p", only_task=False, **body)
            self.assertEqual((r["ok"], r["project"]["only_task"]), (True, False))
            r = self.post("project", name="p", only_task=True, **body)
            self.assertEqual((r["ok"], r["project"]["only_task"]), (True, True))
        r = self.post("project", name="p", only_task="belki")
        self.assertFalse(r["ok"])
        self.assertIn("only_task", r["error"])

    def test_tour_item_enrichment_carries_the_flag(self):
        with mock.patch.object(ws, "_name_host", lambda n: ""), mock.patch.object(ws, "_running", lambda n: None), \
                mock.patch.object(ws, "_project_cwd", lambda n: ""):
            on = ws._enrich_item({"kind": "routine", "name": "p"}, sw.load_projects())
            off = ws._enrich_item({"kind": "routine", "name": "serbest"}, sw.load_projects())
        self.assertIs(on.get("only_task"), True)
        self.assertNotIn("only_task", off)


class AutoVerify(_Tmp):
    def test_review_auto_verify_skips_only_task_project(self):
        sw.upsert_project("p", phase="planned", only_task=True)
        sw.upsert_project("s", phase="planned")
        data = {"f1": {"project": "p", "state": "new"}, "f2": {"project": "s", "state": "new"}}
        asked = []
        cfg = sw.Config(sid="default", review_auto_verify=True)
        with mock.patch.object(ws.rv, "load_findings", lambda p: data), mock.patch.object(ws.rv, "load_pool", lambda p: {}), \
                mock.patch.object(ws.rv, "pool_enabled", lambda pool: ["p", "s"]), \
                mock.patch.object(ws.web_review, "self_verify_running", lambda p: False), \
                mock.patch.object(ws, "http_review_verify", lambda d, sid="default": asked.append(d["project"]) or {"ok": False}):
            ws.auto_review_verify(cfg, NOW)
        self.assertEqual(asked, ["s"])


class Cli(_Tmp):
    def run_cli(self, *argv):
        import argparse
        root = argparse.ArgumentParser()
        cli.register(root.add_subparsers())
        args = root.parse_args(["steward", *argv])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = args.func(args)
        return rc, out.getvalue()

    def test_set_and_listing(self):
        rc, out = self.run_cli("set", "p", "--phase", "planned", "--only-task", "on")
        self.assertEqual(rc, 0, out)
        self.assertIs(sw.load_projects()["p"].only_task, True)
        self.assertIn('"only_task": true', out)
        self.assertIn("yalnız görev", self.run_cli("projects")[1])
        self.assertEqual(self.run_cli("set", "p", "--priority", "2")[0], 0)
        self.assertIs(sw.load_projects()["p"].only_task, True)
        self.assertEqual(self.run_cli("set", "p", "--only-task", "off")[0], 0)
        self.assertIs(sw.load_projects()["p"].only_task, False)
        self.assertNotIn("yalnız görev", self.run_cli("projects")[1])
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            self.run_cli("set", "p", "--only-task", "belki")


if __name__ == "__main__":
    unittest.main()
