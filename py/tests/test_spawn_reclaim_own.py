"""Başlat, aynı adlı ELLE açılmış tmux oturumunu ne kapatır ne de sessizce ona bağlanır; yalnız panelin kendi açtığı,
CLI'si çıkmış artık oturumu geri alır (30 Ara). Gerçek tmux (teste özel soket), sahte CLI; gerçek claude yok."""
import os
import unittest
from unittest import mock

from claudeops import authz, spawn, tmux_backend as tb
from _tmux_iso import HAVE_TMUX, IsoTmux

BARE = "exec bash --norc --noprofile"


@unittest.skipUnless(HAVE_TMUX, "tmux yok")
class ReclaimOnlyOwnLeftoversTest(unittest.TestCase):
    def setUp(self):
        self.t = IsoTmux({"SHELL": "/bin/bash"})
        self.t.__enter__()
        self.addCleanup(self.t.__exit__)
        self.logs = []
        self.t.env["HOME"] = os.environ["HOME"] = self.t.dir      # kabuk açılışı kullanıcının ayarını okumasın
        for obj, name, value in ((tb, "GHOST_MIN_AGE_SECONDS", -5.0), (spawn, "diag_log", lambda ev, **k: self.logs.append((ev, k)))):
            p = mock.patch.object(obj, name, value)
            p.start()
            self.addCleanup(p.stop)

    def start(self, name, cli="claude", inner="exec sleep 120"):
        """Gerçek `spawn_session` (penceresiz), yalnız CLI komutu sahte."""
        provider = mock.Mock(accepts_cli_opts=False, mcp_needs_cwd=False)
        provider.resolve_effort.return_value = "high"
        provider.env_overrides.return_value = {}
        provider.build_inner_command.return_value = inner
        with mock.patch.object(spawn, "get_provider", lambda c: provider), \
                mock.patch.object(authz, "spawn_env", lambda *a: {}):
            return spawn.spawn_session(name, self.t.dir, "m", display=":9", force_new=True, cli=cli, hidden=True)

    def panes(self, name):
        return self.t.raw("list-panes", "-s", "-t", f"={name}:", "-F", "#{pane_id} #{pane_pid} #{pane_current_command}",
                          check=False).splitlines()

    def settled(self, name, want="bash"):
        def ok():
            rows = self.panes(name)
            return rows and all(r.split()[2] == want and tb._pid_childless(r.split()[1])
                                and "-c" not in tb._argv(int(r.split()[1])) for r in rows)
        self.t.wait(ok, f"{name}: {want}")

    def assert_refused(self, name, cli="claude"):
        before = self.panes(name)
        refused = None
        try:
            self.start(name, cli)
        except authz.SpawnRefused as e:
            refused = e
        self.assertEqual(self.panes(name), before, "oturum kapatıldı")
        self.assertIsNotNone(refused, "var olan oturuma sessizce bağlandı")
        self.assertEqual(refused.reason, "tmux_session_exists")
        self.assertIn(name, str(refused))
        self.assertNotIn("spawn_ghost_reclaimed", [ev for ev, _ in self.logs])

    def test_hand_made_idle_shell_survives(self):
        for i, args in enumerate(([], [BARE], ["true; exec bash"], [f"cd {self.t.dir} && true; exec bash"])):
            with self.subTest(args=args):
                self.t.raw("new-session", "-d", "-s", f"foo{i}", *args)
                self.settled(f"foo{i}")
                self.assert_refused(f"foo{i}")

    def test_hand_made_program_survives(self):
        self.t.spawn("foo", "exec cat")
        self.settled("foo", "cat")
        self.assert_refused("foo")

    def test_shell_provider_does_not_join_a_hand_made_session(self):
        self.t.spawn("foo", BARE)
        self.settled("foo")
        self.assert_refused("foo", cli="shell")

    def test_panel_leftover_is_reclaimed(self):
        self.start("foo", inner="true")
        self.settled("foo")
        old = self.panes("foo")
        self.start("foo")
        self.t.wait(lambda: [r.split()[2] for r in self.panes("foo")] == ["sleep"], "yeni CLI")
        self.assertNotEqual(self.panes("foo"), old)
        self.assertIn("spawn_ghost_reclaimed", [ev for ev, _ in self.logs])

    def test_panel_session_still_running_or_shared_with_the_user_survives(self):
        self.start("cli")
        self.t.wait(lambda: self.panes("cli")[0].endswith("sleep"), "CLI")
        self.assert_refused("cli")
        for name, split in (("pencere", ["new-window", "-d", "-t", "=pencere:"]), ("bolme", ["split-window", "-d", "-t", "=bolme:"])):
            with self.subTest(name):
                self.start(name, inner="true")
                self.t.raw(*split)
                self.settled(name)
                self.assertEqual(len(self.panes(name)), 2)
                self.assert_refused(name)

    def test_panel_leftover_whose_shell_was_replaced_survives(self):
        self.start("foo", inner="true")
        self.settled("foo")
        self.t.raw("send-keys", "-t", "=foo:", BARE, "Enter")
        self.t.wait(lambda: "--norc" in tb._argv(int(self.panes("foo")[0].split()[1])), "yeni kabuk")
        self.assert_refused("foo")

    def test_unreadable_process_survives(self):
        self.start("foo", inner="true")
        self.settled("foo")
        with mock.patch.object(tb, "_argv", lambda pid: []):
            self.assert_refused("foo")


if __name__ == "__main__":
    unittest.main()
