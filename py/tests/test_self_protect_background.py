"""C8: komut katlanmış arka plan sürecinin (`bg_pid`) altından çalışıyorsa oturum yine "kendisi" sayılır, öldürülmez."""
import contextlib
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import handover  # noqa: E402
from claudeops.commands import rc  # noqa: E402
from claudeops.roster import RosterEntry  # noqa: E402
from claudeops.session import Session  # noqa: E402

FRONT, BG = 101, 202


class SelfProtectTests(unittest.TestCase):
    def run_rc(self, ancestors, sessions=None, dry_run=False):
        """Dönen: (hata sayısı, öldürülen pid'ler, açma sayısı); yazılanlar `self.out`ta."""
        args = types.SimpleNamespace(
            names=["aa"], fresh=False, kill_first=True, model="m", permission_mode=None, effort=None, prompt=None,
            one_by_one=False, proc_wait=0.0, grace=0.0, kill_settle=0.0, dry_run=dry_run, display=":0", force=False)
        with mock.patch.object(rc, "guard_lock", lambda timeout: contextlib.nullcontext()), \
                mock.patch.object(rc, "read_models", return_value={}), \
                mock.patch.object(rc, "roster_by_name", return_value={"aa": RosterEntry(name="aa", cwd="/", model="m", cli="claude")}), \
                mock.patch.object(rc, "find_sessions", return_value=sessions or [Session(name="aa", pid=FRONT, bg_pid=BG)]), \
                mock.patch.object(rc, "ancestor_pids", return_value=ancestors), \
                mock.patch.object(rc, "spawn_session", return_value="new") as sp, \
                mock.patch.object(rc, "kill_session_and_parent", return_value="clean") as kp, \
                mock.patch.object(rc, "repo_baseline_set"), mock.patch("builtins.print") as pr:
            code = rc.run(args)
        self.out = "\n".join(str(c.args[0]) for c in pr.call_args_list if c.args)
        return code, [c.args[0] for c in kp.call_args_list], sp.call_count

    def rc_kills(self, ancestors):
        return len(self.run_rc(ancestors)[1])

    def test_rc_on_its_own_session_opens_no_second_one(self):
        for dry_run in (False, True):
            for ancestors in ({FRONT}, {BG}):
                with self.subTest(dry_run=dry_run, ancestors=ancestors):
                    self.assertEqual(self.run_rc(ancestors, dry_run=dry_run), (0, [], 0))
                    self.assertIn("self: aa", self.out)
                    self.assertNotIn("zaten çalışmıyor", self.out)

    def test_same_named_sibling_of_the_own_session_is_left_alone(self):
        sessions = [Session(name="aa", pid=FRONT), Session(name="aa", pid=303)]
        self.assertEqual(self.run_rc({FRONT}, sessions), (0, [], 0))

    def test_rc_from_the_background_process_does_not_kill_itself(self):
        self.assertEqual(self.rc_kills({BG}), 0)

    def test_rc_from_the_front_process_does_not_kill_itself(self):
        self.assertEqual(self.rc_kills({FRONT}), 0)

    def test_rc_from_elsewhere_kills(self):
        self.assertEqual(self.rc_kills({7}), 1)

    def test_runs_inside(self):
        s = Session(name="aa", pid=FRONT, bg_pid=BG)
        self.assertTrue(handover.runs_inside(s, {BG}))
        self.assertFalse(handover.runs_inside(s, {7}))
        self.assertFalse(handover.runs_inside(types.SimpleNamespace(pid=FRONT), {7}))


if __name__ == "__main__":
    unittest.main()
