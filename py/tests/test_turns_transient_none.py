import os
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import threading
from claudeops import turns  # noqa: E402
from claudeops.commands import web_orch  # noqa: E402


class Prov:
    def __init__(self, seq):
        self.seq = list(seq)

    def busy_status_pattern(self):
        return None            # codex/agy stratejisi: stable_polls ardışık aynı

    def last_exchange(self, cwd, sid):
        return self.seq.pop(0) if self.seq else self.last

    def discover_live_sid(self, *a):
        return None


class TransientNoneTest(unittest.TestCase):
    S = SimpleNamespace(name="x", cwd="/w", sid="s")

    def test_single_unreadable_poll_does_not_end_wait(self):
        done = {"assistant": "bitti"}
        p = Prov([None, done, done, done])
        p.last = done
        with mock.patch.object(turns.time, "sleep"):
            self.assertEqual(turns.wait_for_reply(self.S, p, {"assistant": "eski"}, timeout=30, poll=0, stable_polls=2), "bitti")

    def test_persistent_none_gives_up(self):
        p = Prov([None] * 10)
        p.last = None
        with mock.patch.object(turns.time, "sleep"):
            self.assertIsNone(turns.wait_for_reply(self.S, p, {"assistant": "eski"}, timeout=30, poll=0))


class EmptyAssistantTest(unittest.TestCase):
    """Yeni oturumun satırı görünüp turu henüz yazılmamışken `{"", ""}` taban çizgisinden FARKLIDIR ama yanıt değildir
    (ikinci copilot oturumu boş yanıt 200 dönüyordu)."""
    S = SimpleNamespace(name="x", cwd="/w", sid=None)
    OLD = {"user": "eski soru", "assistant": "eski yanit"}
    EMPTY = {"user": "", "assistant": ""}
    DONE = {"user": "soru", "assistant": "yanit"}

    def _wait(self, pattern):
        p = Prov([self.EMPTY, self.EMPTY, self.EMPTY])
        p.last = self.DONE
        p.busy_status_pattern = lambda: pattern
        with mock.patch.object(turns.time, "sleep"), mock.patch.object(turns, "is_busy_now", return_value=False):
            return turns.wait_for_reply(self.S, p, self.OLD, timeout=30, poll=0, stable_polls=2)

    def test_remote_wait_waits_past_empty_reply(self):
        seq = [(self.EMPTY, False), (self.DONE, False)]
        prov = SimpleNamespace(busy_status_pattern=lambda: "x")
        with mock.patch.object(web_orch.time, "sleep"), \
                mock.patch.object(web_orch, "_remote_exchange", side_effect=seq), \
                mock.patch.object(web_orch, "_remote_dialog_open", return_value=False), \
                mock.patch.object(web_orch, "_remote_busy_now", return_value=False):
            got = web_orch._wait_for_reply_remote("h", "x", prov, self.OLD, timeout=30, poll=0, stable_polls=2,
                                                  require_marker=None, cancel=threading.Event(), push_check=None)
        self.assertEqual(got, "yanit")

    def test_busy_pattern_provider_waits_past_empty_reply(self):
        self.assertEqual(self._wait("Esc to cancel"), "yanit")

    def test_stable_poll_provider_waits_past_empty_reply(self):
        self.assertEqual(self._wait(None), "yanit")


if __name__ == "__main__":
    unittest.main()
