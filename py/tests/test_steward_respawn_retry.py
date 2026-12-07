"""Respawn yarıda kalırsa oturum kapalı unutulmaz (6 Ara cops: stop ok, yönerge "send failed", oturum tmux'ta YOK,
yeniden deneme ve bildirim YOK). `plan_tick` respawn'ı planlarken `ho_pending` izini siler; uygulama başarısız VE oturum
yoksa iz geri yazılır (sonraki tick yeniden dener), art arda başarısızlıkta sahibe TEK bildirim gider.

Çalıştırma: python3 -m unittest discover -s py/tests"""
import os
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402

SEND_FAILED = {"ok": False, "error": "send failed"}


class RespawnRetry(_Tmp):
    def setUp(self):
        super().setUp()
        self.cfg = ws.steward_config()
        self.projects = {"p": sw.Project(name="p", phase="planned")}
        self.running = None
        self.start = {"ok": True, "started": True}
        self.directive = dict(SEND_FAILED)
        self.notes = []
        for name, fake in (("_target", lambda *a, **k: None),
                           ("_locate", lambda *a, **k: ("", None)),
                           ("_running", lambda n: self.running),
                           ("_waiting_refusal", lambda *a, **k: None),
                           ("_ensure_running", lambda *a, **k: dict(self.start)),
                           ("_give_directive", lambda *a, **k: dict(self.directive)),
                           ("_project_for_session", lambda *a, **k: self.projects["p"]),
                           ("_main_model_effort", lambda *a, **k: ("", "")),
                           ("_notify", lambda cfg, text, *a: self.notes.append(text) or True)):
            m = mock.patch.object(ws, name, fake)
            m.start()
            self.addCleanup(m.stop)

    def respawn(self):
        return ws._apply(sw.Action("respawn", "p", "handover grace expired"), self.cfg, self.projects)

    def pending(self):
        return sw.load_state(self.cfg.sid).get("ho_pending") or {}

    def test_session_gone_after_failed_directive_is_requeued(self):
        self.assertFalse(self.respawn()["ok"])
        self.assertEqual(self.pending(), {"p": 0.0})
        acts, after = sw.plan_tick([], self.projects, sw.load_state(self.cfg.sid), self.cfg, 1000.0, [], [])
        self.assertEqual(after.get("respawn_fail"), {"p": 1}, "sayaç tick'te kaybolmaz")
        self.assertIn(("respawn", "p"), [(a.kind, a.name) for a in acts])

    def test_failed_start_is_requeued(self):
        self.start = {"ok": False, "code": "start_not_visible", "error": "x"}
        self.respawn()
        self.assertEqual(self.pending(), {"p": 0.0})

    def test_running_session_is_not_requeued_so_it_is_not_killed_again(self):
        self.running = SimpleNamespace(name="p", pid=1, cli="claude")
        with mock.patch.object(ws, "_act", lambda *a, **k: {"ok": True}):
            self.respawn()
        self.assertEqual(self.pending(), {})
        self.assertEqual(len(self.notes), 1, "yönergesiz açık kalan yeni oturum sahibe bildirilir")

    def test_one_notification_after_repeated_failures_and_backoff_is_not_counted(self):
        for _ in range(2):
            self.respawn()
        self.start = {"ok": False, "code": "start_backoff", "error": "start backoff"}
        for _ in range(5):
            self.respawn()
        self.assertEqual(self.notes, [])
        self.assertEqual(self.pending(), {"p": 0.0})
        self.start = {"ok": True, "started": True}
        for _ in range(4):
            self.respawn()
        self.assertEqual(len(self.notes), 1)

    def test_success_resets_the_count(self):
        for _ in range(2):
            self.respawn()
        self.directive = {"ok": True}
        self.respawn()
        self.directive = dict(SEND_FAILED)
        for _ in range(2):
            self.respawn()
        self.assertEqual(self.notes, [])


if __name__ == "__main__":
    unittest.main()
