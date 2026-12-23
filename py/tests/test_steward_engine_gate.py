"""K1 kapısı (TBD#488): bayrak `rust` iken Python HİÇBİR motor girişinde çalışmaz; kilidi başka süreç (Rust) tutuyorsa atlar."""
import fcntl
import json
import os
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
