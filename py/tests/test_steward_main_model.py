"""Sahip kuralı 5 Ara 2026 ("işe göre model ve effort"; 18 Kas "her zaman sonnet" kuralının yerine): değnekçinin açtığı
claude ana oturumu KAYITLI model/effort'la açılır; yalnız boş alan Ayarlar varsayılanı + medium ile doldurulur."""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import settings, steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402
from claudeops.providers import get_provider  # noqa: E402
from test_steward_remote_actions import HOST, _Actions, _row, setUpModule, tearDownModule  # noqa: E402,F401

S = "claude-sonnet-5-5"
OPUS, SONNET = "claude-opus-5-5", "claude-sonnet-5-5"


class MainSessionModel(unittest.TestCase):
    def test_registered_model_and_effort_are_kept(self):
        self.assertEqual(sw.main_session_model_effort("claude-opus-5-5", "high", "claude", S), ("claude-opus-5-5", "high"))
        self.assertEqual(sw.main_session_model_effort("claude-opus-5-5", "high", "", S), ("claude-opus-5-5", "high"))

    def test_only_blank_fields_are_filled(self):
        self.assertEqual(sw.main_session_model_effort("claude-opus-5-5", "", "claude", S), ("claude-opus-5-5", "medium"))
        self.assertEqual(sw.main_session_model_effort("", "high", "claude", S), (S, "high"))
        self.assertEqual(sw.main_session_model_effort("", "", "claude", S), (S, "medium"))

    def test_non_claude_cli_untouched(self):
        self.assertEqual(sw.main_session_model_effort("gemini-3-pro-high", "high", "agy", S), ("gemini-3-pro-high", "high"))
        self.assertEqual(sw.main_session_model_effort("", "", "codex", S), ("", ""))

    def test_remote_unknown_cli_only_claude_models(self):
        self.assertEqual(sw.main_session_model_effort("claude-fable-5-1", "", "", S), ("claude-fable-5-1", "medium"))
        self.assertEqual(sw.main_session_model_effort("glm-5.3", "high", "", S), ("glm-5.3", "high"))
        self.assertEqual(sw.main_session_model_effort("", "", "", S), ("", ""))

    def test_non_claude_model_on_claude_cli_untouched(self):
        self.assertEqual(sw.main_session_model_effort("glm-5.3", "high", "claude", S), ("glm-5.3", "high"))

    def test_no_sonnet_known_is_noop(self):
        self.assertEqual(sw.main_session_model_effort("claude-fable-5-1", "high", "claude", ""), ("claude-fable-5-1", "high"))


class MainModelFromSettings(unittest.TestCase):
    """Sahip kararı 28 Kas 2026 19:2x (KALICI, "artık varsayılan sonnet medium"; 00:3x Opus kararının yerine): değnekçinin
    açtığı claude ana oturumu Ayarlar'daki `default_model.claude` (geçerliyse), boşsa Sonnet 5.5; effort `medium`."""
    CHOICES = ["claude-fable-5-1", "claude-haiku-5-5", "claude-opus-5", "claude-opus-5-5", "claude-sonnet-5-5"]

    def setUp(self):
        import tempfile
        from unittest import mock
        from claudeops import settings
        from claudeops.commands import web_steward as ws
        from claudeops.providers import get_provider
        self.settings, self.ws = settings, ws
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        prov = type(get_provider("claude"))
        for p in (mock.patch.object(settings, "SETTINGS_JSON", os.path.join(d.name, "settings.json")),
                  mock.patch.object(prov, "model_choices", lambda _s: list(self.CHOICES)),
                  mock.patch.object(ws, "_project_cli", lambda name: "claude"),
                  mock.patch.object(sw, "log_event", lambda *a, **k: None)):
            p.start()
            self.addCleanup(p.stop)

    def _main(self, **proj):
        return self.ws._main_model_effort(sw.Project(name="p", phase="planned", **proj), sw.Config(), "p")

    def test_empty_setting_gives_sonnet_medium(self):
        self.assertEqual(self._main(), ("claude-sonnet-5-5", "medium"))

    def test_registered_record_wins_over_setting(self):
        self.settings.save_settings({"default_model": {"claude": "claude-sonnet-5-5"}})
        self.assertEqual(self._main(model="claude-opus-5-5", effort="medium"), ("claude-opus-5-5", "medium"))
        self.assertEqual(self._main(model="claude-fable-5-1", effort="high"), ("claude-fable-5-1", "high"))

    def test_setting_fills_blank_model(self):
        self.settings.save_settings({"default_model": {"claude": "claude-opus-5-5"}})
        self.assertEqual(self._main(), ("claude-opus-5-5", "medium"))
        self.assertEqual(self._main(effort="high"), ("claude-opus-5-5", "high"))

    def test_invalid_setting_falls_back_to_sonnet(self):
        self.settings.save_settings({"default_model": {"claude": "claude-bogus-9"}})
        self.assertEqual(self._main(), ("claude-sonnet-5-5", "medium"))

    def test_no_sonnet_in_list_falls_back_to_provider_default(self):
        self.CHOICES = ["claude-haiku-5-5", "claude-opus-5-5"]
        got = self._main()
        self.assertIn(got[0], self.CHOICES)
        self.assertEqual(got[1], "medium")


class RemoteBlankModel(_Actions):
    """Uzak projede model boşsa da Ayarlar'daki claude varsayılanı gider (TBD#440 devamı, 28 Kas): boş model uzak
    `/api/start`ta host'un kendi roster modeline düşer. cli host'un durum satırından okunur."""
    def setUp(self):
        super().setUp()
        prov = type(get_provider("claude"))
        p = mock.patch.object(prov, "model_choices", lambda _s: ["claude-haiku-5-5", OPUS, SONNET])
        p.start()
        self.addCleanup(p.stop)
        self.act()

    def start_body(self, *rows, **proj):
        if proj:
            sw.upsert_project("oiso", **proj)
        self.fake.set(HOST, list(rows))
        r = ws.http_post("/api/steward/directive", {"name": "oiso", "text": "devam et"})
        starts = self.posts("/api/start")
        self.assertEqual(len(starts), 1, r)
        return starts[0][2]["model"], starts[0][2]["effort"]

    def stopped(self, **kw):
        return _row("oiso", **dict({"running": False, "model": "claude-sonnet-5"}, **kw))

    def test_blank_model_on_claude_row_sends_main_default(self):
        self.assertEqual(self.start_body(self.stopped()), (SONNET, "medium"))

    def test_blank_model_with_leftover_effort(self):
        self.assertEqual(self.start_body(self.stopped(), effort="high"), (SONNET, "high"))

    def test_settings_can_revert(self):
        settings.save_settings(dict(settings.load_settings(), default_model={"claude": OPUS}))
        self.assertEqual(self.start_body(self.stopped()), (OPUS, "medium"))

    def test_non_claude_cli_gets_no_claude_model(self):
        self.assertEqual(self.start_body(self.stopped(cli="ucli", model="glm-5.3")), ("", ""))

    def test_non_claude_cli_with_claude_record_is_untouched(self):
        self.assertEqual(self.start_body(self.stopped(cli="agy"), model=SONNET, effort="high"), (SONNET, "high"))

    def test_unknown_cli_keeps_old_behaviour(self):
        # proje adlı satır yok (yalnız kapanmış tarihli ad): cli bilinmiyor
        self.assertEqual(self.start_body(_row("oiso20261017", running=False)), ("", ""))

    def test_respawn_sends_main_default(self):
        self.fake.set(HOST, [self.stopped()])
        sent = []
        cfg = ws.steward_config()
        with mock.patch.object(ws, "_remote_stop_and_wait", lambda *a, **k: None), \
                mock.patch.object(ws, "_ensure_running_remote",
                                  lambda name, host, model, effort, *a, **k: sent.append((model, effort))
                                  or {"ok": False, "error": "stop here"}):
            ws._remote_respawn("oiso", HOST, sw.load_projects()["oiso"], cfg, ws._world(cfg.sid, cfg), None)
        self.assertEqual(sent, [(SONNET, "medium")])


if __name__ == "__main__":
    unittest.main()
