"""Shell oturumunun içinde ELLE açılan claude (28 Ara, ulak_31): satır adı claude'un başlığıdır, o adda tmux oturumu yoktur.

Gerçek tmux (unittest'e özel soket) + sahte CLI (`exec -a claude cat`); gerçek claude ya da model çağrısı yok. Terminal,
girdi ve durdurma satırın süreç atasındaki pane'e gider; durdurma kabuğu/tmux oturumunu ÖLDÜRMEZ.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
import time
import types
import unittest
from unittest import mock

from claudeops import discovery, stuck, tmux_backend
from claudeops.commands import web


def _tmux(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(["tmux", "-L", tmux_backend.TMUX_SOCKET, *args], capture_output=True, text=True, timeout=10)


def _wait(pred, seconds: float = 10.0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        value = pred()
        if value:
            return value
        time.sleep(0.1)
    raise AssertionError("beklenen durum oluşmadı")


def _argv0(pid: int) -> str:
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            return f.read().split(b"\0")[0].decode("utf-8", "replace")
    except OSError:
        return ""


def _children(pid: int) -> list:
    import psutil
    try:
        return [c.pid for c in psutil.Process(pid).children()]
    except psutil.Error:
        return []


def _alive(pid: int) -> bool:
    try:
        with open(f"/proc/{pid}/stat") as f:
            return f.read().rsplit(")", 1)[1].split()[0] not in ("Z", "X")
    except OSError:
        return False


@unittest.skipUnless(shutil.which("tmux") and tmux_backend.TMUX_SOCKET != "cops", "tmux yok ya da soket yalıtılmamış")
class ShellInnerCliTest(unittest.TestCase):
    def setUp(self):
        self.home = tempfile.mkdtemp(prefix="cops-ictmux-")
        self.addCleanup(shutil.rmtree, self.home, True)
        os.makedirs(os.path.join(self.home, ".claude", "sessions"))
        env = mock.patch.dict(os.environ, {"HOME": self.home})
        env.start()
        self.addCleanup(env.stop)
        # her teste ayrı sunucu: `kill-server` hemen ardından `new-session` kapanan sunucuya denk gelebiliyor
        sock = mock.patch.object(tmux_backend, "TMUX_SOCKET", f"{tmux_backend.TMUX_SOCKET}-i{os.path.basename(self.home)[-8:]}")
        sock.start()
        self.addCleanup(sock.stop)
        self.addCleanup(self._close_server)
        self.mine: set = set()
        # Canlı filonun süreçleri testin dışında: yalnız BU testin açtığı pid'ler görünür (hiçbiri öldürülemez).
        real = discovery.find_sessions
        only = lambda *a, **k: [s for s in real(*a, **k) if s.pid in self.mine]
        for target in (web, discovery):
            p = mock.patch.object(target, "find_sessions", only)
            p.start()
            self.addCleanup(p.stop)
        web._scan_last = None
        web._term_output_resolve_cache.clear()
        tmux_backend._panes_cache = (0.0, [])      # önceki testin sunucusu
        self.n = 0

    def _close_server(self) -> None:
        path = _tmux("display-message", "-p", "#{socket_path}").stdout.strip()
        _tmux("kill-server")
        if path and os.path.exists(path):
            os.unlink(path)

    # --- kurulum ---------------------------------------------------------------------------------------------------
    def shell(self, name: str) -> int:
        """Panelin açtığı gibi bir shell oturumu; pane kabuğunun pid'i."""
        r = _tmux("-f", "/dev/null", "new-session", "-d", "-s", name, "-x", "100", "-y", "30",
                  "-e", f"COPS_NAME={name}", "exec -a claudeops-shell bash --norc --noprofile -i")
        self.assertEqual(r.returncode, 0, r.stderr)
        pane = int(_tmux("list-panes", "-t", f"={name}:", "-F", "#{pane_pid}").stdout.split()[0])
        _wait(lambda: _argv0(pane) == "claudeops-shell")
        self.mine.add(pane)
        return pane

    def hand_claude(self, target: str, shell_pid: int, title: str) -> int:
        """Sahibin yaptığı gibi: kabuğa komut yazılır; sahte claude ön planda koşar, başlığı `sessions/<pid>.json`da."""
        before = set(_children(shell_pid))
        _tmux("send-keys", "-t", target, "-l", "(exec -a claude cat)")
        _tmux("send-keys", "-t", target, "Enter")
        pid = _wait(lambda: next((p for p in _children(shell_pid) if p not in before and _argv0(p) == "claude"), None))
        self.mine.add(pid)
        self.title(pid, title)
        return pid

    def title(self, pid: int, title: str) -> None:
        with open(os.path.join(self.home, ".claude", "sessions", f"{pid}.json"), "w") as f:
            json.dump({"pid": pid, "name": title, "cwd": os.getcwd(), "sessionId": f"sid-{pid}"}, f)
        web._scan_last = None

    def screen(self, target: str) -> str:
        return _tmux("capture-pane", "-t", target, "-p").stdout

    # --- testler ---------------------------------------------------------------------------------------------------
    def test_terminal_and_input_reach_the_enclosing_pane(self):
        pane = self.shell("shell_t")
        self.hand_claude("=shell_t:", pane, "Team-review of 84953..HEAD")
        sent = web._term_input("Team-review of 84953..HEAD", "merhaba dunya")
        self.assertEqual(sent, {"ok": True})
        _wait(lambda: self.screen("=shell_t:").count("merhaba dunya") >= 2)      # tty yankısı + cat'in çıktısı
        out = web._term_output("Team-review of 84953..HEAD")
        self.assertTrue(out["ok"], out)
        self.assertIn("merhaba dunya", out["text"])
        self.assertEqual((out["cols"], out["rows"]), (100, 30))
        self.assertTrue(web._term_raw("Team-review of 84953..HEAD", "ham\r")["ok"])
        _wait(lambda: "ham" in self.screen("=shell_t:"))
        self.assertTrue(web._term_history("Team-review of 84953..HEAD", 0, 5)["ok"])

    def test_link_survives_title_change(self):
        pane = self.shell("shell_t")
        pid = self.hand_claude("=shell_t:", pane, "ilk baslik")
        self.title(pid, "ikinci: baslik #2")     # tmux hedefi olamayacak karakterler de
        self.assertTrue(web._term_output("ikinci: baslik #2")["ok"])
        self.assertEqual(web._inside_of(pid, "ikinci: baslik #2"), "shell_t")

    def test_non_active_pane_is_the_target(self):
        pane = self.shell("shell_t")
        self.assertEqual(_tmux("split-window", "-t", "=shell_t:", "cat").returncode, 0)     # aktif pane artık bu
        first = _tmux("list-panes", "-t", "=shell_t:", "-F", "#{pane_id}").stdout.split()[0]
        self.hand_claude(first, pane, "bolunmus")
        self.assertTrue(web._term_input("bolunmus", "dogru pane")["ok"])
        _wait(lambda: "dogru pane" in self.screen(first))
        other = _tmux("list-panes", "-t", "=shell_t:", "-F", "#{pane_id}").stdout.split()[1]
        self.assertNotIn("dogru pane", self.screen(other))

    def test_stop_kills_only_the_hand_run_cli(self):
        pane = self.shell("shell_t")
        pid = self.hand_claude("=shell_t:", pane, "elle acilan")
        res = web._stop("elle acilan")
        self.assertTrue(res["ok"], res)
        _wait(lambda: not _alive(pid))
        self.assertTrue(_alive(pane), "kabuk öldü")
        self.assertEqual(_tmux("has-session", "-t", "=shell_t").returncode, 0, "shell oturumu öldü")

    def test_stop_with_title_equal_to_another_session_spares_it(self):
        other = self.shell("baska")
        pane = self.shell("shell_t")
        pid = self.hand_claude("=shell_t:", pane, "baska")
        self.mine.discard(other)           # `baska` satırı yok: yalnız başlık çakışıyor
        self.assertTrue(web._stop("baska")["ok"])
        _wait(lambda: not _alive(pid))
        self.assertEqual(_tmux("has-session", "-t", "=baska").returncode, 0, "ilgisiz oturum öldü")
        self.assertEqual(_tmux("has-session", "-t", "=shell_t").returncode, 0)
        self.assertTrue(_alive(other) and _alive(pane))

    def test_stop_with_title_equal_to_the_shell_keeps_the_shell(self):
        pane = self.shell("shell_t")
        pid = self.hand_claude("=shell_t:", pane, "shell_t")
        self.assertTrue(web._stop("shell_t")["ok"])
        _wait(lambda: not _alive(pid))
        self.assertTrue(_alive(pane), "kabuk öldü")
        self.assertEqual(_tmux("has-session", "-t", "=shell_t").returncode, 0)

    def test_suspended_cli_gets_no_input(self):
        pane = self.shell("shell_t")
        pid = self.hand_claude("=shell_t:", pane, "askida")
        _tmux("send-keys", "-t", "=shell_t:", "C-z")
        _wait(lambda: "Stopped" in self.screen("=shell_t:"))
        marker = os.path.join(self.home, "calisti")
        for res in (web._term_input("askida", f"touch {marker}"), web._term_raw("askida", f"touch {marker}\r"),
                    web._term_key("askida", "C-c")):
            self.assertFalse(res["ok"], res)
            self.assertEqual(res["code"], "nested_not_foreground")
        time.sleep(0.5)
        self.assertFalse(os.path.exists(marker), "metin kabukta çalıştı")
        self.assertTrue(web._term_output("askida")["ok"])          # görüntülemek serbest
        os.kill(pid, 9)

    def test_lifecycle_actions_refuse_or_do_not_type(self):
        pane = self.shell("shell_t")
        self.hand_claude("=shell_t:", pane, "shell_t")
        self.mine.discard(pane)           # en kötü hal: ad kabuk oturumuyla aynı, tek satır claude
        web._scan_last = None
        before = self.screen("=shell_t:")
        self.assertEqual(web._handover("shell_t")["code"], "nested_unsupported")
        self.assertEqual(web._compact("shell_t")["code"], "nested_unsupported")
        self.assertEqual(web._context("shell_t")["reason"], "nested")
        self.assertEqual(web._term_input("shell_t", "motor metni", auto=True)["code"], "nested_unsupported")
        self.assertEqual(self.screen("=shell_t:"), before)
        info = types.SimpleNamespace(session=discovery.find_sessions(measure_cpu=False)[0], sid=None)
        self.assertEqual(stuck.recover_stuck(info), "skipped: shell_t içinde elle açılmış")      # kapat+yeniden aç yok

    def test_adopt_refuses_before_touching(self):
        """"devral" claude'u kapatıp aynı adla yeni oturum açardı (kabuk adıyla aynıysa `new-session -A` kabuğa bağlanır)."""
        pane = self.shell("shell_t")
        pid = self.hand_claude("=shell_t:", pane, "shell_t")
        self.mine.discard(pane)
        web._scan_last = None
        with mock.patch.object(web, "spawn_session") as spawn, mock.patch.object(web, "kill_session_and_parent") as kill:
            res = web._adopt("shell_t")
            renamed = web._adopt("shell_t", new_name="yeni_ad")
        self.assertEqual(res.get("code"), "nested_unsupported", res)
        self.assertEqual(renamed.get("code"), "nested_unsupported", renamed)
        spawn.assert_not_called()
        kill.assert_not_called()
        self.assertTrue(_alive(pid) and _alive(pane))

    def test_status_row_says_inside(self):
        pane = self.shell("shell_t")
        self.hand_claude("=shell_t:", pane, "satir basligi")
        rows = {r["name"]: r for r in web._status_payload()["sessions"]}
        self.assertEqual(rows["satir basligi"]["inside"], "shell_t")
        self.assertTrue(rows["satir basligi"]["tmux"])
        self.assertNotIn("inside", rows["shell_t"])


if __name__ == "__main__":
    unittest.main()
