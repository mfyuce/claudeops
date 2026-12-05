"""`iş yok` kapatma (sahip 13 Kas): kural denetimleri, dry/act planı, muaflar, yeniden açılış tetikleyicileri. Canlı servis/tmux YOK."""
import os
import sys
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops import steward_nowork as snw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

NOW = 1_800_000_000.0
NONE = "Hepsi bitti.\nSTEWARD-NEXT: yok"


def view(name="p", txt=NONE, idle_min=45, **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0, last_activity=NOW - idle_min * 60,
                last_assistant=txt)
    base.update(kw)
    return sw.SessionView(name=name, **base)


def cfg(mode="dry", **kw):
    c = sw.Config(enabled=True, mode="act")
    c.no_work_close = mode
    for k, v in kw.items():
        setattr(c, k, v)
    return c


PROJ = {"p": sw.Project(name="p", phase="planned", cadence_minutes=0)}
CTX = {"open_q": set(), "answer_pending": {}, "review": {}, "jobs": set(), "errors": []}


def plan(views, state=None, c=None, ctx=None, projects=PROJ, open_work=lambda _p: 0):
    return snw.plan_no_work_close(views, projects, state or {}, c or cfg(), NOW, [], None, open_work=open_work, ctx=ctx or CTX)


class Check(unittest.TestCase):
    def res(self, v=None, ctx=None, open_work=lambda _p: 0, proj=PROJ["p"]):
        return snw.check_session(v or view(), proj, {}, cfg(), NOW, open_work, ctx or CTX)

    def test_closes_when_nothing_pending(self):
        r = self.res()
        self.assertTrue(r["close"], r)
        self.assertTrue(all(r["checks"].values()))

    def test_aged_open_question_does_not_block_but_answer_pending_does(self):
        asked = view(txt="STEWARD-ASK: soru? öneri: a\nSTEWARD-NEXT: yok", idle_min=180)
        old_q = dict(CTX, open_q={"p"}, open_q_since={"p": NOW - 3 * 3600})
        self.assertTrue(self.res(v=asked, ctx=old_q)["close"])                                        # açık soru + 3 sa = kapanır
        young = dict(CTX, open_q={"p"}, open_q_since={"p": NOW - 1800})
        self.assertEqual(self.res(v=view(idle_min=180), ctx=young)["why"], "no_question")            # 30 dk = kapanmaz
        pend = dict(old_q, answer_pending={"p": "q1"})
        self.assertEqual(self.res(v=view(idle_min=180), ctx=pend)["why"], "no_question")             # iletilmemiş cevap = kapanmaz
        self.assertEqual(self.res(v=view(idle_min=180), ctx=dict(CTX, open_q={"p"}))["why"], "no_question")  # zaman bilinmiyor = kapanmaz
        r = snw.check_session(view(idle_min=180), PROJ["p"], {}, cfg(no_work_open_q_hours=0), NOW, lambda _p: 0, old_q)
        self.assertEqual(r["why"], "no_question")                                                    # 0 = eski davranış

    def test_each_blocker(self):
        cases = {
            "no_work": dict(v=view(txt="Çalışıyorum.\nSTEWARD-NEXT: PE2 ölçüm betiği")),
            "idle": dict(v=view(idle_min=10)),
            "no_subagent": dict(v=view(subagent_active=True)),
            "no_question": dict(ctx=dict(CTX, open_q={"p"})),
        }
        for why, kw in cases.items():
            r = self.res(**kw)
            self.assertFalse(r["close"], why)
            self.assertEqual(r["why"], why)
        self.assertEqual(self.res(ctx=dict(CTX, answer_pending={"p": "q1"}))["why"], "no_question")     # iletilmemiş cevap
        self.assertEqual(self.res(v=view(txt="STEWARD-ASK: soru? öneri: a\nSTEWARD-NEXT: yok"))["why"], "no_question")   # oturum soru bıraktı
        self.assertEqual(self.res(v=view(txt="Sahipte, bekliyorum.\nSTEWARD-NEXT: yok"))["why"], "no_question")
        self.assertEqual(self.res(v=view(busy=True))["why"], "idle")
        self.assertEqual(self.res(v=view(subagent_unknown=True))["why"], "no_subagent")
        r = self.res(ctx=dict(CTX, review={"p": "bulgu:approved"}))                                       # review bulgusu
        self.assertEqual((r["close"], r["why"]), (False, "no_review_item:bulgu:approved"))
        self.assertEqual(self.res(ctx=dict(CTX, jobs={"p"}))["why"], "no_review_item")                    # açık varaka işi

    def test_open_todo_means_work_unless_session_says_none(self):
        self.assertFalse(self.res(v=view(txt="Devam ediyorum."), open_work=lambda _p: 3)["close"])      # TODO açık, oturum "yok" demedi
        self.assertFalse(self.res(open_work=lambda _p: 3)["close"])                                      # TBD#185: sahipsiz açık TODO varsa 'yok' dese de kapatma
        self.assertTrue(self.res(open_work=lambda _p: 0)["close"])


class Plan(unittest.TestCase):
    def test_dry_lists_and_records_report_without_ho_state(self):
        acts, st = plan([view()])
        self.assertEqual([a.kind for a in acts], ["idle_close"])
        a = acts[0]
        self.assertEqual((a.payload["marker"], a.payload["mode"], a.payload["pause_reason"]), ("no_work", "handover", "iş yok"))
        self.assertTrue(all(a.payload["checks"].values()))
        self.assertTrue(st["no_work_report"]["p"]["close"])
        self.assertNotIn("ho_pending", st)                                    # dry: devir kuyruğu YOK

    def test_act_queues_handover_close_pause_like_keepwarm_chain(self):
        acts, st = plan([view()], c=cfg("act"))
        self.assertEqual(st["ho_pending"]["p"], NOW)
        self.assertEqual((st["ho_close"]["p"], st["ho_pause"]["p"]), ("p", snw.NO_WORK_REASON))

    def test_report_covers_blocked_candidates_too(self):
        acts, st = plan([view(idle_min=5)])
        self.assertEqual(acts, [])
        self.assertEqual(st["no_work_report"]["p"]["why"], "idle")

    def test_off_and_drain_do_nothing(self):
        self.assertEqual(plan([view()], c=cfg("off")), ([], {}))
        self.assertEqual(plan([view()], c=cfg(drain=True))[0], [])

    def test_exempt_brain_manual_and_phases(self):
        self.assertEqual(plan([view("line")], projects={"line": sw.Project(name="line", phase="planned")})[0], [])
        self.assertEqual(plan([view("copsdev")], projects={"copsdev": sw.Project(name="copsdev", phase="planned")})[0], [])
        self.assertEqual(plan([view()], c=cfg(brain_name="p"))[0], [])
        # paused/done: oturum AÇIK kalmışsa artık denetlenir (sahip 21 Kas), bkz. PausedOpen
        self.assertEqual(plan([view(cli="codex")])[0], [])
        self.assertEqual(plan([view(tmux=False)])[0], [])
        self.assertEqual(plan([view(host="yuhem")])[0], [])

    def test_same_idle_period_decided_once(self):
        _, st = plan([view()])
        self.assertEqual(plan([view()], st)[0], [])

    def test_world_manual_class_skipped(self):
        class W:
            def own_projects(self, p):
                return p

            def session_class(self, name, bp):
                return "manual"
        self.assertEqual(snw.plan_no_work_close([view()], PROJ, {}, cfg(), NOW, [], W(), open_work=lambda _p: 0, ctx=CTX)[0], [])


class PausedOpen(unittest.TestCase):
    """(1) paused/done projenin açık kalmış own oturumu: boşta + alt ajan yok + soru yok -> devir + kapat, faz DEĞİŞMEZ."""
    def proj(self, ph):
        return {"p": sw.Project(name="p", phase=ph)}

    def test_idle_open_session_of_inactive_project_is_closed_without_pause(self):
        for ph in ("paused", "done"):
            out, st = plan([view()], projects=self.proj(ph), c=cfg("act"))
            self.assertEqual(len(out), 1, ph)
            self.assertTrue(out[0].payload["inactive"])
            self.assertIn("ho_close", st)
            self.assertFalse(st.get("ho_pause"), "faz değişmemeli: paused/done proje pause a çekilmez")

    def test_work_or_review_items_do_not_block_inactive_but_questions_and_subagents_do(self):
        ctx = dict(CTX, review={"p": "bulgu:verified"})
        self.assertEqual(len(plan([view(txt="STEWARD-NEXT: bir iş")], projects=self.proj("paused"), ctx=ctx)[0]), 1)
        self.assertEqual(plan([view()], projects=self.proj("paused"), ctx=dict(CTX, open_q={"p"}))[0], [])
        self.assertEqual(plan([view(subagent_active=True)], projects=self.proj("paused"))[0], [])
        self.assertEqual(plan([view(idle_min=5)], projects=self.proj("paused"))[0], [])
        self.assertEqual(plan([view(busy=True)], projects=self.proj("paused"))[0], [])


class StaleVerified(unittest.TestCase):
    def test_stale_after_two_hours_and_reasons(self):
        self.assertFalse(snw.verified_is_stale({"verdict_at": NOW - 3600}, NOW))
        self.assertTrue(snw.verified_is_stale({"verdict_at": NOW - 7300}, NOW))
        self.assertFalse(snw.verified_is_stale({}, NOW), "damga yoksa bayat sayılmaz")
        self.assertIn("=0", snw.verified_stuck_reason(0, {"severity": "P2"}, False))
        self.assertIn("kapsamaz", snw.verified_stuck_reason(1, {"severity": "P1"}, False))
        self.assertIn("gizli", snw.verified_stuck_reason(2, {"severity": "P2"}, True))
        self.assertIn("kapsamında", snw.verified_stuck_reason(3, {"severity": "P1"}, False))


class FablePolish(unittest.TestCase):
    def test_note_next_that_is_fable_polish_is_not_work(self):
        p = sw.Project(name="p", phase="planned", notes="sıradaki: B4-B18 nesir cilası (Fable)")
        self.assertEqual(sw.next_work_hint(p, None, real_only=True), "")
        p2 = sw.Project(name="p", phase="planned", notes="sıradaki: kaynak denetimi")
        self.assertEqual(sw.next_work_hint(p2, None, real_only=True), "kaynak denetimi")
        p3 = sw.Project(name="p", phase="planned", notes="sıradaki: Fable cila\nsıradaki: gerçek iş")
        self.assertEqual(sw.next_work_hint(p3, None, real_only=True), "gerçek iş")

    def test_polish_only_note_lets_session_close(self):
        pr = {"p": sw.Project(name="p", phase="planned", notes="sıradaki: B4-B18 nesir cilası")}
        self.assertEqual(len(plan([view()], projects=pr)[0]), 1)


class Reopen(unittest.TestCase):
    PAUSED = {"p": sw.Project(name="p", phase="paused")}

    def st(self, sha="a"):
        return {"no_work_paused": {"p": {"at": NOW - 100, "sha": sha}}}

    def test_triggers(self):
        r = snw.plan_no_work_reopen(self.PAUSED, self.st(), NOW, dict(CTX, answer_pending={"p": "q9"}))
        self.assertEqual((r[0].kind, r[0].payload["trigger"], r[0].payload["question_id"]), ("no_work_reopen", "answer", "q9"))
        r = snw.plan_no_work_reopen(self.PAUSED, self.st(), NOW, dict(CTX, review={"p": "bulgu:approved"}))
        self.assertTrue(r[0].payload["trigger"].startswith("review:"))
        r = snw.plan_no_work_reopen(self.PAUSED, self.st("a"), NOW, CTX, lambda _p: "b")
        self.assertEqual(r[0].payload["trigger"], "todo_changed")

    def test_no_trigger_no_reopen(self):
        self.assertEqual(snw.plan_no_work_reopen(self.PAUSED, self.st("a"), NOW, CTX, lambda _p: "a"), [])
        self.assertEqual(snw.plan_no_work_reopen(self.PAUSED, self.st("a"), NOW, CTX, lambda _p: ""), [])      # sha bilinmiyor
        # koşan review yalnız kapatmayı engeller, yeniden açmaz (14 Kas: hve koşu başladı diye 2 kez boşa açıldı)
        self.assertEqual(snw.plan_no_work_reopen(self.PAUSED, self.st("a"), NOW, dict(CTX, review={"p": snw.RUNNING_REVIEW}), lambda _p: "a"), [])
        self.assertEqual(snw.plan_no_work_reopen(PROJ, self.st(), NOW, dict(CTX, answer_pending={"p": "q"})), [])   # artık paused değil
        self.assertEqual(snw.plan_no_work_reopen(self.PAUSED, {}, NOW, dict(CTX, answer_pending={"p": "q"})), [])   # başka sebeple paused


class ResumeAfterOff(unittest.TestCase):
    """5 Ara 2026 iso: değnekçi 5 gün kapalıyken biriken TODO değişikliği ilk turda "yeni" sayılıp paused projeler açıldı."""

    def tick(self, phase, last_tick):
        projects = {"p": sw.Project(name="p", phase=phase, cadence_minutes=0)}
        st = {"last_tick": last_tick, "todo_seen": {"p": "a"}, "no_work_paused": {"p": {"at": NOW - 9e5, "sha": "a"}}}
        kw = dict(open_work=lambda _p: 1, todo_sha=lambda _p: "b")
        acts, new = sw.plan_tick([], projects, st, sw.Config(enabled=True, mode="act"), NOW, [], [], **kw)
        return projects, st, [a for a in acts if a.name == "p"], new

    def test_changes_made_while_off_only_refresh_the_baseline(self):
        for phase in ("paused", "done"):
            projects, st, acts, new = self.tick(phase, NOW - 5 * 86400)
            self.assertEqual(acts, [], phase)
            self.assertEqual(new["todo_seen"]["p"], "b")
            self.assertEqual(new["no_work_paused"]["p"]["sha"], "b")
            self.assertEqual(st["no_work_paused"]["p"]["sha"], "a", "girdi durumu değişmez")
            self.assertEqual(snw.plan_no_work_reopen(projects, new, NOW, CTX, lambda _p: "b"), [])
            again, _ = sw.plan_tick([], projects, new, sw.Config(enabled=True, mode="act"), NOW + 60, [], [],
                                    open_work=lambda _p: 1, todo_sha=lambda _p: "b")
            self.assertEqual([a for a in again if a.name == "p"], [], "sonraki turda süpürme de açmaz: " + phase)

    def test_change_between_ordinary_ticks_still_triggers(self):
        projects, _st, _acts, new = self.tick("paused", NOW - 60)
        self.assertEqual([a.payload["trigger"] for a in snw.plan_no_work_reopen(projects, new, NOW, CTX, lambda _p: "b")],
                         ["todo_changed"])


class OwnerPause(_Tmp):
    """Sahibin ELLE paused yaptığı proje "iş yok" kaydı taşımaz: kendiliğinden açılmaz, yalnız sorulur."""

    def record(self, name):
        sw.save_state(dict(sw.load_state(), no_work_paused={name: {"at": NOW, "sha": "a"}}))

    def test_setting_phase_by_hand_drops_the_engine_record(self):
        sw.upsert_project("p", phase="paused", cadence_minutes=0)
        self.record("p")
        sw.upsert_project("p", notes="yalnız not")
        self.assertIn("p", sw.load_state()["no_work_paused"])
        self.assertTrue(ws.http_project_upsert({"name": "p", "phase": "paused"})["ok"])
        self.assertNotIn("p", sw.load_state().get("no_work_paused") or {})

    def test_closing_an_owner_paused_session_adds_no_record(self):
        sw.upsert_project("o", phase="paused", cadence_minutes=0)
        act = sw.Action("stop", "o", "x", {"pause": {"project": "o", "reason": snw.NO_WORK_REASON}})
        with mock.patch.object(ws, "_act", lambda *a, **k: {"ok": True}), mock.patch.object(ws, "_target", lambda *a, **k: None):
            ws._apply(act, sw.Config(enabled=True), sw.load_projects())
        self.assertNotIn("o", sw.load_state().get("no_work_paused") or {})

    def test_reclosing_an_engine_paused_project_keeps_the_record(self):
        sw.upsert_project("e", phase="paused", cadence_minutes=0)
        self.record("e")
        act = sw.Action("stop", "e", "x", {"pause": {"project": "e", "reason": snw.NO_WORK_REASON}})
        with mock.patch.object(ws, "_act", lambda *a, **k: {"ok": True}), mock.patch.object(ws, "_target", lambda *a, **k: None):
            ws._apply(act, sw.Config(enabled=True), sw.load_projects())
        self.assertIn("e", sw.load_state()["no_work_paused"])


class Apply(_Tmp):
    """paused -> planned + fresh bayrağı; direktif tetikleyicisi."""

    def test_directive_reopens_only_no_work_paused(self):
        sw.upsert_project("p", phase="paused", cadence_minutes=0)
        st = sw.load_state()
        st["no_work_paused"] = {"p": {"at": NOW, "sha": "a"}}
        sw.save_state(st)
        p = sw.load_projects()["p"]
        self.assertTrue(ws._no_work_directive_reopen(p, "default"))
        self.assertEqual(sw.load_projects()["p"].phase, "planned")
        self.assertNotIn("no_work_paused", sw.load_state())
        self.assertTrue(ws._consume_fresh_start("p", "default"))              # --new bayrağı bir kez
        self.assertFalse(ws._consume_fresh_start("p", "default"))
        self.assertIn("no_work_reopen", [e["event"] for e in sw.tail_log(20)])

    def close(self, name):
        """"iş yok" devri bitti, oturum durdu: motorun `stop` + `pause` yükü."""
        act = sw.Action("stop", name, "x", {"pause": {"project": name, "reason": snw.NO_WORK_REASON}})
        with mock.patch.object(ws, "_act", lambda *a, **k: {"ok": True}), mock.patch.object(ws, "_target", lambda *a, **k: None):
            ws._apply(act, sw.Config(enabled=True), sw.load_projects())

    def test_cadence_project_stays_planned_after_no_work_close(self):
        # 28 Kas buweb (cadence 720): "iş yok" kapanışı paused yapınca 12 saatlik tur ölüyordu
        sw.upsert_project("buweb", phase="planned", cadence_minutes=720, notes="eski not")
        ws.labels.update("buweb", ["periodic"])
        self.close("buweb")
        p = sw.load_projects()["buweb"]
        self.assertEqual(p.phase, "planned")                                  # paused yalnız sahip kararı
        self.assertIn("eski not", p.notes)
        self.assertIn(f"[kapandı ", p.notes)
        self.assertNotIn("buweb", sw.load_state().get("no_work_paused") or {})
        self.assertTrue(ws._consume_fresh_start("buweb", "default"))          # sıradaki tur yine YENİ konuşma (`--new`)

    def test_cadence_project_without_periodic_label_is_paused_after_no_work_close(self):
        # sahip q20261128_213941_c6a7 (c): yalnız `periodic` etiketli proje planned kalır
        sw.upsert_project("c", phase="planned", cadence_minutes=720)
        self.close("c")
        self.assertEqual(sw.load_projects()["c"].phase, "paused")
        self.assertIn("c", sw.load_state()["no_work_paused"])
        self.assertFalse(ws._consume_fresh_start("c", "default"))

    def test_periodic_label_without_cadence_is_paused(self):
        sw.upsert_project("z", phase="planned", cadence_minutes=0)
        ws.labels.update("z", ["periodic"])
        self.close("z")
        self.assertEqual(sw.load_projects()["z"].phase, "paused")

    def test_manual_only_project_is_still_paused_after_no_work_close(self):
        sw.upsert_project("m", phase="planned", cadence_minutes=0)
        self.close("m")
        self.assertEqual(sw.load_projects()["m"].phase, "paused")
        self.assertIn("m", sw.load_state()["no_work_paused"])
        self.assertFalse(ws._consume_fresh_start("m", "default"))             # bayrağı yeniden açılış (`no_work_reopen`) koyar

    def test_owner_paused_cadence_project_stays_paused(self):
        sw.upsert_project("o", phase="paused", cadence_minutes=720)
        self.close("o")
        self.assertEqual(sw.load_projects()["o"].phase, "paused")

    def test_manual_pause_is_not_reopened_by_directive(self):
        sw.upsert_project("q", phase="paused", cadence_minutes=0)
        self.assertFalse(ws._no_work_directive_reopen(sw.load_projects()["q"], "default"))
        self.assertEqual(sw.load_projects()["q"].phase, "paused")


if __name__ == "__main__":
    unittest.main()


class LessonContext(_Tmp):
    """Direktif 7a73a23dc6a7: yalnız HENÜZ İLETİLECEK ders kapanışı engeller ve durdurulmuş projeyi açar."""

    LINE = "- ucli: model bitiremedi"

    def ctx_for(self, **state):
        c = cfg(mode="act", lessons_project="p")
        paths = sw.paths_for(c.sid)
        sw.save_state(dict(sw.load_state(paths), **state), paths)
        lesson = (ws.sl.line_hash(self.LINE), self.LINE)
        with mock.patch.object(ws, "_lessons", lambda _c: [lesson]):
            out = ws._close_ctx(c, paths)
        self.assertEqual(out["errors"], [])
        return out

    def test_undelivered_lesson_blocks_close_and_reopens(self):
        ctx = self.ctx_for()
        self.assertEqual(plan([view()], ctx=ctx)[1]["no_work_report"]["p"]["why"], "no_review_item:ders:bekliyor")
        paused = {"p": sw.Project(name="p", phase="paused", cadence_minutes=0)}
        acts = snw.plan_no_work_reopen(paused, {"no_work_paused": {"p": {"at": NOW, "sha": ""}}}, NOW, ctx)
        self.assertEqual([a.payload["trigger"] for a in acts], ["review:ders:bekliyor"])

    def test_sent_or_failed_lesson_neither_blocks_nor_reopens(self):
        h = ws.sl.line_hash(self.LINE)
        for state in ({"lessons_sent": [h], "lessons_sent_at": {h: time.time() - 20 * 3600}},
                      {"lessons_sent": [h]}, {"lessons_fail": {h: ws.sl.FAIL_MAX}}):
            with self.subTest(state=sorted(state)):
                ctx = self.ctx_for(**dict({"lessons_sent": [], "lessons_sent_at": {}, "lessons_fail": {}}, **state))
                self.assertNotIn("p", ctx["review"])
                self.assertEqual(plan([view()], ctx=ctx)[1]["no_work_report"]["p"]["why"], "")


class ChainStopIsExact(unittest.TestCase):
    """keepwarm/iş-yok zinciri durdurması TAM oturum adıyla (exact=True); sıradan stop eski imzayla (review cops 2 Kas)."""
    def test_pause_payload_stop_passes_exact(self):
        from unittest import mock
        from claudeops.commands import web_steward as ws
        from claudeops import steward as sw_
        calls = []
        with mock.patch.object(ws, "_act", lambda n, *a, **k: calls.append((n, a, k)) or {"ok": False}), \
                mock.patch.object(ws, "_target", lambda *a, **k: None):
            cfg = sw_.Config()
            ws._apply(sw_.Action("stop", "cli", "t", {"pause": {"project": "cli", "reason": "iş yok"}}), cfg, {})
            ws._apply(sw_.Action("stop", "cli", "t"), cfg, {})
        stops = [c for c in calls if c[0] == "stop"]
        self.assertEqual(stops[0][2].get("exact"), True)
        self.assertNotIn("exact", stops[1][2])
