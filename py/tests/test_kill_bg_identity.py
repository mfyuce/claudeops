"""kill_session_and_parent: katlanmış arka plan sürecinin (bg_pid) kimliği tutmuyorsa ona sinyal gitmez. Gerçek süreç/tmux yok."""
import os
import sys
import unittest
from unittest import mock

import psutil

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import discovery, kill, tmux_backend  # noqa: E402
from claudeops.session import Session  # noqa: E402

FRONT, BG = 1111, 2222


class _Proc:
    def __init__(self, ct):
        self.ct, self.pid = ct, 0

    def create_time(self):
        if self.ct is None:
            raise psutil.NoSuchProcess(self.pid)
        return self.ct


class BgIdentityTest(unittest.TestCase):
    def go(self, scans, cts=None, **kw):
        """`scans`: ardışık taramaların (ad, bg_pid) sonucu; son değer yinelenir. Dönüş: (sonuç, sinyal giden (pid, kimlik) listesi)."""
        cts = cts or {FRONT: 10.0, BG: 20.0}
        killed, scans = [], list(scans)

        def find(measure_cpu=False):
            name, bg = scans.pop(0) if len(scans) > 1 else scans[0]
            return [Session(name=name, pid=FRONT, bg_pid=bg)]

        def kill_one(pid, grace=0, name=None, create_time=None):
            killed.append((pid, create_time))
            return "clean"
        with mock.patch.object(discovery, "find_sessions", find), mock.patch.object(kill, "kill_session", kill_one), \
                mock.patch.object(kill.psutil, "Process", lambda pid: _Proc(cts.get(pid))), \
                mock.patch.object(tmux_backend, "is_tmux_backed", lambda pid: True), \
                mock.patch.object(tmux_backend, "find_outer_bash_pids", lambda name: []), \
                mock.patch.object(tmux_backend, "tmux_kill_session", lambda name: None):
            return kill.kill_session_and_parent(FRONT, grace=0.1, name="foo", **kw), killed

    def test_same_background_is_closed_with_its_identity(self):
        self.assertEqual(self.go([("foo", BG)]), ("clean", [(FRONT, 10.0), (BG, 20.0)]))
        self.assertEqual(self.go([("foo", BG)], create_time=10.0)[1], [(FRONT, 10.0), (BG, 20.0)])

    def test_background_gone_between_scan_and_identity_read(self):
        """bg taramadan hemen sonra kapandı, PID'i başka sürece geçti: okunan kimlik yabancının."""
        self.assertEqual(self.go([("foo", BG), ("foo", None)])[1], [(FRONT, 10.0)])
        self.assertEqual(self.go([("foo", BG), ("foo", 3333)])[1], [(FRONT, 10.0)])

    def test_front_pid_now_another_session(self):
        self.assertNotIn(BG, [p for p, _ in self.go([("baska", BG)])[1]])

    def test_front_identity_mismatch_touches_nothing(self):
        self.assertEqual(self.go([("foo", BG)], create_time=9.0), ("already_dead", []))

    def test_unreadable_background_is_left_alone(self):
        self.assertEqual(self.go([("foo", BG)], cts={FRONT: 10.0})[1], [(FRONT, 10.0)])


if __name__ == "__main__":
    unittest.main()
