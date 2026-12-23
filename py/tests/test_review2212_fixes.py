"""22 Ara opus incelemesi düzeltmeleri: kill parent bash (-c), tmux copy-mode alıntısı, web_hosts dedup kimlik anahtarı."""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import kill, tmux_backend, authz  # noqa: E402
from claudeops.commands import web_hosts  # noqa: E402


class _Bash:
    def __init__(self, cmdline):
        self.pid, self.killed, self._c = 4242, False, cmdline

    def name(self):
        return "bash"

    def cmdline(self):
        return self._c

    def create_time(self):
        return 9.0

    def kill(self):
        self.killed = True


class _Child:
    def __init__(self, parent):
        self._p = parent

    def parent(self):
        return self._p

    def create_time(self):
        return 1.0


class KillParentTests(unittest.TestCase):
    def _run(self, cmdline):
        parent = _Bash(cmdline)

        def proc(pid):
            return parent if pid == 4242 else _Child(parent)

        with mock.patch.object(kill.psutil, "Process", proc), mock.patch.object(kill, "kill_session", lambda *a, **k: "clean"), \
                mock.patch.object(tmux_backend, "is_tmux_backed", lambda pid: False):
            kill.kill_session_and_parent(1234, grace=0.1)
        return parent.killed

    def test_spawn_wrapper_bash_c_is_killed(self):
        self.assertTrue(self._run(["bash", "-c", "cd /x && claude; exec bash"]))

    def test_interactive_bash_is_not_killed(self):
        self.assertFalse(self._run(["-bash"]))
        self.assertFalse(self._run(["bash"]))

    def test_current_window_tail_is_killed(self):
        from claudeops.spawn import WINDOW_TAIL
        self.assertTrue(self._run(["bash", "-c", "cd '/x y' && FOO=1 claude --model m" + WINDOW_TAIL]))

    def test_someone_elses_bash_c_is_not_killed(self):
        for argv in (["bash", "-c", "claude"], ["bash", "-c", "cd /x && claude"], ["bash", "-lc", "cd /x && claude; exec bash"],
                     ["bash", "-c", "claude; exec bash"], ["bash", "-c"], ["bash", "-c", "cd /x && claude; exec bash", "ek"],
                     ["bash", "/x/run.sh", "-c"], ["sh", "-c", "cd /x && claude; exec bash"], []):
            self.assertFalse(self._run(argv), argv)


class CopyModeQuoteTests(unittest.TestCase):
    def test_target_with_semicolon_is_quoted(self):
        seen = {}

        def run(argv, **k):
            seen["argv"] = argv
            return mock.Mock(returncode=0)

        with mock.patch.object(tmux_backend.subprocess, "run", run):
            tmux_backend._leave_copy_mode("a b;run-shell x")
        self.assertIn("'a b;run-shell x'", seen["argv"][-1])


class DedupKeyTests(unittest.TestCase):
    def tearDown(self):
        authz.reset()

    def test_key_differs_per_principal_when_signing(self):
        self.assertEqual(web_hosts._dedup_key("http://h/x"), "http://h/x")      # imzasız: eski davranış
        with mock.patch.object(authz, "has_outbound_signer", lambda: True):
            with mock.patch.object(authz, "current_principal", lambda: authz.Principal(uid="a")):
                ka = web_hosts._dedup_key("http://h/x")
            with mock.patch.object(authz, "current_principal", lambda: authz.Principal(uid="b")):
                kb = web_hosts._dedup_key("http://h/x")
        self.assertNotEqual(ka, kb)


class TermInputLimitTests(unittest.TestCase):
    def test_oversized_text_refused_before_any_tmux_call(self):
        from claudeops.commands import web
        with mock.patch.object(web, "_term_resolve", side_effect=AssertionError("cozumlenmemeli")):
            r = web._term_input("x", "a" * (web.MAX_TERM_INPUT_CHARS + 1))
        self.assertFalse(r["ok"])
        self.assertEqual(r["code"], "too_long")


if __name__ == "__main__":
    unittest.main()
