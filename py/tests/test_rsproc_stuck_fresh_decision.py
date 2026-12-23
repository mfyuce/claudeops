"""rsproc C3: `stuck --recover` her oturumu `guard_lock` altında, taze tarama ve taze kararla kurtarır; bayat karar ya da
bayat pid ile öldürmez. Süreç/tmux/kilit dosyası YOK: hepsi taklit."""
import contextlib
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from claudeops.commands import stuck as cmd  # noqa: E402
from claudeops.session import Session  # noqa: E402
from claudeops.stuck import StuckInfo  # noqa: E402


class FreshDecision(unittest.TestCase):
    def run_cmd(self, later, still_stuck=True, dry_run=False, lock_error=None, opened=True):
        """İlk taramada `aa` (pid 1) takılı; `later` kilit altındaki taramanın sonucu. Dönen: (kod, kurtarılan pid'ler)."""
        first = [Session(name="aa", pid=1)]
        scans = [first, later]
        self.locked = False
        self.locks = 0
        recovered, locked_at_kill = [], []

        @contextlib.contextmanager
        def lock(timeout):
            if lock_error:
                raise lock_error
            self.locks += 1
            self.locked = True
            yield
            self.locked = False

        def find_stuck(sessions):
            if sessions is first or still_stuck:
                return [StuckInfo(s, "user", f"sid{s.pid}") for s in sessions]
            return []

        def recover(info, **kw):
            recovered.append(info.session)
            locked_at_kill.append(self.locked)
            return "dry-run" if dry_run else "recovered (new)"
        self.waited = []

        def wait_opened(names, timeout):
            self.assertFalse(self.locked)       # beklerken guard/panel engellenmez
            self.waited.append(list(names))
            return set(names) if opened else set()
        args = types.SimpleNamespace(recover=True, dry_run=dry_run, display=":0", grace=1.0, no_cpu=False, base=None)
        with mock.patch.object(cmd, "find_sessions", side_effect=lambda measure_cpu: scans.pop(0)), \
                mock.patch.object(cmd, "find_stuck", side_effect=find_stuck), \
                mock.patch.object(cmd, "guard_lock", lock, create=True), \
                mock.patch.object(cmd, "recover_stuck", side_effect=recover), \
                mock.patch.object(cmd, "_wait_opened", wait_opened), mock.patch("builtins.print"):
            code = cmd.run(args)
        self.assertEqual(locked_at_kill, [not dry_run] * len(recovered))
        return code, recovered

    def test_still_stuck_session_is_recovered_with_the_fresh_record(self):
        fresh = Session(name="aa", pid=1, model="yeni")
        code, recovered = self.run_cmd([fresh, Session(name="bb", pid=2)])
        self.assertEqual(code, 0)
        self.assertEqual(len(recovered), 1)
        self.assertIs(recovered[0], fresh)

    def test_recovery_that_does_not_open_is_an_error(self):
        code, recovered = self.run_cmd([Session(name="aa", pid=1)], opened=False)
        self.assertEqual((code, len(recovered), self.waited), (1, 1, [["aa"]]))

    def test_nothing_reopened_waits_for_nothing(self):
        self.run_cmd([])
        self.assertEqual(self.waited, [])
        self.run_cmd([], dry_run=True)
        self.assertEqual(self.waited, [])

    def test_session_that_answered_meanwhile_is_left_alone(self):
        self.assertEqual(self.run_cmd([Session(name="aa", pid=1)], still_stuck=False), (1, []))

    def test_gone_reopened_or_duplicated_session_is_left_alone(self):
        for later in ([], [Session(name="aa", pid=9)], [Session(name="ab", pid=1)],
                      [Session(name="aa", pid=1), Session(name="aa", pid=9)]):
            with self.subTest(later=later):
                self.assertEqual(self.run_cmd(later), (1, []))

    def test_busy_guard_lock_kills_nothing(self):
        self.assertEqual(self.run_cmd([Session(name="aa", pid=1)], lock_error=TimeoutError("guard.lock")), (1, []))

    def test_dry_run_takes_no_lock(self):
        code, recovered = self.run_cmd([], dry_run=True)
        self.assertEqual((code, [s.pid for s in recovered], self.locks), (0, [1], 0))


if __name__ == "__main__":
    unittest.main()
