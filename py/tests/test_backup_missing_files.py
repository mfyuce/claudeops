"""Sohbet yedeği: çalışma ağacından kaybolmuş yedek dosyası SİLME olarak commit'lenmez; aracın kendi kaldırdığı (bütün <-> parça) commit'lenir.
Gerçek git, geçici dizinde yerel uzak depo ile."""
import os
import subprocess
import tempfile
import unittest
from unittest import mock

from claudeops import periodic

MB = 1024 * 1024


class MissingFilesTests(unittest.TestCase):
    def setUp(self):
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        self.d = td.name
        self.src, self.repo, self.bare = (os.path.join(self.d, x) for x in ("src", "repo", "repo.git"))
        os.makedirs(self.src)
        env = {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1", "HOME": self.d,
               "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@x", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@x"}
        for p in (mock.patch.dict(os.environ, env),
                  mock.patch.object(periodic, "_local_sources", lambda: [(self.src, "local/claude-projects", "text")]),
                  mock.patch.object(periodic, "CLAUDEOPS_DIR", os.path.join(self.d, "cops")),
                  mock.patch.object(periodic, "_check_repo", lambda repo, cfg: ({"origin": self.bare}, "")),
                  mock.patch.object(periodic, "CHUNK_MB", 1),
                  mock.patch.object(periodic, "redact", lambda t: (t, 0)),        # konu maske değil; büyük metinde yavaş
                  mock.patch.object(periodic, "diag_log")):
            p.start()
            self.addCleanup(p.stop)
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", self.bare], check=True)
        subprocess.run(["git", "init", "-q", "-b", "main", self.repo], check=True)
        self.git("remote", "add", "origin", self.bare)
        self.state = {}
        self.t = 1_790_000_000
        for n in ("a", "b", "c"):
            self.chat(n, 1)
        self.big = "k/big.jsonl"
        self.chat("big", 3.5)
        self.run_ok()
        self.assertEqual(self.remote("big"), ["big.jsonl.part%03d" % i for i in range(4)])

    def git(self, *a, cwd=None):
        return subprocess.run(["git", "-C", cwd or self.repo, *a], check=True, capture_output=True, text=True).stdout

    def chat(self, name, mb, fill="x"):
        """`mb` MB'lık sohbet (1 = küçük dosya)."""
        self.t += 10
        p = os.path.join(self.src, "k", name + ".jsonl")
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", encoding="utf-8") as f:
            f.write(f"{fill}\n" * (int(mb * MB) // 2 if mb > 1 else 10))
        os.utime(p, (self.t, self.t))

    def repo_path(self, name):
        return os.path.join(self.repo, "local", "claude-projects", "k", name)

    def remote(self, prefix=""):
        out = self.git("ls-tree", "-r", "--name-only", "main", cwd=self.bare).split()
        return sorted(os.path.basename(x) for x in out if x.startswith("local/") and os.path.basename(x).startswith(prefix))

    def run_job(self):
        return periodic.run_chat_backup({"sources": ["local"], "dump_db": False, "raw_remote": "", "repo_dir": self.repo, "max_file_mb": 1,
                                         "max_repo_mb": 100, "remote_tgz_prune": "off"}, True, self.state)

    def run_ok(self):
        r = self.run_job()
        self.assertTrue(r["ok"], r)
        return r

    def test_lost_file_is_not_deleted_from_backup_and_is_reported(self):
        before = self.remote()
        os.remove(self.repo_path("a.jsonl"))
        os.remove(self.repo_path("big.jsonl.part001"))         # ortadaki parça
        os.remove(self.repo_path("big.jsonl.part003"))         # son parça: geriye kalanlar tam dolu, küçülme değil
        self.chat("yeni", 1)
        r = self.run_ok()
        self.assertEqual(self.remote(), sorted(before + ["yeni.jsonl"]))
        self.assertIn("3 yedek dosyası", r["msg"])
        r = self.run_ok()                                      # yeni iş yokken de aynı
        self.assertEqual(self.remote(), sorted(before + ["yeni.jsonl"]))
        self.assertIn("a.jsonl", " ".join(r["warnings"]))

    def test_whole_tree_lost(self):
        before = self.remote()
        subprocess.run(["rm", "-r", os.path.join(self.repo, "local")], check=True)
        r = self.run_ok()
        self.assertEqual(self.remote(), before)
        self.assertIn(f"{len(before)} yedek dosyası", r["msg"])

    def test_staged_removal_is_not_committed(self):
        before = self.remote()
        self.git("rm", "-q", "local/claude-projects/k/b.jsonl")
        self.chat("a", 1, "y")
        self.run_ok()
        self.assertEqual(self.remote(), before)

    def test_restored_file_clears_warning(self):
        os.remove(self.repo_path("a.jsonl"))
        self.run_ok()
        self.git("checkout", "--", "local")
        self.assertNotIn("warnings", self.run_ok())

    def test_own_removals_are_committed(self):
        self.chat("big", 1)                                    # parçalar -> bütün
        self.chat("a", 2.5)                                    # bütün -> parçalar
        r = self.run_ok()
        self.assertEqual(self.remote("big"), ["big.jsonl"])
        self.assertEqual(self.remote("a"), ["a.jsonl.part%03d" % i for i in range(3)])
        self.assertNotIn("warnings", r)
        self.chat("a", 1.5)                                    # daha az parça
        self.assertNotIn("warnings", self.run_ok())
        self.assertEqual(self.remote("a"), ["a.jsonl.part000", "a.jsonl.part001"])

    def test_own_removals_of_a_half_run_are_committed_later(self):
        """Önceki koşu eski parçaları kaldırıp commit edemeden düştü: silme bir sonraki koşuda tamamlanır."""
        self.chat("big", 1.5)
        self.chat("a", 1.5)
        self.chat("b", 1, "z")
        real = periodic._git_dated
        with mock.patch.object(periodic, "_git_dated", lambda *a: (1, "disk dolu")):
            self.assertFalse(self.run_job()["ok"])
        self.assertIs(periodic._git_dated, real)
        self.git("reset", "-q")
        r = self.run_ok()
        self.assertNotIn("warnings", r)
        self.assertEqual(self.remote(), ["a.jsonl.part000", "a.jsonl.part001", "b.jsonl", "big.jsonl.part000", "big.jsonl.part001", "c.jsonl"])

    def test_failed_write_keeps_the_old_copy(self):
        """Yeni parçalar yazılamazsa eski bütün dosya kaldırılmış ve silme olarak gönderilmiş oluyordu."""
        self.chat("a", 2.5)
        real = periodic._put

        def put(dest, blob):
            if dest.endswith(".part001"):
                raise OSError(28, "yer yok")
            return real(dest, blob)
        with mock.patch.object(periodic, "_put", put):
            self.assertIn("yazılamadı", self.run_job()["msg"])
        self.assertIn("a.jsonl", self.remote("a"))
        self.assertTrue(os.path.exists(self.repo_path("a.jsonl")))
        self.run_ok()
        self.assertEqual(self.remote("a"), ["a.jsonl.part%03d" % i for i in range(3)])


if __name__ == "__main__":
    unittest.main()
