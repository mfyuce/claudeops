"""24 Ara: yük altında kuyruğa giren üç pencere isteği aynı anda açılıp aynı tmux oturumuna üç istemci bağladı.
Gerçek pencere kabuğu, `PATH`te SAHTE `tmux` ile koşturulur; gerçek gnome-terminal/tmux sunucusuna dokunulmaz."""
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from claudeops import authz, spawn  # noqa: E402

# Her çağrı = tmux'a ulaşan bir pencere. `mode` dosyası: ok | fail | hang.
FAKE_TMUX = """#!/bin/sh
echo x >>"{d}/calls"
case "$(cat "{d}/mode")" in
    fail) exit 1 ;;
    hang) exec sleep 30 ;;
esac
sleep 0.2
"""


class SpawnOnceTest(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cops-once-")
        self.addCleanup(shutil.rmtree, self.d, True)
        os.chmod(self.d, 0o700)
        with open(os.path.join(self.d, "tmux"), "w") as f:
            f.write(FAKE_TMUX.format(d=self.d))
        os.chmod(os.path.join(self.d, "tmux"), 0o755)
        self.mode("ok")
        self.state = os.path.join(self.d, "du rum'u")      # boşluk ve tırnak: kabuk kaçışı
        for p in (mock.patch.dict(os.environ, {"PATH": self.d + ":/usr/bin:/bin"}),
                  mock.patch.object(spawn, "CLAUDEOPS_DIR", self.state)):
            p.start()
            self.addCleanup(p.stop)
        self.procs = []
        self.addCleanup(self._kill_all)

    def _kill_all(self):
        for p in self.procs:
            if p.poll() is None:
                os.killpg(p.pid, signal.SIGKILL)
                p.wait()

    def mode(self, m):
        with open(os.path.join(self.d, "mode"), "w") as f:
            f.write(m)

    def calls(self):
        try:
            with open(os.path.join(self.d, "calls")) as f:
                return len(f.readlines())
        except FileNotFoundError:
            return 0

    def spawn(self):
        """Gerçek `spawn_session`: (pencere komutu, bekçi argümanları). Dış sınırlar sahte."""
        opened, watched = [], []
        provider = mock.Mock(accepts_cli_opts=False, mcp_needs_cwd=False)
        provider.resolve_effort.return_value = "high"
        provider.env_overrides.return_value = {}
        provider.build_inner_command.return_value = "sahte-cli"

        class Thread:
            def __init__(self, target, args, daemon):
                watched.append(args)

            def start(self):
                pass

        with mock.patch.object(spawn, "get_provider", lambda cli: provider), \
                mock.patch.object(authz, "spawn_env", lambda *a: {}), \
                mock.patch.object(spawn, "_reclaim_ghost_session", lambda n, c: None), \
                mock.patch.object(spawn, "tmux_has_session", lambda n: False), \
                mock.patch.object(spawn, "tmux_available", lambda: True), \
                mock.patch.object(spawn.shutil, "which", lambda n: "/usr/bin/" + n), \
                mock.patch.object(spawn.threading, "Thread", Thread), \
                mock.patch.object(spawn, "_launch_gnome_terminal", lambda n, c, w, e: opened.append(w) or True):
            spawn.spawn_session("a b'c", self.d, "m", display=":9", effort="high", force_new=True, cli="x")
        return opened[0], watched[0]

    def window(self, cmd):
        p = subprocess.Popen(["bash", "-c", cmd], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL, start_new_session=True)
        self.procs.append(p)
        return p

    def run_windows(self, cmd, n=3):
        ps = [self.window(cmd) for _ in range(n)]
        return [p.wait(timeout=20) for p in ps]

    def wait_calls(self, n):
        end = time.monotonic() + 10
        while self.calls() < n and time.monotonic() < end:
            time.sleep(0.02)
        self.assertEqual(self.calls(), n)

    def watchdog(self, args):
        launched = []
        with mock.patch.object(spawn, "FALLBACK_ATTEMPT_WAIT_SECONDS", 0.01), \
                mock.patch.object(spawn, "tmux_has_session", lambda n: False), \
                mock.patch.object(spawn, "_window_titled", lambda *a: False), \
                mock.patch.object(spawn, "_launch_gnome_terminal", lambda n, c, w, e: launched.append(w) or True), \
                mock.patch.object(spawn, "tmux_spawn_direct", lambda *a: True), \
                mock.patch.object(spawn, "diag_log", lambda *a, **k: None):
            spawn._fallback_watchdog(*args)
        return launched

    def test_three_concurrent_windows_reach_tmux_once(self):
        cmd, _ = self.spawn()
        self.assertEqual(self.run_windows(cmd), [0, 0, 0])
        self.assertEqual(self.calls(), 1)
        self.assertEqual(self.run_windows(cmd, 1), [0])      # kazanan bittikten sonra geç gelen de açmaz
        self.assertEqual(self.calls(), 1)

    def test_each_spawn_has_its_own_token(self):
        first, _ = self.spawn()
        second, _ = self.spawn()
        self.assertNotEqual(first, second)
        self.run_windows(first, 1)
        self.run_windows(second, 1)
        self.assertEqual(self.calls(), 2)

    def test_failed_winner_releases_the_token(self):
        cmd, _ = self.spawn()
        self.mode("fail")
        self.run_windows(cmd, 1)
        self.mode("ok")
        self.run_windows(cmd)
        self.assertEqual(self.calls(), 2)

    def test_killed_winner_is_taken_over_by_the_retry_window(self):
        cmd, args = self.spawn()
        self.mode("hang")
        winner = self.window(cmd)
        self.wait_calls(1)
        self.run_windows(cmd)                                # kazanan yaşıyor: kimse devralmaz
        self.assertEqual(self.calls(), 1)
        os.killpg(winner.pid, signal.SIGKILL)                # tuzaksız ölüm: bırakan bekçidir
        winner.wait()
        self.mode("ok")
        retries = self.watchdog(args)
        self.assertEqual(retries, [cmd] * spawn.FALLBACK_RETRY_COUNT)      # aynı jeton
        self.run_windows(retries[0])
        self.assertEqual(self.calls(), 2)

    def test_watchdog_keeps_a_living_winner_token(self):
        cmd, args = self.spawn()
        self.mode("hang")
        self.window(cmd)
        self.wait_calls(1)
        self.watchdog(args)
        self.run_windows(cmd)
        self.assertEqual(self.calls(), 1)

    def test_late_windows_after_headless_fallback_attach_once(self):
        cmd, args = self.spawn()
        self.watchdog(args)
        self.assertEqual(self.run_windows(cmd), [0, 0, 0])
        self.assertEqual(self.calls(), 1)

    def test_old_tokens_are_pruned(self):
        cmd, _ = self.spawn()
        self.run_windows(cmd, 1)
        parent = os.path.join(self.state, "spawn-once")
        old = os.listdir(parent)
        self.assertEqual(len(old), 1)
        stamp = time.time() - spawn._SPAWN_ONCE_STALE_SECONDS - 60
        os.utime(os.path.join(parent, old[0]), (stamp, stamp))
        self.spawn()
        self.assertEqual(os.listdir(parent), [])


if __name__ == "__main__":
    unittest.main()
