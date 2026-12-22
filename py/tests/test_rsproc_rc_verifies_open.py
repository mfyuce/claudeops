"""rsproc C6: `rc` açılışı süreçten doğrular; açılmayan oturum hata sayılır (çıkış kodu) ve "başlatıldı" kaydı yazılmaz.
Süreç/tmux YOK: tarama, açma ve saat taklit."""
import contextlib
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from claudeops.commands import rc  # noqa: E402
from claudeops.session import Session  # noqa: E402

REC = {"cwd": "/", "cli": "claude", "model": "m"}


class RcVerifiesOpen(unittest.TestCase):
    def run_rc(self, alive, names=("aa",), one_by_one=False, proc_wait=20.0):
        """`alive(ad, açılıştan geçen sn)` -> süreç görünür mü. Dönen: (hata, mark_started adları, taban yazılan cwd'ler)."""
        clock = [0.0]
        born = {}

        def spawn(**kw):
            born[kw["name"]] = clock[0]
            return "new"

        def scan(measure_cpu):
            return [Session(name=n, pid=1) for n, t in born.items() if alive(n, clock[0] - t)]

        def sleep(sec):
            clock[0] += sec
        args = types.SimpleNamespace(
            names=list(names), fresh=False, kill_first=False, model="m", permission_mode=None, effort=None, prompt=None,
            one_by_one=one_by_one, proc_wait=proc_wait, grace=0.0, kill_settle=0.0, dry_run=False, display=":0",
            force=False)
        fake_time = types.SimpleNamespace(monotonic=lambda: clock[0], sleep=sleep)
        with mock.patch.object(rc, "guard_lock", lambda timeout: contextlib.nullcontext()), \
                mock.patch.object(rc, "read_models", return_value={}), \
                mock.patch.object(rc, "roster_by_name", return_value={}), \
                mock.patch.object(rc, "get_instance", return_value=dict(REC)), \
                mock.patch.object(rc, "find_sessions", side_effect=scan), \
                mock.patch.object(rc, "find_by_name", side_effect=lambda n, measure_cpu: [
                    s for s in scan(False) if s.name == n], create=True), \
                mock.patch.object(rc, "time", fake_time), \
                mock.patch.object(rc, "spawn_session", side_effect=spawn), \
                mock.patch.object(rc, "mark_started") as ms, \
                mock.patch.object(rc, "repo_baseline_set") as base, mock.patch("builtins.print"):
            code = rc.run(args)
        self.elapsed = clock[0]
        return code, [c.args[0] for c in ms.call_args_list], base.call_count

    def test_session_that_never_appears_is_an_error_and_not_recorded(self):
        for one in (False, True):
            with self.subTest(one_by_one=one):
                self.assertEqual(self.run_rc(lambda n, t: False, one_by_one=one), (1, [], 0))

    def test_session_that_appears_and_dies_is_an_error(self):
        self.assertEqual(self.run_rc(lambda n, t: t < 3), (1, [], 0))

    def test_opened_session_is_recorded(self):
        self.assertEqual(self.run_rc(lambda n, t: t >= 2), (0, ["aa"], 1))

    def test_batch_waits_once_and_reports_each_name(self):
        self.assertEqual(self.run_rc(lambda n, t: n != "bb", names=("aa", "bb", "cc")), (1, ["aa", "cc"], 2))
        self.assertLessEqual(self.elapsed, 21)

    def test_short_wait_counts_a_live_process(self):
        self.assertEqual(self.run_rc(lambda n, t: True, proc_wait=2.0), (0, ["aa"], 1))

    def test_zero_wait_skips_the_check(self):
        self.assertEqual(self.run_rc(lambda n, t: False, proc_wait=0.0), (0, ["aa"], 1))
        self.assertEqual(self.elapsed, 0)


if __name__ == "__main__":
    unittest.main()
