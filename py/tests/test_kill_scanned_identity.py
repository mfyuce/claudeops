"""C7: taramadaki `create_time` öldürmeye taşınır; `close --keep-terminal` katlanmış arka plan sürecini de kapatır.
Hepsi sahte: gerçek süreç/tmux yok."""
import os
import sys
import types
import unittest
from unittest import mock

import psutil

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import discovery, kill, stuck, tmux_backend  # noqa: E402
from claudeops.commands import close, kill as kill_cmd, rc, web  # noqa: E402
from claudeops.session import Session  # noqa: E402

FRONT, BG, SHELL = 1234, 1300, 1200
WRAPPER = ["bash", "-c", "cd /x && claude; exec bash"]


class _World:
    """pid -> create_time; sinyaller `sent`e düşer."""

    def __init__(self, cts):
        self.cts, self.sent = cts, []

    def process(self, pid):
        if pid not in self.cts:
            raise psutil.NoSuchProcess(pid)
        w = self

        class P:
            def __init__(self):
                self.pid = pid

            def create_time(self):
                return w.cts[pid]

            def name(self):
                return "bash"

            def cmdline(self):
                return WRAPPER

            def parent(self):
                return w.process(SHELL) if pid == FRONT and SHELL in w.cts else None

            def send_signal(self, _sig):
                w.sent.append(("term", pid))

            def wait(self, timeout=None):
                return 0

            def kill(self):
                w.sent.append(("kill", pid))
        return P()


class ScannedIdentityTests(unittest.TestCase):
    def _run(self, call, cts, bg=None, tmux=False):
        w = _World(cts)
        cleaned = []
        with mock.patch.object(kill.psutil, "Process", w.process), \
                mock.patch.object(discovery, "find_sessions",
                                  lambda measure_cpu=True: [Session(name="a", pid=FRONT, bg_pid=bg)]), \
                mock.patch.object(kill, "diag_log"), \
                mock.patch.object(tmux_backend, "is_tmux_backed", lambda pid: tmux), \
                mock.patch.object(tmux_backend, "find_outer_bash_pids", lambda name: []), \
                mock.patch.object(tmux_backend, "tmux_kill_session", cleaned.append):
            return call(), w.sent, cleaned

    def test_reused_pid_and_its_parent_are_untouched(self):
        for tmux in (False, True):
            res, sent, cleaned = self._run(
                lambda: kill.kill_session_and_parent(FRONT, grace=0.1, name="a", create_time=1.0),
                {FRONT: 2.0, SHELL: 0.5}, tmux=tmux)
            self.assertEqual((res, sent, cleaned), ("already_dead", [], []))

    def test_same_process_is_closed_with_its_window(self):
        res, sent, _ = self._run(
            lambda: kill.kill_session_and_parent(FRONT, grace=0.1, name="a", create_time=1.0), {FRONT: 1.0, SHELL: 0.5})
        self.assertEqual((res, sent), ("clean", [("term", FRONT), ("kill", SHELL)]))

    def test_keep_terminal_closes_background_but_not_the_shell(self):
        res, sent, _ = self._run(lambda: close._kill_with_parent(FRONT, 0.1, True, name="a", create_time=1.0),
                                 {FRONT: 1.0, BG: 1.5, SHELL: 0.5}, bg=BG)
        self.assertEqual((res, sent), ("clean", [("term", FRONT), ("term", BG)]))

    def test_keep_terminal_skips_reused_pid(self):
        res, sent, _ = self._run(lambda: close._kill_with_parent(FRONT, 0.1, True, name="a", create_time=1.0), {FRONT: 2.0})
        self.assertEqual((res, sent), ("already_dead", []))


class CallersPassIdentityTests(unittest.TestCase):
    S = Session(name="aa", pid=FRONT, cwd="/", create_time=7.5)

    def test_kill_command(self):
        with mock.patch.object(kill_cmd, "find_by_name", return_value=[self.S]), mock.patch("builtins.print"), \
                mock.patch.object(kill_cmd, "kill_session_and_parent", return_value="clean") as kp:
            kill_cmd.run(types.SimpleNamespace(names=["aa"], dry_run=False, force=True, grace=0.0, port=1))
        self.assertEqual(kp.call_args.kwargs["create_time"], 7.5)

    def test_panel_stop(self):
        import contextlib
        with mock.patch.object(web, "_find_running_for_action", return_value=("exact", [self.S])), \
                mock.patch.object(web, "_recheck_targets", return_value=[self.S]), \
                mock.patch.object(web, "guard_lock", lambda timeout: contextlib.nullcontext()), \
                mock.patch.object(web, "diag_log"), mock.patch.object(web.web_agents, "parent_closed"), \
                mock.patch.object(web, "kill_session_and_parent", return_value="clean") as kp:
            self.assertTrue(web._stop("aa")["ok"])
        self.assertEqual(kp.call_args.kwargs["create_time"], 7.5)

    def test_unknown_identity_is_none(self):
        self.assertIsNone(kill.scanned_at(types.SimpleNamespace(pid=1)))
        for mod in (rc, close, stuck):
            self.assertIs(mod.scanned_at, kill.scanned_at)


class ScanFillsIdentityTests(unittest.TestCase):
    def test_own_process(self):
        self.assertEqual(discovery._create_time(os.getpid()), psutil.Process(os.getpid()).create_time())

    def test_vanished_process(self):
        with mock.patch.object(discovery.psutil, "Process", side_effect=psutil.NoSuchProcess(5)):
            self.assertIsNone(discovery._create_time(5))


if __name__ == "__main__":
    unittest.main()
