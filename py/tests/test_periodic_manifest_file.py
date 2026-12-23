"""`chat_backup` manifesti `periodic_state.json` içinde değil ayrı dosyada (18 MB her `load_state`te okunuyordu).
Güvenlik: bozuk dosyada iş KOŞMAZ (boş manifest eski ayna kopyasını yeni sürümün üstüne yazdırabilir), yazılamazsa durumda kalır."""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from claudeops import periodic as P  # noqa: E402


class ManifestFileTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.state = os.path.join(tmp.name, "periodic_state.json")
        self.manifest = os.path.join(tmp.name, "periodic_manifest.json")
        self.seen = []
        self.add = {}

        def runner(cfg, apply, state):
            m = dict((state.get("chat_backup") or {}).get("manifest") or {})
            self.seen.append(dict(m))
            m.update(self.add)
            state.setdefault("chat_backup", {})["manifest"] = m
            return {"ok": True, "msg": "tamam"}

        for p in (mock.patch.object(P, "STATE_JSON", self.state),
                  mock.patch.object(P, "MANIFEST_JSON", self.manifest),
                  mock.patch.dict(P.JOBS, {"chat_backup": P.Job("chat_backup", P.DEFAULT_CHAT_BACKUP, runner)}),
                  mock.patch.object(P, "load_config", lambda: {"chat_backup": dict(P.DEFAULT_CHAT_BACKUP)}),
                  mock.patch.object(P, "_acquire_proc_lock", lambda light: os.open(os.devnull, os.O_RDONLY)),
                  mock.patch.object(P, "_notify_failure", lambda *a: None),
                  mock.patch.object(P, "diag_log", lambda *a, **k: None),
                  mock.patch.object(P._metrics_push, "push_job", lambda *a: None)):
            p.start()
            self.addCleanup(p.stop)

    def _read(self, path):
        with open(path, encoding="utf-8") as f:
            return json.load(f)

    def _write(self, path, text):
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)

    def test_manifest_is_stored_outside_state_and_read_back(self):
        self.add = {"/a": "1:2"}
        self.assertTrue(P.run_job("chat_backup")["ok"])
        self.assertNotIn("manifest", self._read(self.state)["chat_backup"])
        self.assertEqual(self._read(self.manifest), {"/a": "1:2"})
        self.assertEqual(os.stat(self.manifest).st_mode & 0o777, 0o600)
        self.add = {}
        P.run_job("chat_backup")
        self.assertEqual(self.seen[-1], {"/a": "1:2"})

    def test_legacy_manifest_in_state_wins_and_moves_out(self):
        self._write(self.manifest, json.dumps({"/eski": "1:1"}))
        self._write(self.state, json.dumps({"chat_backup": {"manifest": {"/yeni": "2:2"}}, "x": {"last_ok": True}}))
        P.run_job("chat_backup")
        self.assertEqual(self.seen[-1], {"/yeni": "2:2"})
        self.assertEqual(self._read(self.manifest), {"/yeni": "2:2"})
        st = self._read(self.state)
        self.assertNotIn("manifest", st["chat_backup"])
        self.assertEqual(st["x"], {"last_ok": True})

    def test_corrupt_manifest_file_stops_the_job_and_is_not_overwritten(self):
        for bad in ("{yarım", "[1]"):
            self._write(self.manifest, bad)
            res = P.run_job("chat_backup")
            self.assertFalse(res["ok"], bad)
            self.assertIn("manifest", res["msg"])
            self.assertEqual(self.seen, [])
            with open(self.manifest, encoding="utf-8") as f:
                self.assertEqual(f.read(), bad)

    def test_unwritable_manifest_file_keeps_manifest_in_state(self):
        self.add = {"/a": "1:2"}
        real = P.atomic_write_text

        def failing(path, text, **kw):
            if path == self.manifest:
                raise OSError("disk dolu")
            return real(path, text, **kw)

        with mock.patch.object(P, "atomic_write_text", failing):
            P.run_job("chat_backup")
        self.assertEqual(self._read(self.state)["chat_backup"]["manifest"], {"/a": "1:2"})
        self.assertFalse(os.path.exists(self.manifest))

    def test_dry_run_reads_manifest_but_writes_nothing(self):
        self._write(self.manifest, json.dumps({"/a": "1:2"}))
        P.run_job("chat_backup", apply=False)
        self.assertEqual(self.seen[-1], {"/a": "1:2"})
        self.assertFalse(os.path.exists(self.state))


if __name__ == "__main__":
    unittest.main()
