"""F10-2 (DB'ye yazılamayan belge süreç bitince kaybolmasın) ve F10-8 (`cops db import` etkisiz kalmasın). Geçici dizin; canlı durum yok."""
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
sys.path.insert(0, ROOT)
from claudeops import statedocs as sd, store as S  # noqa: E402


class _Dir(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cops-f10-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.path = os.path.join(self.d, "hosts.json")
        self.mark = self.path + ".dirty"

    def py(self, code):
        """Ayrı süreç: `code` içinde sd, P (hosts.json yolu) hazır."""
        env = dict(os.environ, CLAUDEOPS_DIR=self.d, CLAUDEOPS_STORE_BACKEND="db", PYTHONPATH=ROOT,
                   CLAUDEOPS_DIAG_LOG=os.path.join(self.d, "diag.log"))
        env.pop("CLAUDEOPS_DB_URL", None)
        r = subprocess.run([sys.executable, "-c", "import json\nfrom claudeops import statedocs as sd, store as S\n"
                            f"P={self.path!r}\n" + code], env=env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()


class DirtyAcrossProcesses(_Dir):
    def lock(self):
        c = sqlite3.connect(os.path.join(self.d, "claudeops.db"), isolation_level=None)
        self.addCleanup(c.close)
        c.execute("BEGIN IMMEDIATE")
        return c

    def test_second_process_reads_value_written_under_lock(self):
        self.py("sd.write_json('hosts', P, ['old'])")
        c = self.lock()
        self.py("sd.write_json('hosts', P, ['new'])")
        c.execute("ROLLBACK")
        self.assertTrue(os.path.exists(self.mark))
        self.assertEqual(self.py("print(sd.read_json('hosts', P))"), "['new']")
        self.assertFalse(os.path.exists(self.mark))
        self.assertEqual(self.py("print(S.default_store().get_doc('hosts'))"), "['new']")


class DirtyMark(_Dir):
    def setUp(self):
        super().setUp()
        self.st = S.Store(os.path.join(self.d, "t.db"))
        self.addCleanup(self.st.close)
        for p in (mock.patch.dict(os.environ, {"CLAUDEOPS_STORE_BACKEND": "db", "CLAUDEOPS_DIAG_LOG": os.path.join(self.d, "diag.log")}),
                  mock.patch.object(S, "default_store", lambda: self.st), mock.patch("claudeops.paths.CLAUDEOPS_DIR", self.d),
                  mock.patch.object(sd, "_DIRTY", set())):
            p.start()
            self.addCleanup(p.stop)
        sd.write_json("hosts", self.path, ["old"])

    def fail_write(self, v):
        with mock.patch.object(self.st, "set_doc", side_effect=RuntimeError("locked")):
            sd.write_json("hosts", self.path, v)

    def test_newer_db_value_beats_stale_mark(self):
        """İzden sonra başka yazar (izi bilmeyen süreç de olabilir) DB'ye yazdıysa eski dosya onu ezmez."""
        self.fail_write(["new"])
        self.assertIsNone(sd._db_stamp("hosts", self.path))
        time.sleep(0.02)
        self.st.set_doc("hosts", ["newest"])
        self.assertEqual(sd.read_json("hosts", self.path), ["newest"])
        self.assertFalse(os.path.exists(self.mark))
        self.assertEqual(self.st.get_doc("hosts"), ["newest"])

    def test_successful_write_clears_mark(self):
        self.fail_write(["new"])
        sd.write_json("hosts", self.path, ["next"])
        self.assertFalse(os.path.exists(self.mark))
        self.assertEqual(sd.read_json("hosts", self.path), ["next"])

    def test_corrupt_file_keeps_mark_and_db_value(self):
        self.fail_write(["new"])
        with open(self.path, "w") as f:
            f.write("{bozuk")
        self.assertEqual(sd.read_json("hosts", self.path), ["old"])
        self.assertTrue(os.path.exists(self.mark))

    def test_unwritable_mark_falls_back_to_memory(self):
        with mock.patch.object(sd.atomic_json, "atomic_write_text", side_effect=OSError("dolu")):
            self.fail_write(["new"])
        self.assertIn("hosts", sd._DIRTY)
        self.assertEqual(sd.read_json("hosts", self.path), ["new"])
        self.assertNotIn("hosts", sd._DIRTY)


class ImportTakesEffect(_Dir):
    def run_import(self, data):
        f = os.path.join(self.d, "e.json")
        with open(f, "w") as fh:
            json.dump(data, fh)
        return self.py("from types import SimpleNamespace as N\nfrom claudeops.commands import db_cmd\n"
                       f"raise SystemExit(db_cmd.run(N(dcmd='import', file={f!r}, apply=True)))")

    def test_roster_and_settings_survive_the_next_read(self):
        for n, t in (("roster.tsv", "eski\t/e\n"), ("settings.json", '{"k": "eski"}')):
            with open(os.path.join(self.d, n), "w") as f:
                f.write(t)
        self.py("sd.write_json('hosts', P, ['eski'])")
        out = self.run_import({"format": 1, "docs": {"settings": {"k": "yeni"}, "hosts": ["yeni"]}, "tsv": {"roster.tsv": "yeni\t/y\n"}})
        self.assertIn("dosyaya yazıldı: 3", out)
        got = self.py("import os\nR=os.path.join(os.path.dirname(P),'roster.tsv')\nsd.shadow_tsv(R)\n"
                      "print(json.dumps([sd.read_json('settings', P.replace('hosts','settings')), sd.read_json('hosts', P), open(R).read(),"
                      " S.default_store().tsv_text('roster.tsv')]))")
        self.assertEqual(json.loads(got), [{"k": "yeni"}, ["yeni"], "yeni\t/y\n", "yeni\t/y\n"])
        baks = [x for x in os.listdir(os.path.join(self.d, "backups")) if x.startswith("files.before-import-")]
        self.assertEqual(len(baks), 1)
        with open(os.path.join(self.d, "backups", baks[0], "roster.tsv")) as f:
            self.assertEqual(f.read(), "eski\t/e\n")

    def test_import_is_all_or_nothing(self):
        st = S.Store(os.path.join(self.d, "x.db"))
        self.addCleanup(st.close)
        st.set_doc("a", 1)
        with self.assertRaises(ValueError):
            st.import_all({"format": 1, "docs": {"a": 2}, "logs": {"s": [["bozuk", {}]]}})
        self.assertEqual(st.get_doc("a"), 1)

    def test_escaping_name_is_reported_not_written(self):
        from claudeops.commands import db_cmd
        base = os.path.join(self.d, "b")
        os.makedirs(base)
        done, bad = db_cmd.import_files({"docs": {"../x": 1}, "tsv": {"../r.tsv": "a"}}, base, os.path.join(self.d, "bak"))
        self.assertEqual((done, [n for n, _ in bad]), ([], ["../x", "../r.tsv"]))
        self.assertFalse(os.path.exists(os.path.join(self.d, "x.json")))


if __name__ == "__main__":
    unittest.main()
