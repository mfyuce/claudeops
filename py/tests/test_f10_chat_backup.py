"""F10-3/4/5: sohbet yedeği; UTF-8 olmayan ad, okunamayan kaynak, mtime'ı geri giden canlı dosya. Gerçek git, geçici depo, ağ yok."""
import json
import os
import subprocess
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import periodic as P  # noqa: E402
from test_periodic import _Tmp  # noqa: E402

BAD = b"a\xe7.md"


class _Repo(_Tmp):
    def setUp(self):
        super().setUp()
        self.repo, self.bare = os.path.join(self.d, "repo"), os.path.join(self.d, "bare.git")
        self.src = os.path.join(self.d, "live")
        os.makedirs(self.src)
        subprocess.run(["git", "init", "-q", "--bare", self.bare], check=True)
        subprocess.run(["git", "init", "-q", self.repo], check=True)
        for a in (("config", "user.email", "t@t"), ("config", "user.name", "t"), ("remote", "add", "origin", self.bare)):
            subprocess.run(["git", "-C", self.repo, *a], check=True)
        self.cfg = dict(P.DEFAULT_CHAT_BACKUP, repo_dir=self.repo, enabled="on", dump_db=False, raw_remote="", remote_pull={},
                        remote_tgz_prune="off")
        self.dst = os.path.join("memory", "h", "claude", "p")
        for p in (mock.patch.object(P, "_local_sources", lambda: [(self.src, self.dst, "mem")]),
                  mock.patch.object(P, "MANIFEST_JSON", os.path.join(self.d, "manifest.json")),
                  mock.patch.object(P, "_private_remotes", lambda r: ({"origin": self.bare}, []))):
            p.start()
            self.addCleanup(p.stop)

    def put(self, name, text, mt=None):
        path = os.path.join(os.fsencode(self.src), os.fsencode(name))
        with open(path, "w") as f:
            f.write(text)
        if mt:
            os.utime(path, (mt, mt))
        return path

    def tracked(self):
        return subprocess.run(["git", "-C", self.repo, "ls-files", "-z"], capture_output=True, check=True).stdout.split(b"\0")


class NonUtf8Name(_Repo):
    def test_backup_finishes_and_commits_the_others(self):
        self.put(BAD, "x")
        self.put("b.md", "y")
        st = {}
        r = P.run_chat_backup(self.cfg, True, st)
        self.assertTrue(r["ok"], r)
        self.assertIn(b"memory/h/claude/p/b.md", self.tracked())
        self.assertIn(b"memory/h/claude/p/a\\udce7.md", self.tracked())
        P._split_manifest(st["chat_backup"])                       # manifest yazılabilir ve aynı adla geri okunur
        again = {}
        self.assertTrue(P._load_manifest(again))
        self.assertEqual(P.plan_chat_backup(self.cfg, again["chat_backup"]["manifest"])["changed"], [])

    def test_raw_name_left_in_the_repo_by_an_old_run_is_committed(self):
        d = os.path.join(self.repo, self.dst)
        os.makedirs(d)
        with open(os.path.join(os.fsencode(d), BAD), "w") as f:
            f.write("x")
        self.put("b.md", "y")
        r = P.run_chat_backup(self.cfg, True, {})
        self.assertTrue(r["ok"], r)
        self.assertIn(b"memory/h/claude/p/" + BAD, self.tracked())
        with open(os.path.join(self.repo, "INDEX.jsonl"), encoding="utf-8") as f:
            for ln in f:
                json.loads(ln)

    def test_message_is_writable(self):
        self.assertEqual(P._printable(os.fsdecode(BAD)), "a\\udce7.md")


class UnreadableSource(_Repo):
    def test_reported_as_warning(self):
        p = self.put("gizli.md", "x")
        self.put("b.md", "y")
        os.chmod(p, 0)
        if os.access(p, os.R_OK):
            self.skipTest("root")
        st = {}
        r = P.run_chat_backup(self.cfg, True, st)
        self.assertTrue(any("gizli.md" in w and "PermissionError" in w for w in r.get("warnings", [])), r)
        self.assertNotIn(os.path.join(self.src, "gizli.md"), st["chat_backup"]["manifest"])      # sonraki koşu yeniden dener

    def test_vanished_source_is_silent(self):
        p = self.put("gitti.md", "x")
        plan = P.plan_chat_backup(self.cfg, {})
        os.remove(p)
        self.assertEqual(P._write_changed(plan, self.cfg)[2]["read_err"], [])


class BackdatedLiveFile(_Repo):
    def changed(self, st):
        return [e["src"] for e in P.plan_chat_backup(self.cfg, st["chat_backup"]["manifest"])["changed"]]

    def test_restored_older_mtime_is_backed_up(self):
        self.put("n.md", "ileri tarihli", 2_000_000_000)
        st = {}
        self.assertTrue(P.run_chat_backup(self.cfg, True, st)["ok"])
        self.put("n.md", "geri konan", 1_700_000_000)
        self.assertEqual(self.changed(st), [os.path.join(self.src, "n.md")])
        self.assertTrue(P.run_chat_backup(self.cfg, True, st)["ok"])
        with open(os.path.join(self.repo, self.dst, "n.md")) as f:
            self.assertEqual(f.read(), "geri konan")
        self.assertEqual(self.changed(st), [])

    def test_old_mirror_copy_still_does_not_regress(self):
        self.put("n.md", "yeni", 2_000_000_000)
        st = {}
        self.assertTrue(P.run_chat_backup(self.cfg, True, st)["ok"])
        os.remove(os.path.join(self.src, "n.md"))
        self.src = os.path.join(self.d, "backups", "chat-mirror", "m")
        os.makedirs(self.src)
        self.put("n.md", "eski kopya", 1_700_000_000)
        st["chat_backup"]["manifest"][os.path.join(self.src, "n.md")] = "1:1"      # ayna daha önce de yedeklenmişti
        self.assertEqual(self.changed(st), [])


if __name__ == "__main__":
    unittest.main()
