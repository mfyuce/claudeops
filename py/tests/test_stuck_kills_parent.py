"""PROC-02: recover_stuck yalnız pid değil kill_session_and_parent ile öldürür (hepsi sahte; süreç YOK)."""
import os
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import stuck  # noqa: E402


class RecoverStuckTest(unittest.TestCase):
    def test_uses_parent_aware_kill(self):
        s = SimpleNamespace(name="vc1", pid=4242, cwd="/tmp", model="m", permission_mode="auto",
                            effort="high", cli="claude", sid="abc")
        info = SimpleNamespace(session=s, sid="abc")     # claude'da kimlik kararın kendisinden (TBD#427)
        with mock.patch.object(stuck, "kill_session_and_parent", return_value="killed") as kp, \
                mock.patch.object(stuck, "_ids_held_by_others", return_value=frozenset()), \
                mock.patch.object(stuck, "kill_session") as ks, \
                mock.patch.object(stuck, "spawn_session", return_value="tmux"), \
                mock.patch.object(stuck, "get_provider", return_value=SimpleNamespace(
                    wants_stuck_recovery=lambda: True, permission_modes=lambda: ["auto"])):
            out = stuck.recover_stuck(info, display=":0")
        kp.assert_called_once()
        self.assertEqual(kp.call_args.args[0], 4242)
        self.assertEqual(kp.call_args.kwargs.get("name"), "vc1")
        ks.assert_not_called()
        self.assertTrue(out.startswith("recovered"))

    def test_unknown_permission_uses_provider_default(self):
        # PROC-04 artığı: kip okunamadıysa sabit "auto" DEĞİL, sağlayıcının ilk kipi (ucli: salt okunur)
        from claudeops.providers import get_provider
        for cli in ("claude", "ucli", "copilot"):     # agy/codex: kurtarma kapalı (TBD#441)
            s = SimpleNamespace(name="vc1", pid=4242, cwd="/tmp", model="m", permission_mode=None,
                                effort="high", cli=cli, sid="abc")
            with mock.patch.object(stuck, "kill_session_and_parent", return_value="killed"), \
                    mock.patch("claudeops.ucli_cost.release"), \
                    mock.patch.object(stuck, "_ids_held_by_others", return_value=frozenset()), \
                    mock.patch.object(stuck, "spawn_session", return_value="tmux") as sp:
                stuck.recover_stuck(SimpleNamespace(session=s, sid="abc"), display=":0")
            self.assertEqual(sp.call_args.kwargs["permission_mode"], get_provider(cli).permission_modes()[0], cli)
        self.assertNotEqual(get_provider("ucli").permission_modes()[0], "auto")

    def test_box_opened_after_detection_is_not_killed(self):
        # toplu `cops stuck`: taramadan sonra açılan onay/soru kutusu öldürmeden hemen önce yeniden denetlenir
        s = SimpleNamespace(name="vc1", pid=4242, cwd="/tmp", model="m", permission_mode="auto",
                            effort="high", cli="claude", sid="abc")
        with mock.patch.object(stuck, "kill_session_and_parent") as kp, \
                mock.patch.object(stuck, "_ids_held_by_others", return_value=frozenset()), \
                mock.patch.object(stuck, "spawn_session") as sp, \
                mock.patch.object(stuck.owner_dialog, "session_waiting_for", return_value="permission prompt") as w:
            out = stuck.recover_stuck(SimpleNamespace(session=s, sid="abc"), display=":0")
        self.assertTrue(out.startswith("skipped"), out)
        self.assertEqual(w.call_args.args[1], 4242)
        kp.assert_not_called()
        sp.assert_not_called()

    def test_dry_run_kills_nothing(self):
        s = SimpleNamespace(name="vc1", pid=1, cwd="/tmp", model="m", permission_mode="auto", effort="high",
                            cli="claude", sid="abc")
        with mock.patch.object(stuck, "kill_session_and_parent") as kp, \
                mock.patch.object(stuck, "_ids_held_by_others", return_value=frozenset()), \
                mock.patch.object(stuck, "spawn_session", return_value="[dry-run]"), \
                mock.patch.object(stuck.owner_dialog, "session_waiting_for", return_value=""):
            out = stuck.recover_stuck(SimpleNamespace(session=s, sid="abc"), display=":0", dry_run=True)
        self.assertEqual(out, "dry-run")
        kp.assert_not_called()

    def test_recovery_uses_live_model_and_effort_not_spawn_argv(self):
        s = SimpleNamespace(name="vc1", pid=4242, cwd="/tmp", model="sonnet-spawn", permission_mode="auto",
                            effort="low", cli="claude", sid="abc")
        with mock.patch.object(stuck, "kill_session_and_parent", return_value="killed"), \
                mock.patch.object(stuck, "_ids_held_by_others", return_value=frozenset()), \
                mock.patch.object(stuck, "spawn_session", return_value="tmux") as sp, \
                mock.patch.object(stuck, "live_or_spawn_model", return_value="fable-live") as lm, \
                mock.patch.object(stuck, "live_or_spawn_effort", return_value="high-live") as le:
            stuck.recover_stuck(SimpleNamespace(session=s, sid="abc"), display=":0")
        self.assertEqual(sp.call_args.kwargs["model"], "fable-live")
        self.assertEqual(sp.call_args.kwargs["effort"], "high-live")
        self.assertEqual(lm.call_args.args[:4], ("claude", "/tmp", "abc", "sonnet-spawn"))
        self.assertEqual(le.call_args.args[:4], ("claude", "/tmp", "abc", "low"))


class NarrowPaneBusyTest(unittest.TestCase):
    """Dar sütunda claude alt satırı kesilir (34 sütunda "esc to inte…", 2.1.339): oturum boşta sayılmaz."""

    def test_cut_interrupt_hint_still_reads_busy(self):
        pattern = stuck.get_provider("claude").busy_status_pattern()
        for tail in ("esc to interrupt", "esc to inte\u2026", "esc t\u2026", "e\u2026"):
            line = "  \u23f5\u23f5 auto mode on \u00b7 " + tail
            with mock.patch("claudeops.turns.tmux_capture", return_value=line):
                self.assertTrue(stuck.is_busy_now("a", pattern), tail)

    def test_other_cut_footers_stay_idle(self):
        pattern = stuck.get_provider("claude").busy_status_pattern()
        for line in ("  \u23f5\u23f5 auto mode on (shift+tab to cy\u2026", "  \u23f5\u23f5 auto mode on \u00b7 1 she\u2026",
                     "  \u23f5\u23f5 auto mode on \u00b7 extra\u2026"):
            with mock.patch("claudeops.turns.tmux_capture", return_value=line):
                self.assertFalse(stuck.is_busy_now("a", pattern), line)

if __name__ == "__main__":
    unittest.main()
