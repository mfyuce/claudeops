"""22 Ara opus inceleme 8: scratch_cargo_idle_days doğrulaması, front --internal loopback, instances bozuk kayıt."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import periodic as P  # noqa: E402
from claudeops import instances as inst  # noqa: E402
from claudeops.commands import front_cmd as fc  # noqa: E402


class Round2Tests(unittest.TestCase):
    def test_scratch_cargo_idle_days_validated(self):
        for bad in ("abc", -1, 0):
            with self.assertRaises(ValueError):
                P._validate({"scratch_cargo_idle_days": bad})
        P._validate({"scratch_cargo_idle_days": 2})

    def test_internal_address_must_be_loopback(self):
        fc._parse_internal("127.0.0.1:28765")
        for bad in ("0.0.0.0:28765", "192.168.1.5:28765"):
            with self.assertRaises(ValueError):
                fc._parse_internal(bad)

    def test_corrupt_instance_record_does_not_crash_scans(self):
        recs = {"ok": {"cli": "x", "model": "m1", "blueprint": "old"}, "bad": 5}
        import types
        holder = {}
        orig = inst._mutate
        inst._mutate = lambda fn: fn(recs)
        try:
            self.assertEqual(inst.rename_blueprint("old", "new"), 1)
            inst.mark_models_gone({"x": {"m2"}})
        finally:
            inst._mutate = orig
        self.assertEqual(recs["ok"]["blueprint"], "new")
        self.assertTrue(recs["ok"].get("model_gone"))


if __name__ == "__main__":
    unittest.main()
