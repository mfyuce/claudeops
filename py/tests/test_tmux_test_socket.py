"""Birim testleri canlı `tmux -L cops` sunucusuna dokunmaz (23 Ara sızıntısı)."""
import os
import subprocess
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import tmux_backend as tb  # noqa: E402

PY = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")


class TestSocketIsolationTest(unittest.TestCase):
    def test_under_unittest_socket_is_not_the_live_one(self):
        r = subprocess.run([sys.executable, "-c",
                            "import sys; sys.argv[0] = 'python3 -m unittest'; from claudeops import tmux_backend as t; "
                            "print(t.TMUX_SOCKET)"], cwd=PY, capture_output=True, text=True, timeout=30)
        self.assertTrue(r.stdout.startswith("cops-unittest-"), r.stdout + r.stderr)
        if sys.argv[0].endswith("-m unittest"):
            self.assertNotEqual(tb.TMUX_SOCKET, "cops")

    def test_outside_unittest_socket_is_live(self):
        r = subprocess.run([sys.executable, "-c", "from claudeops import tmux_backend as t; print(t.TMUX_SOCKET)"],
                           cwd=PY, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout.strip(), "cops", r.stderr)


if __name__ == "__main__":
    unittest.main()
