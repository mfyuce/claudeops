"""remote_desktop: daemon ortamında DISPLAY/XAUTHORITY tamamlama + daemon günlüğü (3 Ara 2026 reboot sonrası "Connection lost" hatası).
Gerçek Popen/systemctl/ağ YOK; tüm dosyalar geçici dizinde (gerçek ~/.claude/claudeops'a dokunmaz)."""
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from claudeops import remote_desktop as rd  # noqa: E402


class _Base(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.d = t.name
        self.sockdir = os.path.join(self.d, "x11")
        os.mkdir(self.sockdir)
        for p in (mock.patch.object(rd, "CLAUDEOPS_DIR", self.d),
                  mock.patch.object(rd, "PID_FILE", os.path.join(self.d, "rd.pid")),
                  mock.patch.object(rd, "TOKEN_FILE", os.path.join(self.d, "rd.token")),
                  mock.patch.object(rd, "X11_SOCKET_DIR", self.sockdir),
                  mock.patch.object(rd, "_token", None), mock.patch.object(rd, "_proc", None),
                  mock.patch.object(rd, "_port", None), mock.patch.object(rd, "_adopted_pid", None)):
            p.start()
            self.addCleanup(p.stop)

    def _env(self, **kw):
        base = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "XAUTHORITY")}
        base.update(kw)
        return mock.patch.dict(os.environ, base, clear=True)


class ChildEnvTest(_Base):
    def test_present_values_untouched(self):
        with self._env(DISPLAY=":7", XAUTHORITY="/x/auth"), \
                mock.patch.object(rd, "_systemd_user_env", return_value={"DISPLAY": ":1", "XAUTHORITY": "/other"}) as se:
            env = rd._child_env("tok")
        self.assertEqual((env["DISPLAY"], env["XAUTHORITY"], env["UZAKGOZ_TOKEN"]), (":7", "/x/auth", "tok"))
        se.assert_not_called()

    def test_missing_filled_from_systemd(self):
        with self._env(), mock.patch.object(rd, "_systemd_user_env", return_value={"DISPLAY": ":1", "XAUTHORITY": "/run/gdm/Xa"}):
            env = rd._child_env("tok")
        self.assertEqual((env["DISPLAY"], env["XAUTHORITY"]), (":1", "/run/gdm/Xa"))

    def test_only_xauthority_missing_keeps_display(self):
        with self._env(DISPLAY=":7"), mock.patch.object(rd, "_systemd_user_env", return_value={"DISPLAY": ":1", "XAUTHORITY": "/a"}):
            env = rd._child_env("tok")
        self.assertEqual((env["DISPLAY"], env["XAUTHORITY"]), (":7", "/a"))

    def test_show_environment_parsed_failures_ignored(self):
        out = "LANG=tr_TR.UTF-8\nDISPLAY=:1\nXAUTHORITY=/run/user/1000/gdm/Xauthority\nPATH=/bin\n"
        with mock.patch.object(rd.subprocess, "run", return_value=mock.Mock(returncode=0, stdout=out)) as run:
            self.assertEqual(rd._systemd_user_env(), {"DISPLAY": ":1", "XAUTHORITY": "/run/user/1000/gdm/Xauthority"})
        self.assertEqual(run.call_args[0][0], ["systemctl", "--user", "show-environment"])
        self.assertLessEqual(run.call_args.kwargs["timeout"], 5)
        with mock.patch.object(rd.subprocess, "run", side_effect=FileNotFoundError):
            self.assertEqual(rd._systemd_user_env(), {})
        with mock.patch.object(rd.subprocess, "run", side_effect=subprocess.TimeoutExpired("systemctl", 3)):
            self.assertEqual(rd._systemd_user_env(), {})
        with mock.patch.object(rd.subprocess, "run", return_value=mock.Mock(returncode=1, stdout="DISPLAY=:1\n")):
            self.assertEqual(rd._systemd_user_env(), {})

    def test_x_socket_fallback(self):
        for n in ("X10", "X2", "Xfoo", "other"):
            open(os.path.join(self.sockdir, n), "w").close()
        with self._env(), mock.patch.object(rd, "_systemd_user_env", return_value={}):
            env = rd._child_env("tok")
        self.assertEqual(env["DISPLAY"], ":2")          # sayısal olarak en küçük
        self.assertNotIn("XAUTHORITY", env)

    def test_nothing_anywhere(self):
        with self._env(), mock.patch.object(rd, "_systemd_user_env", return_value={}):
            env = rd._child_env("tok")
        self.assertNotIn("DISPLAY", env)


class StartTest(_Base):
    def _start(self, popen, port_open=(False, True), **envkw):
        with self._env(**envkw), \
                mock.patch.object(rd, "uzakgoz_config", return_value={"dir": "", "bin": "/bin/true", "port": 9123}), \
                mock.patch.object(rd, "_adopt_if_orphaned"), mock.patch.object(rd, "_port_open", side_effect=list(port_open) + [True] * 50), \
                mock.patch.object(rd, "_systemd_user_env", return_value={"DISPLAY": ":1"} if envkw.get("sd") else {}), \
                mock.patch.object(rd.subprocess, "Popen", popen):
            return rd.start()

    def test_no_display_refuses_without_spawn(self):
        popen = mock.Mock()
        res = self._start(popen)
        self.assertFalse(res["ok"])
        self.assertIn("DISPLAY", res["error"])
        popen.assert_not_called()
        self.assertFalse(os.path.exists(os.path.join(self.d, "rd.token")))      # token da yazılmadı

    def test_env_passed_to_daemon_and_log_file_0600(self):
        proc = mock.Mock(pid=4242)
        proc.poll.return_value = None
        popen = mock.Mock(return_value=proc)
        res = self._start(popen, DISPLAY=":5")
        self.assertTrue(res["ok"])
        kw = popen.call_args.kwargs
        self.assertEqual(kw["env"]["DISPLAY"], ":5")
        self.assertEqual(kw["env"]["UZAKGOZ_TOKEN"], rd._token)
        self.assertIsInstance(kw["stdout"], int)                    # günlük fd'si, DEVNULL değil
        self.assertEqual(kw["stderr"], subprocess.STDOUT)
        self.assertNotIn(rd._token, " ".join(popen.call_args[0][0]))
        log = os.path.join(self.d, rd.LOG_NAME)
        self.assertEqual(stat.S_IMODE(os.stat(log).st_mode), 0o600)

    def test_daemon_dies_error_has_log_tail(self):
        log = os.path.join(self.d, rd.LOG_NAME)
        with open(log, "w") as f:
            f.write("eski koşudan satır\n")

        proc = mock.Mock(pid=4242, returncode=1)

        def fake_popen(argv, **kw):
            os.write(kw["stdout"], b"l1\nl2\nl3\nXOpenDisplay failed: cannot open display\n")
            return proc

        proc.poll.return_value = 1
        res = self._start(fake_popen, DISPLAY=":1")
        self.assertFalse(res["ok"])
        self.assertIn("hemen çöktü", res["error"])
        self.assertIn("XOpenDisplay failed", res["error"])
        self.assertNotIn("eski koşudan", res["error"])              # yalnız bu koşunun çıktısı
        self.assertNotIn("l1", res["error"])                        # son 3 satır
        self.assertIsNone(rd._proc)
        self.assertIsNone(rd._token)

    def test_log_rotated_when_large(self):
        log = os.path.join(self.d, rd.LOG_NAME)
        with open(log, "wb") as f:
            f.write(b"x" * (rd.LOG_MAX_BYTES + 1))
        fd, off = rd._open_log()
        os.close(fd)
        self.assertEqual(off, 0)
        self.assertTrue(os.path.exists(log + ".1"))
        self.assertEqual(os.stat(log).st_size, 0)


if __name__ == "__main__":
    unittest.main()
