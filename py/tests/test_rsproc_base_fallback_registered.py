"""rsproc C1 (K-03'ün CLI kalanı): `rc --kill-first` ve `close` taban ad yedeği, kendi adıyla KAYITLI başka bir oturumu
öldürmez. Süreç/tmux YOK: tarama, öldürme ve açma taklit."""
import contextlib
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from claudeops.commands import close, rc  # noqa: E402
from claudeops.roster import RosterEntry  # noqa: E402
from claudeops.session import Session  # noqa: E402

LIVE = "cops20260914_1"


class RcBaseFallback(unittest.TestCase):
    def run_rc(self, name, live, instances=(), roster=("cops",)):
        args = types.SimpleNamespace(
            names=[name], fresh=False, kill_first=True, model="m", permission_mode=None, effort=None, prompt=None,
            one_by_one=False, proc_wait=0.0, grace=0.0, kill_settle=0.0, dry_run=False, display=":0", force=False)
        entries = {n: RosterEntry(name=n, cwd="/", model="m", cli="claude") for n in roster}
        sessions = [Session(name=n, pid=100 + i, cwd="/") for i, n in enumerate(live)]
        with mock.patch.object(rc, "guard_lock", lambda timeout: contextlib.nullcontext()), \
                mock.patch.object(rc, "read_models", return_value={}), \
                mock.patch.object(rc, "roster_by_name", return_value=entries), \
                mock.patch.object(rc, "find_sessions", return_value=sessions), \
                mock.patch.object(rc, "get_instance", side_effect=lambda n: {"cwd": "/"} if n in instances else None), \
                mock.patch.object(rc, "ancestor_pids", return_value=set()), \
                mock.patch.object(rc, "spawn_session", return_value="new") as sp, \
                mock.patch.object(rc, "kill_session_and_parent", return_value="clean") as kp, \
                mock.patch.object(rc, "mark_started"), mock.patch.object(rc, "repo_baseline_set"), \
                mock.patch("builtins.print"):
            code = rc.run(args)
        return code, [c.kwargs["name"] for c in kp.call_args_list], sp

    def test_registered_instance_is_not_killed_for_its_blueprint(self):
        code, killed, sp = self.run_rc("cops", [LIVE], instances=[LIVE])
        self.assertEqual(killed, [])
        self.assertEqual(code, 0)
        self.assertEqual(sp.call_args.kwargs["name"], "cops")

    def test_roster_entry_with_the_same_base_is_not_killed(self):
        _, killed, _ = self.run_rc("ysf", ["ysf2"], roster=("ysf", "ysf2"))
        self.assertEqual(killed, [])

    def test_unregistered_legacy_name_is_still_found(self):
        _, killed, _ = self.run_rc("hc", ["hc58"], roster=("hc",))
        self.assertEqual(killed, ["hc58"])

    def test_suffixed_input_still_reaches_the_base_session(self):
        _, killed, _ = self.run_rc("hc58", ["hc", "hc20260908"], instances=["hc20260908"], roster=("hc",))
        self.assertEqual(killed, ["hc"])


class CloseBaseFallback(unittest.TestCase):
    def run_close(self, name, live, instances=(), models=()):
        args = types.SimpleNamespace(names=[name], grace=0.0, keep_terminal=False, dry_run=False)
        sessions = [Session(name=n, pid=100 + i) for i, n in enumerate(live)]
        with mock.patch.object(close, "find_sessions", return_value=sessions), \
                mock.patch.object(close, "_models_names", return_value=set(models)), \
                mock.patch.object(close, "get_instance", side_effect=lambda n: {} if n in instances else None), \
                mock.patch.object(close, "comment_out_models", return_value="notfound"), \
                mock.patch.object(close, "_kill_with_parent", return_value="clean") as kp, \
                mock.patch("builtins.print"):
            close.run(args)
        return [c.kwargs["name"] for c in kp.call_args_list]

    def test_registered_instance_is_not_killed(self):
        self.assertEqual(self.run_close("cops57", [LIVE], instances=[LIVE]), [])

    def test_roster_entry_with_the_same_base_is_not_killed(self):
        self.assertEqual(self.run_close("ysf9", ["ysf2"], models=["ysf", "ysf2"]), [])

    def test_unregistered_legacy_name_is_still_found(self):
        self.assertEqual(self.run_close("hc", ["hc58"]), ["hc58"])

    def test_base_session_itself_is_still_found(self):
        self.assertEqual(self.run_close("hc58", ["hc"], models=["hc"]), ["hc"])


if __name__ == "__main__":
    unittest.main()
