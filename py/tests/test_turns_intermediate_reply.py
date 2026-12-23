"""Ara asistan mesajı son yanıt sayılmaz: metin ile meşguliyet arasında tur bitse de, izin/soru diyaloğu açıkken de
(meşgul deseni kaybolur ama tur bitmemiştir) beklenir. Yerel ve uzak bekleme; hepsi sahte."""
import os
import sys
import threading
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import turns  # noqa: E402
from claudeops.commands import web_orch  # noqa: E402

OLD = {"user": "q0", "assistant": "eski"}
MID = {"user": "q", "assistant": "once dosyaya bakayim"}
END = {"user": "q", "assistant": "son yanit"}
S = SimpleNamespace(name="x", cwd="/w", sid="s", cli="claude", pid=1)


class Turn:
    """Her dış okumada (metin ya da meşguliyet) zaman çizelgesinde bir adım ilerler: `(metin, meşgul)`."""

    def __init__(self, *steps):
        self.steps, self.i = steps, 0

    def _next(self):
        step = self.steps[min(self.i, len(self.steps) - 1)]
        self.i += 1
        return step

    def text(self, *a):
        return dict(self._next()[0])

    def busy(self, *a):
        return self._next()[1]


def _local(turn, dialog=lambda *a, **k: "", timeout=5.0):
    prov = SimpleNamespace(busy_status_pattern=lambda: "Esc", last_exchange=turn.text)
    with mock.patch.object(turns.time, "sleep"), mock.patch.object(turns, "is_busy_now", turn.busy), \
            mock.patch.object(turns, "open_dialog_reason", dialog, create=True):
        return turns.wait_for_reply(S, prov, dict(OLD), timeout=timeout, poll=0)


def _remote(turn, dialog=lambda *a: False, timeout=5.0):
    prov = SimpleNamespace(busy_status_pattern=lambda: "Esc")
    with mock.patch.object(web_orch.time, "sleep"), mock.patch.object(web_orch, "_remote_busy_now", turn.busy), \
            mock.patch.object(web_orch, "_remote_exchange", lambda *a: (turn.text(), False)), \
            mock.patch.object(web_orch, "_remote_dialog_open", dialog, create=True):
        return web_orch._wait_for_reply_remote("h", "x", prov, dict(OLD), timeout=timeout, poll=0, stable_polls=2,
                                               require_marker=None, cancel=threading.Event(), push_check=None)


class IntermediateReply(unittest.TestCase):
    def test_turn_ending_between_the_two_reads_returns_the_final_text(self):
        # Hangi okuma önce gelirse gelsin: ara metin görülürken tur sürüyor, sonraki okumada bitmiş.
        for wait in (_local, _remote):
            for lead in range(3):
                with self.subTest(wait=wait.__name__, lead=lead):
                    self.assertEqual(wait(Turn(*[(MID, True)] * (lead + 1), (END, False))), "son yanit")

    def test_pane_not_yet_busy_right_after_send(self):
        # Gönderimden hemen sonra pane henüz boşta görünür; ara mesaj yazıldığında tur sürüyordur.
        for wait in (_local, _remote):
            with self.subTest(wait=wait.__name__):
                self.assertEqual(wait(Turn((OLD, False), (MID, True), (MID, True), (END, False))), "son yanit")

    def test_open_dialog_is_not_the_end_of_the_turn(self):
        for wait, yes, no in ((_local, "session:permission prompt", ""), (_remote, True, False)):
            with self.subTest(wait=wait.__name__):
                self.assertIsNone(wait(Turn((MID, False)), lambda *a, **k: yes, timeout=0.05))
                answers = [yes, yes]
                turn = Turn((MID, False))

                def dialog(*a, **k):
                    if answers:
                        return answers.pop()
                    if len(turn.steps) == 1:        # kutu tam bu denetimden önce kapandı: tur sürüyor, sonra bitiyor
                        turn.i, turn.steps = 0, ((MID, True), (MID, True), (END, False))
                    return no
                self.assertEqual(wait(turn, dialog), "son yanit")

    def test_local_dialog_check_uses_the_live_sid(self):
        seen = []
        prov = SimpleNamespace(busy_status_pattern=lambda: "Esc", last_exchange=lambda c, s: dict(END),
                               discover_live_sid=lambda c, snap: "live")
        s = SimpleNamespace(name="x", cwd="/w", sid=None, cli="claude", pid=7)
        with mock.patch.object(turns.time, "sleep"), mock.patch.object(turns, "is_busy_now", return_value=False), \
                mock.patch.object(turns, "open_dialog_reason", lambda *a, **k: seen.append(a) or "", create=True):
            self.assertEqual(turns.wait_for_reply(s, prov, dict(OLD), {"snap": 1}, timeout=5, poll=0), "son yanit")
        self.assertEqual(seen, [("claude", "/w", "live", 7)])


class RemoteDialogOpen(unittest.TestCase):
    def _open(self, body, status=200):
        with mock.patch.object(web_orch.web_hosts, "proxy_get", return_value=(body, status)) as get:
            got = web_orch._remote_dialog_open("h", "x")
        self.assertEqual(get.call_args[0], ("/api/session/facts", "h", {"names": "x"}))
        return got

    def test_facts(self):
        def facts(**kw):
            return {"ok": True, "sessions": {"x": dict({"running": True, "question_open": False, "waiting_for": ""}, **kw)}}
        self.assertFalse(self._open(facts()))
        self.assertTrue(self._open(facts(question_open=True)))
        self.assertTrue(self._open(facts(waiting_for="permission prompt")))

    def test_unreachable_waits_but_old_host_does_not_block(self):
        self.assertTrue(self._open({"ok": False, "code": "host_unreachable"}))
        self.assertFalse(self._open({"ok": False, "error": "not found"}, 404))
        self.assertFalse(self._open({"ok": True, "sessions": {}}))


if __name__ == "__main__":
    unittest.main()
