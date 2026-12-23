"""Sohbet yedeği: canlı SQLite dosyası (copilot data.db, codex memories_1.sqlite) `-wal`deki yazımlarla birlikte yedeklenir."""
import os
import sqlite3
import tempfile
import unittest
from unittest import mock

from claudeops import chat_dump, periodic


class LiveDbTests(unittest.TestCase):
    def setUp(self):
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        self.d = td.name
        self.db = os.path.join(self.d, "data.db")
        self.c = sqlite3.connect(self.db)
        self.addCleanup(self.c.close)
        self.c.execute("pragma journal_mode=wal")
        self.c.execute("pragma wal_autocheckpoint=0")
        self.add("eski")
        self.c.execute("pragma wal_checkpoint(truncate)")

    def add(self, v):
        self.c.execute("create table if not exists t(v)")
        self.c.execute("insert into t values(?)", (v,))
        self.c.commit()

    def plan(self, manifest, src=None, kind="mem"):
        with mock.patch.object(periodic, "_local_sources", return_value=[(src or self.db, "memory/h/copilot/data", kind)]):
            return periodic.plan_chat_backup({}, manifest)["changed"]

    def upload(self, files, rc=0):
        """rclone taklidi: gönderilen dosyayı `up/`a kopyalar, içeriğini döndürür."""
        got = {}

        def fake(argv, **_k):
            with open(argv[2], "rb") as f:
                got[argv[3].split("/repo-disi/")[1]] = f.read()
            return mock.Mock(returncode=rc, stderr="")
        with mock.patch("subprocess.run", fake):
            bad = chat_dump.upload_files("r:x", files)
        return bad, got

    def rows(self, blob):
        p = os.path.join(self.d, "geri.sqlite")
        with open(p, "wb") as f:
            f.write(blob)
        c = sqlite3.connect(p)
        try:
            return [r[0] for r in c.execute("select v from t")]
        finally:
            c.close()

    def test_write_that_only_reached_the_wal_is_planned(self):
        first = self.plan({})
        self.assertEqual(len(first), 1)
        done = {self.db: first[0]["sig"], "dest:" + first[0]["dest"]: str(int(first[0]["mt"]))}
        self.assertEqual(self.plan(done), [])
        os.utime(self.db, (1000, 1000))
        done = {self.db: self.plan({})[0]["sig"]}
        self.add("yeni")                                        # yalnız -wal büyür
        self.assertEqual([e["src"] for e in self.plan(done)], [self.db])

    def test_live_copy_with_fresh_wal_beats_newer_looking_mirror(self):
        mirror = os.path.join(self.d, "ayna", "data.db")
        os.makedirs(os.path.dirname(mirror))
        with open(self.db, "rb") as a, open(mirror, "wb") as b:
            b.write(a.read())
        os.utime(self.db, (1000, 1000))
        os.utime(mirror, (2000, 2000))
        self.add("yeni")
        src = [(p, "memory/h/copilot/data", "mem") for p in (mirror, self.db)]
        with mock.patch.object(periodic, "_local_sources", return_value=src):
            got = periodic.plan_chat_backup({}, {})["changed"]
        self.assertEqual([e["src"] for e in got], [self.db])

    def test_wal_next_to_its_db_is_not_a_separate_upload(self):
        """Ayrı yüklenen -wal, bütünleşik kopyanın yanına geri konursa eski sayfaları üstüne oynatır."""
        self.add("yeni")
        lone = os.path.join(self.d, "tek.sqlite-wal")
        with open(lone, "wb") as f:
            f.write(b"\0w")
        for kind in ("mem", "raw"):
            names = {os.path.basename(e["src"]) for e in self.plan({}, self.d, kind)}
            self.assertNotIn("data.db-wal", names, kind)
            self.assertLessEqual({"data.db", "tek.sqlite-wal"}, names, kind)

    def test_uploaded_copy_contains_wal_rows(self):
        self.add("yeni")
        before = sorted(os.listdir(self.d))
        bad, got = self.upload([(self.db, "memory/h/copilot/data/data.db")])
        self.assertEqual(bad, {})
        self.assertEqual(self.rows(got["memory/h/copilot/data/data.db"]), ["eski", "yeni"])
        self.assertEqual(sorted(set(os.listdir(self.d)) - {"geri.sqlite"}), before)

    def test_other_files_are_sent_as_is(self):
        p = os.path.join(self.d, "Thumbs.db")
        with open(p, "wb") as f:
            f.write(b"sqlite degil")
        idle = os.path.join(self.d, "idle.db")                 # WAL kipinde, kimse açık tutmuyor
        c = sqlite3.connect(idle)
        c.execute("pragma journal_mode=wal")
        c.execute("create table t(v)")
        c.close()
        bad, got = self.upload([(p, "a/Thumbs.db"), (idle, "a/idle.db")])
        self.assertEqual((bad, got["a/Thumbs.db"]), ({}, b"sqlite degil"))
        with open(idle, "rb") as f:
            self.assertEqual(got["a/idle.db"], f.read())
        self.assertFalse(os.path.exists(idle + "-shm"))        # kaynağın yanına dosya bırakılmaz

    def test_unreadable_live_db_is_retried_not_sent_without_wal(self):
        self.add("yeni")
        with mock.patch.object(chat_dump, "_ro", side_effect=sqlite3.OperationalError("database is locked")):
            bad, got = self.upload([(self.db, "a/data.db")])
        self.assertIn("locked", bad[self.db])
        self.assertEqual(got, {})

    def test_corrupt_db_without_wal_is_still_backed_up_raw(self):
        p = os.path.join(self.d, "bozuk.db")
        with open(p, "wb") as f:
            f.write(b"SQLite format 3\0veri")
        bad, got = self.upload([(p, "a/bozuk.db")])
        self.assertEqual((bad, got), ({}, {"a/bozuk.db": b"SQLite format 3\0veri"}))


if __name__ == "__main__":
    unittest.main()
