"""files: durum dizini proje kökünün içindeyken sır dosyaları yazma yollarından da korunur (yalnız geçici dizin)."""
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import files  # noqa: E402

SECRETS = ("web.token", "hosts.json", "settings.json")


def _write(path, text="sir"):
    with open(path, "w") as f:
        f.write(text)


class SecretWritePathsTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = os.path.realpath(tmp.name)
        self.state = os.path.join(self.home, "dot", "state")
        os.makedirs(self.state)
        for patcher in (mock.patch.object(files, "CLAUDEOPS_DIR", self.state),
                        mock.patch.object(files, "roots_for_session", lambda s: [("project", self.home)])):
            patcher.start()
            self.addCleanup(patcher.stop)

    def secret(self, name="web.token"):
        path = os.path.join(self.state, name)
        _write(path)
        return path

    def test_upload_over_or_planting_a_secret_is_refused(self):
        for n in SECRETS:
            self.assertEqual(files.resolve_upload_target(None, self.state, n, overwrite=True), (None, "forbidden"), n)
        self.secret()
        self.assertEqual(files.resolve_upload_target(None, self.state, "web.token", True), (None, "forbidden"))

    def test_secret_that_is_a_symlink_is_protected_at_both_names(self):
        real = os.path.join(self.home, "elsewhere.json")
        _write(real)
        os.symlink(real, os.path.join(self.state, "settings.json"))
        self.assertEqual(files.resolve_upload_target(None, self.state, "settings.json", True), (None, "forbidden"))
        self.assertEqual(files.resolve_upload_target(None, None, "elsewhere.json", True), (None, "forbidden"))
        self.assertEqual(files.resolve_download(None, real), (None, "forbidden"))
        self.assertEqual(files.write_text(None, real, "x")["error"], "forbidden")
        self.assertEqual(files.delete_path(None, os.path.join(self.state, "settings.json"))["error"], "forbidden")

    def test_rename_to_a_secret_name_is_refused(self):
        other = os.path.join(self.state, "notes.txt")
        _write(other)
        self.assertEqual(files.rename_path(None, other, "hosts.json")["error"], "forbidden")
        self.assertTrue(os.path.exists(other))

    def test_mkdir_with_a_secret_name_is_refused(self):
        self.assertEqual(files.make_folder(None, self.state, "settings.json")["error"], "forbidden")

    def test_directory_holding_the_state_dir_cannot_be_deleted_or_moved(self):
        token = self.secret()
        for target in (self.state, os.path.join(self.home, "dot")):
            self.assertEqual(files.delete_path(None, target)["error"], "forbidden", target)
            self.assertEqual(files.rename_path(None, target, "moved")["error"], "forbidden", target)
        self.assertTrue(os.path.isfile(token))

    def test_every_state_file_is_closed_to_a_root_that_contains_the_state_dir(self):
        for n in ("ucli_key_anthropic", "claudeops.db", "claudeops.db-wal", "claudeops.db-shm", "tunnel.log"):
            path = self.secret(n)
            self.assertEqual(files.resolve_download(None, path), (None, "forbidden"), n)
            self.assertEqual(files.resolve_upload_target(None, self.state, n, True), (None, "forbidden"), n)
        self.assertEqual(files.list_dir(None, self.state)["error"], "forbidden")

    def test_session_rooted_inside_the_state_dir_keeps_its_own_root(self):
        work = os.path.join(self.state, "steward", "workspace")
        os.makedirs(work)
        _write(os.path.join(work, "TODO.md"))
        self.secret()
        os.symlink(os.path.join(self.state, "web.token"), os.path.join(work, "leak"))
        with mock.patch.object(files, "roots_for_session", lambda s: [("project", work)]):
            self.assertTrue(files.list_dir(None, None)["ok"])
            self.assertIsNone(files.resolve_download(None, "TODO.md")[1])
            self.assertIsNone(files.resolve_upload_target(None, None, "notes.txt", True)[1])
            self.assertEqual(files.resolve_upload_target(None, None, "settings.json", True), (None, "forbidden"))
            self.assertEqual(files.resolve_download(None, "leak"), (None, "forbidden"))

    def test_ordinary_files_stay_writable(self):
        self.assertIsNone(files.resolve_upload_target(None, None, "settings.json", True)[1])     # durum dizini dışı
        os.mkdir(os.path.join(self.home, "src"))
        self.assertTrue(files.delete_path(None, os.path.join(self.home, "src"))["ok"])


if __name__ == "__main__":
    unittest.main()
