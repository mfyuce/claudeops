"""rsproc C2: `rc --kill-first` ve takılma kurtarması yeniden açılamayacak oturumu ÖLDÜRMEZ; tek adın reddi toplu işi
yarıda kesmez. Süreç/tmux YOK: tarama, öldürme ve açma taklit."""
import contextlib
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from claudeops import preview, stuck  # noqa: E402
from claudeops.commands import rc, stuck as stuck_cmd  # noqa: E402
from claudeops.roster import RosterEntry  # noqa: E402
from claudeops.session import Session  # noqa: E402


class RcPreflight(unittest.TestCase):
    def run_rc(self, spawn, cwd="/", kill=None, dry_run=False):
        """`aa` ve `bb` çalışıyor; dönen: (hata sayısı, öldürülenler, gerçekten açılanlar)."""
        args = types.SimpleNamespace(
            names=["aa", "bb"], fresh=False, kill_first=True, model="m", permission_mode=None, effort=None, prompt=None,
            one_by_one=False, proc_wait=0.0, grace=0.0, kill_settle=0.0, dry_run=dry_run, display=":0", force=False)
        roster = {n: RosterEntry(name=n, cwd=cwd if n == "aa" else "/", model="m", cli="claude") for n in ("aa", "bb")}
        sessions = [Session(name="aa", pid=101), Session(name="bb", pid=102)]
        opened, killed = [], []

        def fake_spawn(**kw):
            if kw["dry_run"]:
                self.assertTrue(preview.active())
            spawn(kw)
            if not kw["dry_run"]:
                opened.append(kw["name"])
            return "new"

        def fake_kill(pid, grace, name, create_time=None):
            if kill:
                kill(name)
            killed.append(name)
            return "clean"

        with mock.patch.object(rc, "guard_lock", lambda timeout: contextlib.nullcontext()), \
                mock.patch.object(rc, "read_models", return_value={}), \
                mock.patch.object(rc, "roster_by_name", return_value=roster), \
                mock.patch.object(rc, "find_sessions", return_value=sessions), \
                mock.patch.object(rc, "ancestor_pids", return_value=set()), \
                mock.patch.object(rc, "spawn_session", fake_spawn), \
                mock.patch.object(rc, "kill_session_and_parent", fake_kill), \
                mock.patch.object(rc, "repo_baseline_set"), mock.patch("builtins.print"):
            return rc.run(args), killed, opened

    def test_refused_name_is_not_killed_and_the_batch_goes_on(self):
        def refuse(kw):
            if kw["name"] == "aa":
                raise ValueError("anahtar yok")
        self.assertEqual(self.run_rc(refuse), (1, ["bb"], ["bb"]))

    def test_missing_folder_is_not_killed(self):
        self.assertEqual(self.run_rc(lambda kw: None, cwd="/yok/boyle/klasor"), (1, ["bb"], ["bb"]))

    def test_refusal_after_the_kill_does_not_stop_the_batch(self):
        def refuse(kw):
            if kw["name"] == "aa" and not kw["dry_run"]:
                raise ValueError("tavan bu arada doldu")
        self.assertEqual(self.run_rc(refuse), (1, ["aa", "bb"], ["bb"]))

    def test_failed_kill_opens_no_second_session(self):
        def denied(name):
            if name == "aa":
                raise PermissionError("x")
        self.assertEqual(self.run_rc(lambda kw: None, kill=denied), (1, ["bb"], ["bb"]))

    def test_healthy_run_is_unchanged(self):
        self.assertEqual(self.run_rc(lambda kw: None), (0, ["aa", "bb"], ["aa", "bb"]))

    def test_dry_run_shows_the_refusal(self):
        def refuse(kw):
            if kw["name"] == "aa":
                raise ValueError("anahtar yok")
        self.assertEqual(self.run_rc(refuse, dry_run=True), (1, [], []))


class StuckPreflight(unittest.TestCase):
    def recover(self, spawn, cwd="/"):
        s = Session(name="vc1", pid=4242, cwd=cwd, model="m", permission_mode="auto", effort="high", sid="abc")
        with mock.patch.object(stuck, "kill_session_and_parent", return_value="clean") as kp, \
                mock.patch.object(stuck, "_ids_held_by_others", return_value=frozenset()), \
                mock.patch.object(stuck.owner_dialog, "session_waiting_for", return_value=""), \
                mock.patch.object(stuck, "live_or_spawn_model", return_value="m"), \
                mock.patch.object(stuck, "live_or_spawn_effort", return_value="high"), \
                mock.patch.object(stuck, "spawn_session", side_effect=spawn):
            return stuck.recover_stuck(stuck.StuckInfo(s, "user", "abc"), display=":0"), kp.call_count

    def test_refused_session_is_not_killed(self):
        def refuse(**kw):
            raise ValueError("anahtar yok")
        self.assertEqual(self.recover(refuse), ("skipped: yeniden açılamaz (anahtar yok)", 0))

    def test_missing_folder_is_not_killed(self):
        out, kills = self.recover(lambda **kw: "new", cwd="/yok/boyle/klasor")
        self.assertTrue(out.startswith("skipped"), out)
        self.assertEqual(kills, 0)

    def test_refusal_after_the_kill_is_reported(self):
        def refuse(**kw):
            if not kw["dry_run"]:
                raise ValueError("tavan")
            return "x"
        self.assertEqual(self.recover(refuse), ("reopen-failed: tavan", 1))

    def test_one_error_does_not_stop_the_batch(self):
        infos = [stuck.StuckInfo(Session(name=n, pid=p), "user", "x") for n, p in (("aa", 1), ("bb", 2))]
        args = types.SimpleNamespace(recover=True, dry_run=False, display=":0", grace=1.0, no_cpu=True, base=None)
        seen = []

        def recover(info, **kw):
            seen.append(info.session.name)
            if info.session.name == "aa":
                raise PermissionError("x")
            return "recovered (new)"
        with mock.patch.object(stuck_cmd, "find_sessions", return_value=[i.session for i in infos]), \
                mock.patch.object(stuck_cmd, "find_stuck", side_effect=lambda ss: [i for i in infos if i.session in ss]), \
                mock.patch.object(stuck_cmd, "guard_lock", lambda timeout: contextlib.nullcontext()), \
                mock.patch.object(stuck_cmd, "recover_stuck", side_effect=recover), \
                mock.patch.object(stuck_cmd, "_wait_opened", side_effect=lambda names, t: set(names)), mock.patch("builtins.print"):
            self.assertEqual(stuck_cmd.run(args), 1)
        self.assertEqual(seen, ["aa", "bb"])


if __name__ == "__main__":
    unittest.main()
