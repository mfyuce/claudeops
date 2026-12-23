"""orch (22 Ara inceleme): web yeniden başlayınca yarım koşu sonsuza `working` kalmaz."""
import os
import shutil
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops.commands import web_orch as w  # noqa: E402
from claudeops.paths import proc_stat_fields  # noqa: E402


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

    def copsd_run(self, tag, **run):
        d = tempfile.mkdtemp(prefix="cops-orch-recover-")
        self.addCleanup(shutil.rmtree, d, True)
        os.mkdir(os.path.join(d, "rs"))
        with open(os.path.join(d, "rs", "copsd.owner"), "w") as f:
            f.write(tag)
        run = {"id": "rs", "status": "working", "updated_at": time.time(), "worker_timeout": 60.0, **run}
        for p in (mock.patch.object(w.orch_store, "RUNS_DIR", d),
                  mock.patch.object(w.orch_store, "list_runs", lambda limit=20: [dict(run)]),
                  mock.patch.object(w.orch_store, "load_run", lambda rid: dict(run) if rid == "rs" else None),
                  mock.patch.object(w, "_preflight", lambda p: None)):
            p.start()
            self.addCleanup(p.stop)
        return os.path.join(d, "rs", "copsd.cancel")

    LIVE = f"{os.getpid()} {proc_stat_fields(os.getpid())[19]}"

    def test_live_copsd_run_blocks_start_and_takes_cancel(self):
        """`front_force_proxy` sonrası: koşu copsd'de sürer, istek Python'a gelir."""
        for tag in (self.LIVE, "", "bozuk"):
            with self.subTest(tag=tag):
                req = self.copsd_run(tag)
                rid, err = w.start_run([{"role": "worker", "name": "x"}], "g")
                self.assertIsNone(rid)
                self.assertIn("already active (rs)", err)
                self.assertFalse(w.http_cancel({"run_id": "yok"})["ok"])
                self.assertFalse(os.path.exists(req))
                self.assertTrue(w.http_cancel({"run_id": "rs"})["ok"])
                self.assertTrue(os.path.isfile(req))

    def test_finished_stale_or_dead_copsd_run_is_not_live(self):
        for tag, run in ((self.LIVE, {"status": "done"}), (self.LIVE, {"updated_at": time.time() - 9999}),
                         (self.LIVE, {"updated_at": None}), (f"{os.getpid()} 1", {}), ("999999999 1", {})):
            with self.subTest(tag=tag, run=run):
                self.copsd_run(tag, **run)
                self.assertIsNone(w._copsd_live_run())

    def test_run_of_dead_copsd_is_closed_and_not_cancellable(self):
        """Ön kapı tümden kapatılmışsa copsd bir daha açılıp kendi koşusunu kapatamaz."""
        req = self.copsd_run("999999999 1")
        self.assertFalse(w.http_cancel({"run_id": "rs"})["ok"])
        self.assertFalse(os.path.exists(req))
        self.assertEqual([r["status"] for r in self.run_recover([{"id": "rs", "status": "working"}])], ["failed"])


if __name__ == "__main__":
    unittest.main()
