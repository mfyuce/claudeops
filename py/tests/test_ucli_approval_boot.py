"""Açılış kurtarması canlı bir sürdürme varken koşmaz (`KillMode=process`: sürdürme çocuğu panel restart'ından sağ çıkar).
Rust eşi: `real/boot.rs`. Süreçler sahte `/proc` ağacıdır; gerçek süreç yok."""
import inspect
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import diaglog, ucli_approval  # noqa: E402
from claudeops.commands import web  # noqa: E402


class BootRecovery(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.proc = os.path.join(d.name, "proc")
        os.makedirs(os.path.join(self.proc, "self"))        # sayısal olmayan giriş sayılmaz
        self.log = mock.Mock()
        for p in (mock.patch.object(ucli_approval, "ROOT", os.path.join(d.name, "ucli_approval")),
                  mock.patch.object(diaglog, "diag_log", self.log)):
            p.start()
            self.addCleanup(p.stop)
        ucli_approval.register("k1", "/c", "", ["/bin/ucli"])
        ucli_approval.set_state("k1", "suspended")
        self.assertIsNotNone(ucli_approval.begin_resume("k1"))

    def process(self, pid, *argv):
        os.makedirs(os.path.join(self.proc, str(pid)))
        with open(os.path.join(self.proc, str(pid), "cmdline"), "wb") as f:
            f.write(b"".join(a.encode() + b"\0" for a in argv))

    def boot(self, **kw):
        return ucli_approval._recover_at_boot(proc_root=self.proc, **kw)

    def state(self):
        return ucli_approval.get("k1")["state"]

    def test_live_resume_skips_recovery(self):
        self.process(42, "/bin/ucli", "--resume-approval", "a1")
        self.process(7, "/bin/ucli", "--resume-approval=a2")
        self.assertEqual(self.boot(), 0)
        self.assertEqual(self.state(), "resuming")
        self.log.assert_called_once_with("ucli_approval_recover_skipped", reason="live_resume", pids=[7, 42])

    def test_no_live_resume_recovers(self):
        self.process(42, "/bin/ucli", "--resume-approval-x", "a1")
        os.makedirs(os.path.join(self.proc, "43"))           # okunurken biten süreç (cmdline yok)
        self.assertEqual(self.boot(), 1)
        self.assertEqual(self.state(), "suspended")
        self.log.assert_not_called()

    def test_other_users_process_is_not_counted(self):
        self.process(42, "/bin/ucli", "--resume-approval", "a1")
        self.assertEqual(self.boot(uid=os.getuid() + 1), 1)
        self.assertEqual(self.state(), "suspended")

    def test_unreadable_process_list_skips_recovery(self):
        self.assertEqual(ucli_approval._recover_at_boot(proc_root=os.path.join(self.proc, "yok")), 0)
        self.assertEqual(self.state(), "resuming")
        self.log.assert_called_once_with("ucli_approval_recover_skipped", reason="proc_unreadable",
                                         error="FileNotFoundError")

    def test_unreadable_cmdline_skips_recovery(self):
        os.makedirs(os.path.join(self.proc, "42", "cmdline"))
        self.assertEqual(self.boot(), 0)
        self.assertEqual(self.state(), "resuming")
        self.log.assert_called_once_with("ucli_approval_recover_skipped", reason="proc_unreadable",
                                         error="IsADirectoryError")

    def test_panel_startup_uses_the_guarded_recovery(self):
        src = inspect.getsource(web)
        self.assertIn("_ua_boot._recover_at_boot()", src)
        self.assertNotIn("_ua_boot.recover_resuming()", src)


if __name__ == "__main__":
    unittest.main()
