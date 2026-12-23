import unittest

from claudeops import steward as sw


class ShutdownNoteResultTests(unittest.TestCase):
    def test_failure_rolls_back_then_gives_up(self):
        it = {"stage": "ho", "at": 1.0}
        for i in range(sw.SHUTDOWN_ACTION_FAIL_MAX - 1):
            self.assertTrue(sw.shutdown_note_result(it, "handover", {"ok": False, "error": "not running"}, 2.0))
            self.assertEqual(it["stage"], "wait")
            it["stage"] = "ho"
        self.assertFalse(sw.shutdown_note_result(it, "handover", {"ok": False, "error": "not running"}, 3.0))
        self.assertEqual(it["stage"], "ho_failed")
        self.assertIn("ho_failed", sw._SD_TERMINAL)
        self.assertEqual(it["fail_error"], "not running")

    def test_stop_failure_goes_back_to_ho(self):
        it = {"stage": "closed", "at": 1.0}
        self.assertTrue(sw.shutdown_note_result(it, "stop", {"ok": False}, 2.0))
        self.assertEqual(it["stage"], "ho")

    def test_failed_stop_is_retried_end_to_end(self):
        # TODO 2026-10-28 (21): stop başarısız -> `at` yenilenince `last_activity >= at` bir daha tutmuyor, oturum açık kalıyordu
        cfg = sw.Config()
        projects = {"ncs": sw.Project(name="ncs")}
        v = sw.SessionView(name="ncs", running=True, cwd="/x", cli="claude", last_activity=100.0)
        _, sd, _ = sw.plan_shutdown([v], projects, {}, cfg, 1000.0)
        v2 = sw.SessionView(name="ncs", running=True, cwd="/x", cli="claude", last_activity=1500.0,
                            last_assistant=sw.READY_FOR_HANDOVER)
        acts, sd, _ = sw.plan_shutdown([v2], projects, sd, cfg, 1600.0)
        self.assertEqual([(a.kind, a.name) for a in acts], [("stop", "ncs")])
        self.assertTrue(sw.shutdown_note_result(sd["items"]["ncs"], "stop", {"ok": False, "error": "lock"}, 1601.0))
        acts, sd, done = sw.plan_shutdown([v2], projects, sd, cfg, 1700.0)
        self.assertEqual([(a.kind, a.name) for a in acts], [("stop", "ncs")])      # yeniden denendi
        self.assertNotEqual(sd["items"]["ncs"]["stage"], "ho_timeout")

    def _ho_step(self, now, **kw):
        """Devir 1000'de istendi; `now`daki adım: (eylemler, aşama)."""
        sd = {"started": 900.0, "init": True, "items": {"ncs": {"stage": "ho", "at": 1000.0}}}
        v = sw.SessionView(name="ncs", running=True, cwd="/x", **kw)
        acts, sd, _ = sw.plan_shutdown([v], {"ncs": sw.Project(name="ncs")}, sd, sw.Config(), now)
        return [(a.kind, a.name) for a in acts], sd["items"]["ncs"]["stage"]

    def test_session_still_writing_the_note_is_not_timed_out(self):
        # TODO 2026-10-30: vrk/anomaly 10. dakikada `ho_timeout` oldu, devir notları 1-9 dk sonra yazıldı, oturumlar açık kaldı
        late = 1000.0 + sw.SHUTDOWN_HO_MAX_SECONDS + 60
        for kw in ({"busy": True, "last_activity": late - 200}, {"busy": False, "last_activity": late - 5},
                   {"busy": False, "last_activity": late - 200, "subagent_active": True}):
            self.assertEqual(self._ho_step(late, **kw), ([], "ho"), kw)
        self.assertEqual(self._ho_step(late + 300, busy=False, last_activity=late + 200, last_assistant=sw.READY_FOR_HANDOVER),
                         ([("stop", "ncs")], "closed"))

    def test_handover_wait_stays_bounded(self):
        late = 1000.0 + sw.SHUTDOWN_HO_MAX_SECONDS + 60
        self.assertEqual(self._ho_step(late, busy=False, last_activity=late - 200), ([], "ho_timeout"))      # sustu, not yok
        self.assertEqual(self._ho_step(late, busy=True, last_activity=late, waiting_for="permission"), ([], "ho_timeout"))
        end = 1000.0 + sw.SHUTDOWN_WAIT_MAX_SECONDS
        self.assertEqual(self._ho_step(end, busy=True, last_activity=end), ([], "ho_timeout"))

    def test_success_resets_counter(self):
        it = {"stage": "ho", "fails": 3}
        self.assertFalse(sw.shutdown_note_result(it, "handover", {"ok": True}, 2.0))
        self.assertNotIn("fails", it)

    def test_destructive_budget_defers_without_counting_failure(self):
        # TODO 361: host bütçesine takılan stop hata sayılmaz; sınırsız tekrar da `ho_failed`e düşmez
        it = {"stage": "closed", "at": 1.0}
        for _ in range(sw.SHUTDOWN_ACTION_FAIL_MAX + 2):
            self.assertTrue(sw.shutdown_note_result(it, "stop", {"ok": False, "code": "destructive_budget"}, 2.0))
            self.assertEqual(it["stage"], "ho")
        self.assertNotIn("fails", it)

    def test_terminal_plan_finishes(self):
        cfg = sw.Config()
        sd = {"init": True, "started": 0.0, "items": {"x": {"stage": "ho_failed", "at": 1.0}}}
        _, _, done = sw.plan_shutdown([], {}, sd, cfg, 10.0)
        self.assertTrue(done)


if __name__ == "__main__":
    unittest.main()
