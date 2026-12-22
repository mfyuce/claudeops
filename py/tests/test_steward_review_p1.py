"""rsstew incelemesi 22 Ara 2026, Parça 1 (web_steward.py 1-3150) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import json
import os
import sys
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from test_steward_remote import HOST, _Remote, _row  # noqa: E402
from claudeops import settings, steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402
from claudeops.session import Session  # noqa: E402


class _Local(_Tmp):
    """Kayıtlı yerel proje `hcr`, sahte oturum listesi (`self.live`), gönderimler `self.sent`, eylemler `self.acts`."""

    def setUp(self):
        super().setUp()
        ws._reset_contexts()
        self.addCleanup(ws._reset_contexts)
        ws._SENT_UNMARKED.clear()
        self.addCleanup(ws._SENT_UNMARKED.clear)
        ws._DENIED_LOGGED.clear()
        ws._DID_DONE.clear()
        sw.save_projects({"hcr": sw.Project(name="hcr", phase="planned")})
        self.live, self.sent, self.acts = [], [], []
        for p in (mock.patch.object(ws, "_scan", lambda: list(self.live)),
                  mock.patch.object(ws, "_act", self._act),
                  mock.patch.object(ws, "_send", lambda n, c, m, **k: self.sent.append((n, m)) or True),
                  mock.patch.object(ws, "is_tmux_backed", lambda pid: True),
                  mock.patch.object(ws, "_proc_born", lambda pid: 0.0),
                  mock.patch.object(ws, "_live_ho_done", lambda s: False),
                  mock.patch.object(ws, "_dialog_refusal", lambda s, sid="default": None),
                  mock.patch.object(ws, "_session_waiting", lambda s: False),
                  mock.patch.object(ws, "_main_model_effort", lambda *a, **k: ("", "")),
                  mock.patch.object(ws, "_cwd_resolver", lambda: (lambda n: "")),
                  mock.patch.object(ws, "_notify", lambda *a, **k: False)):
            p.start()
            self.addCleanup(p.stop)

    def _act(self, name, *a, **k):
        self.acts.append((name, a, k))
        return {"ok": True}

    def run_session(self, *names):
        self.live[:] = [Session(name=n, pid=4000000 + i, cli="claude") for i, n in enumerate(names)]

    def events(self, name):
        return [e for e in sw.tail_log(200) if e["event"] == name]


class ManualNamesakeTest(_Local):
    """P1-02: sahibin PROJE ADIYLA açtığı oturuma beyin/motor dokunmaz."""

    def setUp(self):
        super().setUp()
        sw.save_state({"owned": {"hcr": "hcr20261110_1"}})
        settings.save_settings({"steward": {"enabled": "on", "mode": "act"}})

    def test_brain_actions_refused_on_owner_session(self):
        self.run_session("hcr")
        for fn, extra in ((ws.http_directive, {"text": "yeni özelliği yaz"}), (ws.http_handover, {}), (ws.http_stop, {}),
                          (ws.http_restart, {"text": "yeni özelliği yaz"})):
            res = fn(dict(name="hcr", actor="brain", **extra))
            self.assertEqual(res.get("code"), "manual_session_running", (fn.__name__, res))
        self.assertEqual(ws._target("hcr", "engine")["code"], "manual_session_running")
        self.assertEqual((self.sent, self.acts), ([], []))
        self.assertFalse(sw.load_state().get("ho_pending"))

    def test_human_and_own_session_unchanged(self):
        self.run_session("hcr")
        self.assertIsNone(ws._target("hcr", ""))                    # insan bugünkü gibi
        self.run_session("hcr20261110_1")
        self.assertIsNone(ws._target("hcr", "brain"))               # canlı adaş yok: ad projedir
        stale = ws._world("default")
        sw.save_state({"owned": {"hcr": "hcr"}})
        self.run_session("hcr")                                     # değnekçinin tick içinde az önce açtığı oturum
        self.assertIsNone(ws._target("hcr", "engine", world=stale))


if __name__ == "__main__":
    unittest.main()
