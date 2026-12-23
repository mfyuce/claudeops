"""K1 kapısı (TBD#488): bayrak `rust` iken Python HİÇBİR motor girişinde çalışmaz; kilidi başka süreç (Rust) tutuyorsa atlar."""
import fcntl
import json
import os
import pathlib
import unittest
from unittest import mock

from steward_testlib import _Tmp
from claudeops import settings, steward as sw, steward_engine as se
from claudeops.commands import web_steward as ws


class EngineGateTest(_Tmp):
    def _flag(self, sid, engine):
        s = settings.load_settings()
        blk = (s.setdefault("steward", {}) if sid == "default" else s.setdefault("stewards", {}).setdefault(sid, {}))
        blk["engine"] = engine
        with open(settings.SETTINGS_JSON, "w") as f:
            json.dump(s, f)

    def _hold_ex(self, sid):
        root = sw.paths_for(sid).root
        os.makedirs(root, exist_ok=True)
        fd = os.open(os.path.join(root, ".engine.lock"), os.O_RDWR | os.O_CREAT, 0o600)
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        self.addCleanup(os.close, fd)

    def test_default_is_python_and_takes_shared_lock(self):
        self.assertEqual(se.engine_of("default"), "python")
        with se.python_gate("default") as ok:
            self.assertTrue(ok)
            fd = os.open(os.path.join(sw.paths_for("default").root, ".engine.lock"), os.O_RDWR)
            with self.assertRaises(OSError):                      # Python içerdeyken Rust EX alamaz
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            os.close(fd)

    def test_flag_rust_blocks_every_entry_even_with_free_lock(self):
        for sid in ("default", "iso"):
            self._flag(sid, "rust")
            with se.python_gate(sid) as ok:
                self.assertFalse(ok)                              # Rust öldü (kilit serbest): Python yine devralmaz
            with mock.patch.object(ws, "_tick_once_inner", side_effect=AssertionError("tick")), \
                    mock.patch.object(ws, "_passive_scan_inner", side_effect=AssertionError("scan")), \
                    mock.patch.object(ws, "_shutdown_tick_inner", side_effect=AssertionError("shutdown")), \
                    mock.patch.object(ws, "_persist_retry_step_inner", side_effect=AssertionError("persist")):
                self.assertEqual(ws.tick_once("manual", sid)["skipped"], "engine")
                self.assertEqual(ws.passive_scan(sid)["skipped"], "engine")
                self.assertIsNone(ws.shutdown_tick(sid))
                ws._persist_retry_step(sid)
            self.assertEqual(ws.http_post("/api/steward/tick", {"steward": sid}).get("error"), "engine_rust")

    def test_panic_switch_works_when_default_is_on_rust(self):
        self._flag("default", "rust")
        self.addCleanup(sw.set_panic, False)
        self.assertEqual(ws.http_post("/api/steward/panic", {"on": True}), {"ok": True, "panic": True})
        self.assertTrue(sw.panic_active())
        self.assertEqual(ws.http_post("/api/steward/panic", {"on": False}), {"ok": True, "panic": False})

    def test_question_page_answer_writes_nothing_when_identity_is_on_rust(self):
        for sid in ("default", "iso"):
            self._flag(sid, "rust")
            q = sw.add_question("p", "hangi yol?", paths=sid)
            root = sw.paths_for(sid).root

            def snap():
                return {f.name: f.read_bytes() for f in pathlib.Path(root).iterdir() if f.is_file()}
            before = snap()
            # yazım geçici hatayla kalsa `persist_retry` kuyruğuna girerdi
            with mock.patch.object(ws, "_persist_retryable", return_value=True):
                status, page = ws.http_question_page(q.id, q.key, False, {"answer": "B yolu"}, sid)
                self.assertNotIn("persist_retry", sw.load_state(sw.paths_for(sid)))
                self.assertEqual(snap(), before)
                self.assertEqual(status, 503)
                self.assertIn("KAYDEDİLMEDİ", page)
                self.assertEqual(ws.http_question_page(q.id, q.key, False, None, sid)[0], 200)     # sayfa okunur kalır
                self._flag(sid, "python")
                self.assertEqual(ws.http_question_page(q.id, q.key, False, {"answer": "B yolu"}, sid)[0], 200)
            self.assertEqual(sw.find_question(q.id, sid).answer, "B yolu")
            self.assertIn(q.id, sw.load_state(sw.paths_for(sid))["persist_retry"])

    def test_exclusive_lock_held_blocks_python_even_if_flag_python(self):
        self._hold_ex("default")
        with se.python_gate("default") as ok:
            self.assertFalse(ok)
        with mock.patch.object(ws, "_tick_once_inner", side_effect=AssertionError("tick")):
            self.assertEqual(ws.tick_once("manual")["skipped"], "engine")

    def test_handover_back_to_python(self):
        self._flag("default", "rust")
        self._flag("default", "python")
        with se.python_gate("default") as ok:
            self.assertTrue(ok)

    def test_broken_settings_fall_back_to_python(self):
        with open(settings.SETTINGS_JSON, "w") as f:
            f.write("{bozuk")
        self.assertEqual(se.engine_of("default"), "python")


if __name__ == "__main__":
    unittest.main()
