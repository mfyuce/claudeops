"""orch_store: save_run id doğrulaması, bozuk taslak yedeği, run_dir traversal."""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import orch_store  # noqa: E402


class OrchStoreHardeningTest(unittest.TestCase):
    def setUp(self):
        d = tempfile.mkdtemp()
        self._old = (orch_store.ORCH_DIR, orch_store.RUNS_DIR, orch_store.DRAFT_JSON)
        orch_store.ORCH_DIR = d
        orch_store.RUNS_DIR = os.path.join(d, "runs")
        orch_store.DRAFT_JSON = os.path.join(d, "draft.json")

    def tearDown(self):
        orch_store.ORCH_DIR, orch_store.RUNS_DIR, orch_store.DRAFT_JSON = self._old

    def test_save_run_missing_id_is_valueerror(self):
        for bad in ({}, {"id": None}, {"id": "../x"}, {"id": 5}):
            with self.assertRaises(ValueError):
                orch_store.save_run(bad)

    def test_run_dir_rejects_traversal(self):
        for bad in ("", "../x", "a/b"):
            with self.assertRaises(ValueError):
                orch_store.run_dir(bad)
        self.assertTrue(orch_store.run_dir("r1").endswith("r1"))

    def test_corrupt_draft_backed_up(self):
        open(orch_store.DRAFT_JSON, "w").write("{bozuk")
        self.assertEqual(orch_store.load_draft(), [])
        self.assertEqual(open(orch_store.DRAFT_JSON + ".corrupt").read(), "{bozuk")
        self.assertEqual(orch_store.load_draft(), [])


if __name__ == "__main__":
    unittest.main()
