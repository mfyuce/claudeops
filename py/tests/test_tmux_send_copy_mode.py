"""Pane copy-mode'dayken gönderilen metin + Enter: Enter modun kendi bağına gidip kaybolmasın (22 Ara, buweb: metin kutuda
kaldı, uç ok döndü). Özel tmux soketinde GERÇEK tmux; canlı oturuma dokunmaz."""
import os
import subprocess
import tempfile
import time
import unittest
from unittest import mock

from claudeops import tmux_backend as tb
from _tmux_sock import unlink_socket  # noqa: E402


@unittest.skipUnless(subprocess.run(["which", "tmux"], capture_output=True).returncode == 0, "tmux yok")
class CopyModeEnter(unittest.TestCase):
    def _run(self, in_copy_mode, special=False):
        d = tempfile.mkdtemp()
        out = os.path.join(d, "o")
        sock = "cxcopy%d%d" % (os.getpid(), int(in_copy_mode))
        base = ["tmux", "-L", sock, "-f", "/dev/null"]
        subprocess.run(base + ["new-session", "-d", "-s", "t", f"cat > {out}"], check=True)
        try:
            if in_copy_mode:
                subprocess.run(base + ["copy-mode", "-t", "t"], check=True)
                self.assertEqual(subprocess.run(base + ["display", "-p", "-t", "t", "#{pane_in_mode}"],
                                                capture_output=True, text=True).stdout.strip(), "1")
            with mock.patch.object(tb, "_base_argv", lambda: ["tmux", "-L", sock]), mock.patch.object(tb, "_exact", lambda n: "t"):
                if special:
                    self.assertTrue(tb.tmux_send_special_key("t", "Enter"))
                else:
                    self.assertTrue(tb.tmux_send_keys("t", "merhaba", guard=False))
            time.sleep(0.5)
            # cat satırı yalnız Enter ulaşınca yazar (tty satır tamponu)
            if not os.path.exists(out):
                return ""
            with open(out) as f:
                return f.read()
        finally:
            subprocess.run(base + ["kill-server"], capture_output=True)
            unlink_socket(sock)

    def test_normal_pane(self):
        self.assertEqual(self._run(False), "merhaba\n")

    def test_copy_mode_pane_enter_not_swallowed(self):
        self.assertEqual(self._run(True), "merhaba\n")

    def test_special_key_reaches_app_in_copy_mode(self):
        # cat satırı tty'de boşken Enter "\n" yazar; copy-mode'da Enter modun bağına gidip kaybolurdu
        self.assertEqual(self._run(True, special=True), "\n")
        self.assertEqual(self._run(False, special=True), "\n")


if __name__ == "__main__":
    unittest.main()
