"""Durdur, elle açılmış tmux oturumunu adı claude'un başlığıyla aynı diye kapatmaz; panelin claude için açtığı oturumu eskisi
gibi tümüyle kapatır (30 Ara). Gerçek tmux (teste özel soket) + sahte CLI (`claude` -> cat); gerçek claude yok."""
from __future__ import annotations

import json
import os
import pty
import shutil
import subprocess
import unittest
from pathlib import Path
from unittest import mock

import psutil

from claudeops import kill, spawn, tmux_backend
from claudeops.commands import web
import test_shell_inner_cli as inner_cli      # modül: sınıfı buraya almak testlerini iki kez koştururdu
from test_shell_inner_cli import _alive, _argv0, _children, _tmux, _wait

VECTORS = Path(__file__).resolve().parents[2] / "rust/crates/cops-tmux/tests/runs_command.json"
isolated = unittest.skipUnless(shutil.which("tmux") and tmux_backend.TMUX_SOCKET != "cops", "tmux yok ya da soket yalıtılmamış")


class RunsCommandTest(unittest.TestCase):
    def test_shared_vectors(self):
        for case in json.loads(VECTORS.read_text()):
            with self.subTest(argv=case["argv"]):
                self.assertIs(tmux_backend._runs_command(case["argv"]), case["runs_command"])


@isolated
class StopOwnTmuxTest(unittest.TestCase):
    _close_server, title, hand_claude = (
        inner_cli.ShellInnerCliTest._close_server, inner_cli.ShellInnerCliTest.title, inner_cli.ShellInnerCliTest.hand_claude)

    def setUp(self):
        inner_cli.ShellInnerCliTest.setUp(self)
        os.environ.pop("TMUX", None)      # `patch.dict` geri koyar
        self.claude = os.path.join(self.home, "claude")
        os.symlink(shutil.which("cat"), self.claude)
        # tek oturum kapanınca sunucu da kapanmasın + komşuya dokunulmadığı görülsün
        self.assertEqual(_tmux("-f", "/dev/null", "new-session", "-d", "-s", "komsu", "cat").returncode, 0)

    def has(self, name: str) -> bool:
        return _tmux("has-session", "-t", f"={name}").returncode == 0

    def root(self, name: str) -> int:
        return int(_tmux("list-panes", "-t", f"={name}:", "-F", "#{pane_pid}").stdout.split()[0])

    def descendant(self, pid: int, argv0: str):
        """`pid` ya da altındaki, argv[0] adı `argv0` olan süreç."""
        try:
            tree = [pid] + [c.pid for c in psutil.Process(pid).children(recursive=True)]
        except psutil.Error:
            return None
        return next((p for p in tree if os.path.basename(_argv0(p)) == argv0), None)

    # --- elle açılmış oturum: yalnız claude ölür -------------------------------------------------------------------
    def test_hand_made_session_with_the_same_name_survives(self):
        for i, command in enumerate(([], ["bash --norc -i"], ["true; exec bash --norc"], ["true; bash --norc; true"])):
            with self.subTest(command=command):
                name = f"foo{i}"
                self.assertEqual(_tmux("new-session", "-d", "-s", name, *command).returncode, 0)
                root = self.root(name)
                if command and command[0].endswith("; true"):      # kök `bash -c`, kullanıcı onun altındaki kabukta
                    shell = _wait(lambda: next(iter(_children(root)), None))
                else:
                    shell = root
                    _wait(lambda: "-c" not in tmux_backend._argv(root))
                pid = self.hand_claude(f"={name}:", shell, name)
                self.assertEqual(web._inside_of(pid, name), name)
                self.assertTrue(web._stop(name)["ok"])
                _wait(lambda: not _alive(pid))
                self.assertTrue(self.has(name), "sahibin tmux oturumu öldü")
                self.assertTrue(_alive(shell) and _alive(root), "sahibin kabuğu öldü")

    def test_unknown_owner_spares_the_session(self):
        """tmux'a sorulamadı: oturum kimin bilinmiyor, yalnız süreç kapanır."""
        self.assertEqual(_tmux("new-session", "-d", "-s", "foo", "bash --norc -i").returncode, 0)
        shell = self.root("foo")
        pid = self.hand_claude("=foo:", shell, "foo")
        real = subprocess.run

        def run(argv, *a, **k):
            if "list-panes" in argv:
                raise subprocess.TimeoutExpired(argv, 5)
            return real(argv, *a, **k)

        with mock.patch.object(tmux_backend.subprocess, "run", run):
            self.assertEqual(kill.kill_session_and_parent(pid, grace=5, name="foo"), "clean")
        self.assertTrue(self.has("foo") and _alive(shell))

    # --- panelin açtığı oturum: eskisi gibi tümü kapanır ----------------------------------------------------------
    def assert_fully_closed(self, name: str) -> None:
        pid = _wait(lambda: self.has(name) and self.descendant(self.root(name), "claude"))
        self.mine.add(pid)
        self.title(pid, name)
        self.assertIsNone(web._inside_of(pid, name))
        self.assertTrue(web._stop(name)["ok"])
        _wait(lambda: not _alive(pid))
        self.assertFalse(self.has(name), "panelin oturumu açık kaldı")
        self.assertTrue(self.has("komsu"))

    def inners(self):
        cd = f"cd {self.home} && {spawn.spawn_priority_prefix('p')}"
        secret = os.path.join(self.home, "s.env")
        return {"duz": f"{cd}COPS_NAME=p {self.claude}",
                "sir": f"{cd}( . {secret} && rm -f {secret} && COPS_NAME=p {self.claude} )",
                "ic": f"{cd}bash --norc -ic '{self.claude}; true'"}, secret

    def test_headless_panel_session_is_closed(self):
        inners, secret = self.inners()
        for name, inner in inners.items():
            with self.subTest(name):
                Path(secret).write_text("export X=1\n")
                self.assertTrue(tmux_backend.tmux_spawn_direct(name, self.home, inner, dict(os.environ)))
                self.assert_fully_closed(name)

    def test_windowed_panel_session_and_its_window_are_closed(self):
        inners, secret = self.inners()
        for name, inner in inners.items():
            with self.subTest(name):
                Path(secret).write_text("export X=1\n")
                script = tmux_backend.tmux_new_session_shell_fragment(name, self.home, inner) + spawn.WINDOW_TAIL
                master, slave = pty.openpty()
                window = subprocess.Popen(["bash", "-c", script], stdin=slave, stdout=slave, stderr=slave,
                                          start_new_session=True, env=dict(os.environ, TERM="xterm-256color"))
                os.close(slave)
                try:
                    self.assert_fully_closed(name)
                    window.wait(10)
                finally:
                    if window.poll() is None:
                        window.kill()
                        window.wait()
                    os.close(master)

    def test_panel_shell_row_is_closed(self):
        """Kabuk satırının KENDİSİNİ durdurmak kabuğu kapatır (değişmedi)."""
        self.assertTrue(tmux_backend.tmux_spawn_direct(
            "kabuk", self.home, f"cd {self.home} && COPS_NAME=kabuk exec -a claudeops-shell bash", dict(os.environ)))
        pid = self.root("kabuk")
        _wait(lambda: _argv0(pid) == "claudeops-shell")
        self.mine.add(pid)
        web._scan_last = None
        self.assertTrue(web._stop("kabuk")["ok"])
        self.assertFalse(self.has("kabuk"))


if __name__ == "__main__":
    unittest.main()
