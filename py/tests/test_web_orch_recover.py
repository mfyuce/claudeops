"""orch (22 Ara inceleme): web yeniden başlayınca yarım koşu sonsuza `working` kalmaz."""
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops.commands import web_orch as w  # noqa: E402


class RecoverTest(unittest.TestCase):
    def run_recover(self, runs, active=None):
        saved = []
        with mock.patch.object(w.orch_store, "list_runs", lambda limit=20: [dict(r) for r in runs]), \
                mock.patch.object(w.orch_store, "save_run", saved.append), \
                mock.patch.object(w, "_ACTIVE_RUN_ID", active):
            w.recover_at_boot()
        return saved

    def test_unfinished_runs_become_failed(self):
        saved = self.run_recover([{"id": "a", "status": "working", "results": [{"seq": 1}]},
                                  {"id": "b", "status": "briefing"}, {"id": "c", "status": "deciding"},
                                  {"id": "d", "status": "done"}, {"id": "e", "status": "needs_human"}])
        self.assertEqual([r["id"] for r in saved], ["a", "b", "c"])
        self.assertEqual({r["status"] for r in saved}, {"failed"})
        self.assertEqual(saved[0]["outcome"]["note"], "interrupted by restart")
        self.assertEqual(saved[0]["results"], [{"seq": 1}])

    def test_run_of_this_process_is_left_alone(self):
        self.assertEqual(self.run_recover([{"id": "a", "status": "working"}], active="a"), [])

    def test_run_owned_by_copsd_is_left_to_copsd(self):
        d = tempfile.mkdtemp(prefix="cops-orch-recover-")
        self.addCleanup(shutil.rmtree, d, True)
        for rid in ("rust", "python"):
            os.mkdir(os.path.join(d, rid))
        open(os.path.join(d, "rust", "copsd.owner"), "w").close()
        with mock.patch.object(w.orch_store, "RUNS_DIR", d):
            saved = self.run_recover([{"id": "rust", "status": "working"}, {"id": "python", "status": "working"}])
        self.assertEqual([r["id"] for r in saved], ["python"])


if __name__ == "__main__":
    unittest.main()
