"""files: claudeops durum dizinindeki sır dosyaları (web.token, hosts.json, settings.json) kök içinde olsa bile çözülmez."""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import files  # noqa: E402


class SecretDenylistTest(unittest.TestCase):
    def test_secret_files_under_state_dir_refused(self):
        home = os.path.realpath(tempfile.mkdtemp())
        state = os.path.join(home, "state")
        os.makedirs(state)
        for n in ("web.token", "hosts.json", "settings.json", "notes.txt"):
            open(os.path.join(state, n), "w").write("x")
        old = files.CLAUDEOPS_DIR
        files.CLAUDEOPS_DIR = state
        try:
            roots = [("project", home)]
            for n in ("web.token", "hosts.json", "settings.json"):
                self.assertIsNone(files._resolve_within_roots(os.path.join(state, n), roots), n)
            self.assertIsNone(files._resolve_within_roots(os.path.join(state, "notes.txt"), roots))   # durum dizini tümden kapalı
            other = os.path.join(home, "settings.json")          # state dışındaki aynı ad serbest
            open(other, "w").write("x")
            self.assertIsNotNone(files._resolve_within_roots(other, roots))
        finally:
            files.CLAUDEOPS_DIR = old


if __name__ == "__main__":
    unittest.main()
