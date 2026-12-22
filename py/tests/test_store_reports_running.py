"""store_reports: biten koşu (rapor `<ts>.md` var) kopyalanır, çalışan koşunun yarım .io/.usage günlüğü kopyalanmaz; izin korunur."""
import os
import stat
import sys
import tempfile
import unittest
from types import SimpleNamespace as NS
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops.commands import web_review as wr  # noqa: E402


class StoreRunningTest(unittest.TestCase):
    def test_running_run_logs_skipped_and_mode_kept(self):
        tmp = os.path.realpath(tempfile.mkdtemp())
        src, store = os.path.join(tmp, "src"), os.path.join(tmp, "store")
        os.makedirs(store)
        done, run = os.path.join(src, "p", "m", "x", "e", "20261222100000"), os.path.join(src, "p", "m", "x", "e", "20261222110000")
        for d, ts in ((done, "20261222100000"), (run, "20261222110000")):
            os.makedirs(d)
            open(os.path.join(d, f"{ts}.usage.jsonl"), "w").write("{}\n")
        open(os.path.join(done, "20261222100000.md"), "w").write("rapor")      # yalnız biten koşunun raporu var
        os.chmod(os.path.join(done, "20261222100000.usage.jsonl"), 0o600)
        cfg = NS(sid="s", review_store_dir=store)
        with mock.patch.object(wr.sw, "_pp", lambda sid: NS(reviews=src)), mock.patch.object(wr.rs, "dest_guard", lambda p: (True, "")), \
                mock.patch.object(wr.sw, "log_event", lambda *a, **k: None):
            copied = wr.store_reports(cfg)
        names = sorted(os.path.basename(c) for c in copied)
        self.assertIn("20261222100000.usage.jsonl", names)
        self.assertNotIn("20261222110000.usage.jsonl", names)
        dst = os.path.join(store, "reviews", os.path.relpath(os.path.join(done, "20261222100000.usage.jsonl"), src))
        self.assertEqual(stat.S_IMODE(os.stat(dst).st_mode), 0o600)


if __name__ == "__main__":
    unittest.main()
