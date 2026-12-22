"""Opus incelemesi (22 Ara): broadcaster tek kötü payload ile ölmesin; bilet tavanı kullanıcıya göre."""
import threading
import time
import unittest
from unittest import mock

from claudeops import ws_ticket
from claudeops.commands import web_ws


class BroadcasterSurvives(unittest.TestCase):
    def test_bad_payload_does_not_kill_thread(self):
        calls = []
        pushed = []
        payloads = [{"sessions": [1]}, {"sessions": [{"a": 1}]}]     # ilki: dict olmayan satır -> _comparable fırlatır

        def fn():
            calls.append(1)
            return payloads[min(len(calls) - 1, 1)]

        client = object()
        with mock.patch.object(web_ws, "_BROADCAST_TICK_SECONDS", 0.01), \
                mock.patch.object(web_ws, "_WS_REGISTRY", {client}), \
                mock.patch.object(web_ws, "_push", lambda c, d: pushed.append(d)):
            t = threading.Thread(target=web_ws._broadcaster_loop, args=(fn,), daemon=True)
            t.start()
            deadline = time.monotonic() + 3
            while not pushed and time.monotonic() < deadline:
                time.sleep(0.02)
            self.assertTrue(t.is_alive(), "broadcaster thread'i öldü")
            self.assertTrue(pushed, "ikinci (geçerli) payload hiç gönderilmedi")


class TicketCap(unittest.TestCase):
    def setUp(self):
        ws_ticket._TICKETS.clear()
        ws_ticket._BOUND.clear()

    def test_one_principal_cannot_evict_others(self):
        other = ws_ticket.issue(principal="bob")
        for _ in range(ws_ticket.MAX_PENDING * 2):
            ws_ticket.issue(principal="alice")
        self.assertEqual(ws_ticket.consume_principal(other), "bob")
        self.assertLessEqual(sum(1 for p in ws_ticket._BOUND.values() if p == "alice"), ws_ticket.MAX_PER_PRINCIPAL)


if __name__ == "__main__":
    unittest.main()
