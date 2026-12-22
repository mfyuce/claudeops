"""rsstew incelemesi 22 Ara 2026, Parça 3 (web_steward.py 6300-son) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import json
import os
import sys
import threading
import time
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from test_steward_remote import HOST, _row  # noqa: E402
from test_steward_remote_destructive import _Destructive, _facts  # noqa: E402
from claudeops import settings, statedocs, steward as sw, steward_jobs as sj, store  # noqa: E402
from claudeops.commands import mcp_steward, steward as cli, web_steward as ws  # noqa: E402


class _Local(_Tmp):
    """Yerel proje `ncs`, act kipi. `_act` çağrıları `self.acts`, telefon bildirimleri `self.notes`; proje klasörü `self.cwd`."""

    def setUp(self):
        super().setUp()
        ws._reset_contexts()
        self.addCleanup(ws._reset_contexts)
        self.acts, self.notes, self.fleet = [], [], {}
        self.cwd = os.path.join(self.dir.name, "ncs")
        os.makedirs(self.cwd)
        settings.save_settings({"steward": {"enabled": "on", "mode": "act"}})
        sw.upsert_project("ncs", phase="planned", kind="article", goal="ESKI AMAC")
        for p in (mock.patch.object(ws, "_act", self._act),
                  mock.patch.object(ws, "_scan", lambda: []),
                  mock.patch.object(ws, "find_sessions", lambda **k: []),
                  mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: self.cwd if n == "ncs" else "")),
                  mock.patch.object(ws, "notify_phone", lambda text, **k: self.notes.append(text) or True)):
            p.start()
            self.addCleanup(p.stop)

    def _act(self, what, *a, **k):
        self.acts.append((what,) + a)
        return self.fleet if what == "fleet_status" else {"ok": True}

    def doc(self, name, text=None, mode="w"):
        path = os.path.join(self.cwd, name)
        if text is not None:
            with open(path, mode, **({} if "b" in mode else {"encoding": "utf-8"})) as f:
                f.write(text)
        with open(path, "rb") as f:
            return f.read().decode("utf-8", "surrogateescape")


class HumanStopAfterHandoverTest(_Local):
    """P3-01: devir gittikten sonraki kayıt hatası düz öldürmeye (None) düşmez."""

    def test_record_failure_is_handover_failed_not_none(self):
        for err in (sw.LockTimeout("x"), OSError(28, "ENOSPC")):
            self.acts.clear()
            with mock.patch.object(sw, "save_state", side_effect=err):
                r = ws.human_stop_with_ho("ncs")
            self.assertEqual([a[0] for a in self.acts], ["handover"])
            self.assertIsNotNone(r)
            self.assertEqual((r["ok"], r["code"], r["suggest"]), (False, "handover_failed", "force"))
        r = ws.human_stop_with_ho("ncs")                   # yeniden deneme: devir yeniden istenir, iz yazılır
        self.assertTrue(r["ok"], r)
        self.assertEqual(sw.load_state()["ho_close"], {"ncs": "ncs"})

    def test_one_failed_write_is_retried(self):
        real, n = sw.save_state, []

        def flaky(*a, **k):
            n.append(1)
            if len(n) == 1:
                raise sw.LockTimeout("x")
            return real(*a, **k)
        with mock.patch.object(sw, "save_state", flaky):
            self.assertTrue(ws.human_stop_with_ho("ncs")["ok"])
        self.assertIn("ncs", sw.load_state()["ho_pending"])

    def test_error_inside_http_stop_is_not_none(self):
        with mock.patch.object(ws, "_local_handover", side_effect=RuntimeError("boom")):
            self.assertEqual(ws.human_stop_with_ho("ncs")["code"], "handover_failed")


if __name__ == "__main__":
    unittest.main()
