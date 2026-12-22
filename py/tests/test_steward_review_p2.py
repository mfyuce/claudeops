"""rsstew incelemesi 22 Ara 2026, Parça 2 (web_steward.py 3150-6300) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import json
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import settings, steward as sw, steward_quota as sq  # noqa: E402
from claudeops.commands import steward as cli, web_steward as ws  # noqa: E402


class _Quota(_Tmp):
    """Kota belleği ve `quota.json` test başına ayrı; bildirimler `self.notes`."""

    def setUp(self):
        super().setUp()
        ws._reset_contexts()
        self.addCleanup(ws._reset_contexts)
        saved = dict(ws._QUOTA)
        self.addCleanup(lambda: (ws._QUOTA.clear(), ws._QUOTA.update(saved)))
        self.qf = os.path.join(self.dir.name, "quota.json")
        self.notes = []
        for p in (mock.patch.object(ws, "QUOTA_FILE", self.qf),
                  mock.patch.object(ws, "notify_phone", lambda text, **k: self.notes.append(text) or True)):
            p.start()
            self.addCleanup(p.stop)
        self.restart()

    def restart(self):
        """Servis yeniden başladı: bellek boş, dosya duruyor."""
        ws._QUOTA.clear()
        ws._QUOTA.update(at=0.0, busy=False, usage=None, decision=None, stopped=False, level=0, closed=[], closed_at=0.0,
                         ok_polls=0, idle_alarm_at=0.0)

    def saved_file(self, **kw):
        with open(self.qf, "w", encoding="utf-8") as f:
            json.dump(kw, f)

    def ok_polls(self, n=2):
        for _ in range(n):
            ws._quota_reopen_check(sq.Decision(action="ok"), sq.Usage(week_pct=10.0))


class QuotaReopenTest(_Quota):
    """P2-08: kota bekçisi sahibin kapalı tuttuğu değnekçiyi kendiliğinden açmaz."""

    def _closed_by_quota(self):
        settings.save_settings({"steward": {"enabled": "off"}, "steward_quota": {"mode": "manual"}})
        self.saved_file(decision={"action": "shutdown"}, closed=["default"], closed_at=1000.0)
        ws._quota_restore()

    def test_reopens_what_only_the_guard_closed(self):
        self._closed_by_quota()
        self.ok_polls()
        self.assertTrue(settings.steward_config().enabled)

    def test_human_off_after_the_guard_closed_wins(self):
        for off in (lambda: ws.http_enable({"enabled": False}),
                    lambda: cli.cmd_toggle(types.SimpleNamespace(action="off", all=False, steward="default")),
                    lambda: cli.cmd_toggle(types.SimpleNamespace(action="off", all=True, steward="default")),
                    lambda: ws.http_shutdown({})):
            sw.save_state({})
            self.restart()
            self._closed_by_quota()
            with mock.patch("builtins.print"):
                off()
            self.ok_polls()
            self.assertFalse(settings.steward_config().enabled)
            self.assertEqual(ws._QUOTA["closed"], [])

    def test_old_human_off_does_not_block_a_later_guard_close(self):
        ws.http_enable({"enabled": False})
        ws.http_enable({"enabled": True})
        ws._quota_stop("t")
        self.assertFalse(settings.steward_config().enabled)
        ws._QUOTA["closed_at"] = 1000.0
        self.ok_polls()
        self.assertTrue(settings.steward_config().enabled)

    def test_mode_off_forgets_the_stale_list(self):
        self._closed_by_quota()
        self.restart()
        settings.save_settings({"steward_quota": {"mode": "off"}})
        ws.quota_tick()
        with open(self.qf, encoding="utf-8") as f:
            self.assertEqual(json.load(f)["closed"], [])
        settings.save_settings({"steward_quota": {"mode": "manual"}})      # haftalar sonra kip yeniden açıldı
        self.restart()
        ws._quota_restore()
        self.ok_polls()
        self.assertFalse(settings.steward_config().enabled)
        self.assertEqual(ws._QUOTA["level"], 0)


if __name__ == "__main__":
    unittest.main()
