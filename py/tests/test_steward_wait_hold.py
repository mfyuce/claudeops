"""29 Kas sahip şikâyeti: onay kutusunda bekleyen oturum kapatılıyordu. claude süreç kaydındaki BOŞ OLMAYAN her `waitingFor`
planlayıcıda "kapatma/yeniden açma" demektir; 10 dk'yı aşan bekleyiş sahibe bir kez bildirilir. SAF planlayıcı; oturum yok."""
import json
import os
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import owner_dialog, settings, steward as sw, steward_keepwarm as skw, steward_nowork as snw, stuck  # noqa: E402
from claudeops.commands import web, web_steward as ws  # noqa: E402

NOW = 1_800_000_000.0
WAIT = "permission prompt"


def view(name="p", waiting=WAIT, **kw):
    base = dict(running=True, cwd="/w", cli="claude", busy=False, tmux=True, history_size=100, started_at=1000.0,
                last_activity=NOW - 3600, waiting_for=waiting, waiting_since=NOW - 120 if waiting else 0.0)
    base.update(kw)
    return sw.SessionView(name=name, **base)


def cfg(**kw):
    c = sw.Config(enabled=True)
    for k, v in kw.items():
        setattr(c, k, v)
    return c


PROJ = {"p": sw.Project(name="p", phase="planned")}
CLOSING = ("handover", "stop", "respawn", "idle_close")


def tick(v, state=None, c=None, projects=PROJ, now=NOW):
    return sw.plan_tick([v], projects, state or {}, c or cfg(), now, [], [])


def closing(actions, name="p"):
    return [a.kind for a in actions if a.name == name and a.kind in CLOSING]


class HandoverPending(unittest.TestCase):
    """Devir gönderildi, sonra onay kutusu çıktı: süre dolsa da kapatma/yeniden açma yok."""

    def check(self, state, v=None):
        v = v or view()
        acts, st = tick(v, state)
        self.assertEqual(closing(acts), [])
        self.assertIn(v.name, st["ho_pending"])
        return acts, st

    def test_expired_grace_does_not_respawn(self):
        acts, st = self.check({"ho_pending": {"p": NOW - 3600}})
        self.assertEqual([(a.kind, a.reason) for a in acts if a.name == "p" and a.kind == "handover_deferred"],
                         [("handover_deferred", "waiting_for")])
        self.assertEqual(st["ho_pending"]["p"], NOW)          # kutu kapanınca süre yeniden işler
        acts2, _ = tick(view(), st, now=NOW + 60)
        self.assertEqual([a.kind for a in acts2 if a.kind == "handover_deferred"], [])      # bir kez kaydedilir

    def test_dialog_closed_restarts_grace_then_respawns(self):
        _, st = self.check({"ho_pending": {"p": NOW - 3600}})
        acts, _ = tick(view(waiting=""), st, now=NOW + 60)
        self.assertEqual(closing(acts), [])
        acts, _ = tick(view(waiting=""), st, now=NOW + cfg().ho_grace_minutes * 60 + 60)
        self.assertEqual(closing(acts), ["respawn"])

    def test_ready_marker_does_not_respawn(self):
        self.check({"ho_pending": {"p": NOW - 3600}}, view(last_assistant="READY FOR HANDOVER"))

    def test_done_close_does_not_stop(self):
        self.check({"ho_pending": {"p": NOW - 3600}, "ho_close": {"p": "p"}})

    def test_any_non_empty_waiting_value_holds(self):
        for w in ("permission prompt", "dialog open", "input needed", "waiting", "yeni bir tür"):
            with self.subTest(w=w):
                self.check({"ho_pending": {"p": NOW - 3600}}, view(waiting=w))


class OtherClosers(unittest.TestCase):
    def test_threshold_handover_is_deferred_even_over_force_limits(self):
        v = view(context_tokens=10_000_000)
        self.assertEqual(sw.handover_defer_decision(v, cfg(), NOW, NOW - 10 ** 6, 10_000_000, 1000), ("defer", "waiting_for"))
        self.assertEqual(sw.handover_defer_decision(view(waiting=""), cfg(), NOW, None, 10_000_000, 1000)[0], "go")

    def test_done_phase_close_waits(self):
        projects = {"p": sw.Project(name="p", phase="paused")}
        acts, st = tick(view(), {"pause_close": {"p": NOW - 60}}, projects=projects)
        self.assertEqual(closing(acts), [])
        self.assertIn("p", st["pause_close"])

    def test_done_confirmed_does_not_stop_or_hand_over(self):
        v = view(last_assistant="STEWARD-DONE-CONFIRMED: abc1234 kalan açık iş 0, kanıt")
        acts, st = tick(v, c=cfg(done_handover=False))
        self.assertEqual(closing(acts), [])
        self.assertIn("p", st.get("pause_close") or {})

    def test_slot_pressure_idle_stop_skips_waiting(self):
        projects = {"p": sw.Project(name="p", phase="planned"), "q": sw.Project(name="q", phase="planned")}
        c = cfg(max_active=1, stop_idle_minutes=10)
        acts, _ = tick(view(), c=c, projects=projects)
        self.assertEqual(closing(acts), [])
        acts, _ = tick(view(waiting=""), c=c, projects=projects)
        self.assertIn("stop", closing(acts))

    def test_shutdown_sends_nothing_and_never_stops(self):
        c = cfg()
        acts, sd, _ = sw.plan_shutdown([view()], PROJ, {}, c, NOW)
        self.assertEqual(closing(acts), [])
        sd = {"started": NOW - 60, "init": True, "items": {"p": {"stage": "ho", "at": NOW - 60, "ho_at": NOW - 60}}}
        v = view(last_assistant="READY FOR HANDOVER", last_activity=NOW - 30)
        acts, sd2, _ = sw.plan_shutdown([v], PROJ, sd, c, NOW)
        self.assertEqual(closing(acts), [])
        self.assertEqual(sd2["items"]["p"]["stage"], "ho")
        acts, sd3, _ = sw.plan_shutdown([v], PROJ, sd, c, NOW + sw.SHUTDOWN_HO_MAX_SECONDS)
        self.assertEqual((closing(acts), sd3["items"]["p"]["stage"]), ([], "ho_timeout"))      # açık bırakılır

    def test_no_work_close_and_keepwarm_skip_waiting(self):
        c = cfg(no_work_close="act", keepwarm="act")
        txt = "bitti\nSTEWARD-NEXT: yok"
        ctx = {"open_q": [], "answer_pending": [], "review": {}, "jobs": []}
        res = snw.check_session(view(last_assistant=txt), PROJ["p"], {}, c, NOW, lambda _p: 0, ctx)
        self.assertEqual((res["close"], res["why"]), (False, "no_question"))
        self.assertTrue(snw.check_session(view(waiting="", last_assistant=txt), PROJ["p"], {}, c, NOW, lambda _p: 0, ctx)["close"])
        v = view(last_activity=NOW - 54 * 60, context_tokens=300_000)
        self.assertEqual(skw.plan_keepwarm([v], PROJ, {}, c, NOW, [], open_work=lambda _p: 2)[0], [])


class OwnerNotice(unittest.TestCase):
    def notices(self, v, state=None, now=NOW, **kw):
        acts, st = tick(v, state, now=now, **kw)
        return [a for a in acts if a.kind == "wait_notice"], st

    def test_one_notice_after_ten_minutes(self):
        young, st = self.notices(view(waiting_since=NOW - sw.WAIT_NOTICE_SECONDS + 1))
        self.assertEqual(young, [])
        v = view(waiting_since=NOW - sw.WAIT_NOTICE_SECONDS)
        got, st = self.notices(v, st)
        self.assertEqual([(a.name, a.reason, a.payload["minutes"]) for a in got], [("p", WAIT, 10)])
        self.assertEqual(self.notices(v, st, now=NOW + 3600)[0], [])

    def test_new_episode_notifies_again_and_state_is_cleared(self):
        old = view(waiting_since=NOW - 3600)
        _, st = self.notices(old)
        _, st = self.notices(view(waiting=""), st)
        self.assertNotIn("wait_notice", st)
        got, _ = self.notices(view(waiting_since=NOW - 700), st)
        self.assertEqual(len(got), 1)

    def test_unknown_start_is_counted_from_first_sight(self):
        v = view(waiting_since=0.0)
        got, st = self.notices(v)
        self.assertEqual(got, [])
        got, _ = self.notices(v, st, now=NOW + sw.WAIT_NOTICE_SECONDS)
        self.assertEqual(len(got), 1)

    def test_unmanaged_session_is_not_reported(self):
        self.assertEqual(self.notices(view(name="sahibin-oturumu", waiting_since=NOW - 3600))[0], [])

    def test_observe_mode_still_notifies(self):
        got, _ = self.notices(view(waiting_since=NOW - 3600), c=cfg(mode="observe"))
        self.assertEqual(len(got), 1)
        self.assertNotIn("wait_notice", sw.OBSERVE_SKIPPED)


# ── uygulama katmanı (gerçek oturum/ağ/ntfy YOK: geçici değnekçi dizini + geçici süreç kaydı dizini) ───────────

PID = 99_999_000       # pid_max üstü: gerçek bir süreçle çakışmaz


class _App(_Tmp):
    def setUp(self):
        super().setUp()
        ws._reset_contexts()
        self.addCleanup(ws._reset_contexts)
        self.sessions_dir = os.path.join(self.dir.name, "sessions")
        os.makedirs(self.sessions_dir)
        self.acts, self.notes = [], []
        self.live = [SimpleNamespace(name="p", base="p", pid=PID, cli="claude", cwd="/w", sid="s", model="", effort="",
                                     cpu=0.0)]
        for p in (mock.patch.object(ws.paths_mod, "SESSIONS_DIR", self.sessions_dir),
                  mock.patch.object(ws, "_scan", lambda: list(self.live)),
                  mock.patch.object(ws, "_act", lambda n, *a, **k: self.acts.append((n,) + a) or {"ok": True}),
                  mock.patch.object(ws, "notify_phone", lambda text, **k: self.notes.append(text) or True),
                  mock.patch.object(ws, "spawn_session", mock.Mock(side_effect=AssertionError("gerçek oturum açılmaz")))):
            p.start()
            self.addCleanup(p.stop)
        settings.save_settings({"steward": {"enabled": "on", "mode": "act"}})
        sw.upsert_project("p", phase="planned", cadence_minutes=0)
        self.record(WAIT)

    def record(self, waiting, pid=PID, **kw):
        doc = dict({"pid": pid, "status": "waiting" if waiting else "idle"}, **kw)
        if waiting:
            doc["waitingFor"] = waiting
        with open(os.path.join(self.sessions_dir, f"{pid}.json"), "w", encoding="utf-8") as f:
            json.dump(doc, f)

    def apply(self, action):
        return ws._apply(action, ws.steward_config(), sw.load_projects(), ws._world())

    def events(self, name):
        return [e for e in sw.tail_log(200) if e.get("event") == name]


class Facts(_App):
    def test_record_gives_waiting_value_and_start(self):
        self.record(WAIT, statusUpdatedAt=1_700_000_000_500)
        self.assertEqual(owner_dialog.session_waiting(self.sessions_dir, PID), (WAIT, 1_700_000_000.5))
        for bad in ("x", None, -5, float("inf")):
            self.record(WAIT, statusUpdatedAt=bad)
            self.assertEqual(owner_dialog.session_waiting(self.sessions_dir, PID), (WAIT, 0.0))
        self.record("")
        self.assertEqual(owner_dialog.session_waiting(self.sessions_dir, PID), ("", 0.0))

    def test_permission_prompt_is_waiting_but_not_a_question(self):
        self.record(WAIT, statusUpdatedAt=1_700_000_000_000)
        with mock.patch.object(ws.bg_work, "tail_lines", lambda *a: []):       # transkript sessiz
            self.assertEqual(ws.owner_dialog_for("/w", "s", "claude", PID), (False, 0.0, WAIT, 1_700_000_000.0))
            self.record("input needed")
            self.assertEqual(ws.owner_dialog_for("/w", "s", "claude", PID), (True, 0.0, "input needed", 0.0))
        self.assertEqual(ws.owner_dialog_for("/w", "s", "codex", PID), (False, 0.0, "", 0.0))

    def test_status_row_fields(self):
        self.record(WAIT, statusUpdatedAt=1_700_000_000_000)
        self.assertEqual(ws.waiting_row_fields(self.live[0]), {"waiting_for": WAIT, "waiting_since": 1_700_000_000.0})
        for s in (None, SimpleNamespace(cli="codex", pid=PID)):
            self.assertEqual(ws.waiting_row_fields(s), {"waiting_for": "", "waiting_since": None})

    def test_session_facts_report_value_and_age(self):
        proc = SimpleNamespace(name="p", pid=PID, cli="shell", cwd="/w", sid="s", model="", effort="")
        with mock.patch.object(web, "find_sessions", lambda **k: [proc]), \
                mock.patch.object(web.web_steward, "owner_dialog_for", lambda *a: (False, 0.0, WAIT, NOW - 90)), \
                mock.patch.object(web.time, "time", lambda: NOW):
            f = web._session_facts(["p"])["sessions"]["p"]
        self.assertEqual((f["waiting_for"], f["waiting_age_s"], f["question_open"]), (WAIT, 90.0, False))

    def test_remote_row_and_facts(self):
        v = ws._remote_view({"name": "p", "running": True, "cli": "claude", "waiting_for": WAIT}, "h", NOW)
        self.assertEqual((v.waiting_for, v.waiting_since), (WAIT, 0.0))
        ws._apply_facts(v, {}, NOW, None)                                        # eski facts: satır değeri kalır
        self.assertEqual(v.waiting_for, WAIT)
        ws._apply_facts(v, {"waiting_for": "dialog open", "waiting_age_s": 700}, NOW, None)
        self.assertEqual((v.waiting_for, v.waiting_since), ("dialog open", NOW - 700))
        ws._apply_facts(v, {"waiting_for": "", "waiting_age_s": None}, NOW, None)
        self.assertEqual((v.waiting_for, v.waiting_since), ("", 0.0))


class ApplyLayer(_App):
    def test_wait_notice_notifies_and_logs_without_touching_the_session(self):
        res = self.apply(sw.Action("wait_notice", "p", WAIT, {"minutes": 12}))
        self.assertEqual((res["ok"], res["notified"], self.acts), (True, True, []))
        self.assertEqual(len(self.notes), 1)
        for part in ("p", "12 dk", WAIT):
            self.assertIn(part, self.notes[0])
        self.assertEqual([(e["name"], e["reason"], e["minutes"]) for e in self.events("wait_notice")], [("p", WAIT, 12)])
        settings.save_settings({"steward": {"enabled": "on", "mode": "act", "lang": "en"}})
        self.apply(sw.Action("wait_notice", "p", WAIT, {"minutes": 12}))
        self.assertIn("for 12 min", self.notes[1])

    def test_last_gate_refuses_stop_and_respawn(self):
        for kind in ("stop", "respawn"):
            with self.subTest(kind=kind):
                res = self.apply(sw.Action(kind, "p", "t"))
                self.assertEqual((res["ok"], res.get("code"), res.get("waiting_for"), self.acts),
                                 (False, "waiting_for", WAIT, []))
        self.record("")
        self.assertTrue(self.apply(sw.Action("stop", "p", "t"))["ok"])
        self.assertEqual([a[:2] for a in self.acts], [("stop", "p")])

    def test_refused_close_keeps_its_trace(self):
        prev = {"ho_pending": {"p": 1.0}, "ho_close": {"p": "p"}, "ho_pause": {"p": "neden"}}
        ws._requeue_waiting(sw.Action("stop", "p", "t"), prev, ws._world(), sw.paths_for("default"))
        st = sw.load_state()
        self.assertEqual((st["ho_close"], st["ho_pause"]), ({"p": "p"}, {"p": "neden"}))
        self.assertGreater(st["ho_pending"]["p"], 1.0)                           # süre baştan
        sw.save_state({}, "default")
        ws._requeue_waiting(sw.Action("stop", "p", "STEWARD-DONE"), {}, ws._world(), sw.paths_for("default"))
        self.assertEqual(list(sw.load_state()["pause_close"]), ["p"])

    def test_shutdown_refusal_is_a_deferral(self):
        it = {"stage": "closed", "at": NOW, "ho_at": NOW}
        self.assertTrue(sw.shutdown_note_result(it, "stop", {"ok": False, "code": "waiting_for"}, NOW))
        self.assertEqual((it["stage"], it.get("fails")), ("ho", None))

    def test_brain_stop_request_is_refused(self):
        res = ws.http_stop({"name": "p", "actor": "brain"})
        self.assertEqual((res["ok"], res.get("code"), self.acts), (False, "waiting_for", []))
        self.assertNotIn("brain_stopped", sw.load_state())
        sw.upsert_project("p", phase="paused")
        self.assertEqual(ws.http_stop({"name": "p", "actor": "brain"}).get("code"), "waiting_for")
        self.assertEqual(self.acts, [])

    def test_finished_conversation_is_not_restarted_while_waiting(self):
        stops = []
        with mock.patch.object(ws, "_live_ho_done", lambda s: True), \
                mock.patch.object(ws, "_send", mock.Mock(side_effect=AssertionError("kutuya tuş basılmaz"))), \
                mock.patch.object(ws, "_stop_exact_and_wait", lambda *a, **k: stops.append(a[0]) or {"ok": False}):
            self.assertFalse(ws._give_directive(sw.load_projects()["p"], "devam", reason="directive")["ok"])
            self.assertEqual(stops, [])
            self.record("")
            ws._give_directive(sw.load_projects()["p"], "devam", reason="directive")
            self.assertEqual(stops, ["p"])          # kutu yoksa eski davranış: biten konuşma durdurulup taze açılır

    def test_waiting_brain_is_not_restarted(self):
        cfg = ws.steward_config()
        self.live[0].name = cfg.brain_name
        res = ws.brain_restart_for_stuck_input(cfg)
        self.assertEqual((res["ok"], res.get("code"), self.acts), (False, "waiting_for", []))
        self.assertIsNone(ws._brain_notools_recover(cfg))
        with mock.patch.object(ws, "run_tour", lambda *a, **k: {"ok": False, "code": "question_open"}):
            for _ in range(ws.TOUR_FAILS_BEFORE_RESTART + 1):
                self.apply(sw.Action("tour", cfg.brain_name, "1 madde", {"items": []}))
        self.assertEqual((sw.load_state().get("tour_fail"), self.acts, self.events("brain_unstick")), (None, [], []))

    def test_quota_hard_stop_skips_waiting_sessions(self):
        self.record("", pid=PID + 1)
        views = [sw.SessionView(name="p", running=True, cli="claude", waiting_for=WAIT),
                 sw.SessionView(name="q", running=True, cli="claude")]
        sw.upsert_project("q", phase="planned", cadence_minutes=0)
        for brain_cli in ("claude", "ucli"):        # tam kapatma ve sayaçlı (scoped) yol
            with self.subTest(brain_cli=brain_cli):
                settings.save_settings({"steward": {"enabled": "on", "mode": "act", "brain_cli": brain_cli}})
                applied = []
                with mock.patch.object(ws, "steward_ids", lambda: ["default"]), \
                        mock.patch.object(ws, "shutdown_start", lambda sid: {"ok": True}), \
                        mock.patch.object(ws, "_collect_views", lambda cfg, **kw: views), \
                        mock.patch.dict(ws._QUOTA, {"closed": [], "closed_at": 0.0}), \
                        mock.patch.object(ws, "_apply", lambda a, *r: applied.append((a.kind, a.name)) or {"ok": True}):
                    ws._quota_stop("sınır", hard=True)
                self.assertEqual(applied, [("stop", "q")])
        self.assertEqual({(e["name"], e["reason"]) for e in self.events("quota_stop_skipped_waiting")}, {("p", WAIT)})

    def test_quota_hard_after_graceful_stops_running_sessions(self):
        """F10-1: ilk kademe kimliği kapatır (`enabled=off`); son limitte meşgul oturumlar yine de durdurulur."""
        views = [sw.SessionView(name="p", running=True, cli="claude", waiting_for=WAIT),
                 sw.SessionView(name="q", running=True, cli="claude")]
        sw.upsert_project("q", phase="planned", cadence_minutes=0)
        off = {"steward": {"enabled": "off", "mode": "act"}}
        for human, want in ((False, [("stop", "q")]), (True, [])):
            with self.subTest(human=human):
                settings.save_settings({"steward": {"enabled": "on", "mode": "act"}})
                applied, downs = [], []
                with mock.patch.object(ws, "steward_ids", lambda: ["default"]), \
                        mock.patch.object(ws, "shutdown_start", lambda sid: downs.append(sid) or settings.save_settings(off)), \
                        mock.patch.object(ws, "_collect_views", lambda cfg, **kw: views), \
                        mock.patch.dict(ws._QUOTA, {"closed": [], "closed_at": 0.0}), \
                        mock.patch.object(ws, "_apply", lambda a, *r: applied.append((a.kind, a.name)) or {"ok": True}):
                    ws._quota_stop("kademe", hard=False)
                    self.assertEqual((applied, ws._QUOTA["closed"]), ([], ["default"]))
                    if human:
                        ws._mark_human_off("default")
                    ws._quota_stop("sınır", hard=True)
                self.assertEqual((applied, downs), (want, ["default"]))

    def test_quota_hard_leaves_identity_it_did_not_close(self):
        settings.save_settings({"steward": {"enabled": "off", "mode": "act"}})
        applied = []
        with mock.patch.object(ws, "steward_ids", lambda: ["default"]), \
                mock.patch.object(ws, "_collect_views", lambda cfg, **kw: [sw.SessionView(name="p", running=True, cli="claude")]), \
                mock.patch.dict(ws._QUOTA, {"closed": [], "closed_at": 0.0}), \
                mock.patch.object(ws, "_apply", lambda a, *r: applied.append(a) or {"ok": True}):
            ws._quota_stop("sınır", hard=True)
        self.assertEqual(applied, [])

    def test_stuck_recovery_skips_waiting_sessions(self):
        provider = mock.Mock(wants_stuck_recovery=lambda: True, last_message_role=lambda *a: "user",
                             live_busy=lambda *a: False)
        with mock.patch.object(stuck, "get_provider", lambda cli: provider), \
                mock.patch.object(stuck, "_own_conversation", lambda s: "s1"):   # konuşma kimliği kesin: tek engel kutu
            self.assertEqual(stuck.find_stuck(self.live), [])
            self.record("")
            self.assertEqual([i.session.name for i in stuck.find_stuck(self.live)], ["p"])


if __name__ == "__main__":
    unittest.main()
