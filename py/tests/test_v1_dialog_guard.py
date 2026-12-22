"""Açık onay/soru diyaloğuna `/v1` ve yerel orch metin+Enter BASMAZ; denetlenemiyorsa da göndermez (hepsi sahte)."""
import os
import sys
import tempfile
import threading
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import handover, turns  # noqa: E402
from claudeops.commands import web, web_orch  # noqa: E402

SESSION = SimpleNamespace(name="w1", cli="claude", cwd="/x", sid="abc", pid=4242)


class OpenDialogReasonStrictTest(unittest.TestCase):
    def _reason(self, **kw):
        with mock.patch.object(handover.owner_dialog, "session_waiting_for", return_value=""), \
                mock.patch.object(handover, "jsonl_path_for", side_effect=OSError("x")):
            return handover.open_dialog_reason("claude", "/x", "abc", 4242, **kw)

    def test_unreadable_transcript_is_reported_only_in_strict_mode(self):
        self.assertEqual(self._reason(), "")
        self.assertEqual(self._reason(strict=True), "unreadable")


    @unittest.skipIf(os.geteuid() == 0, "root her dosyayı okur")
    def test_existing_but_unopenable_transcript_is_unreadable(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "t.jsonl")
            open(path, "w").close()
            os.chmod(path, 0)
            with mock.patch.object(handover.owner_dialog, "session_waiting_for", return_value=""), \
                    mock.patch.object(handover, "jsonl_path_for", return_value=path):
                self.assertEqual(handover.open_dialog_reason("claude", d, "abc", 1, strict=True), "unreadable")


class V1DialogGuardTest(unittest.TestCase):
    def _chat(self, reason):
        prov = mock.MagicMock()
        prov.has_conversation.return_value = True
        prov.last_exchange.return_value = {"user": "", "assistant": ""}
        with mock.patch.object(web, "_term_resolve", return_value=(SESSION, None)), \
                mock.patch.object(web, "get_provider", return_value=prov), \
                mock.patch.object(web, "open_dialog_reason", return_value=reason), \
                mock.patch.object(web, "tmux_send_keys", return_value=True) as send, \
                mock.patch.object(turns, "wait_for_reply", return_value="ok"), \
                mock.patch.object(web, "diag_log"):
            body, status = web._v1_chat_completion({"model": "w1", "messages": [{"role": "user", "content": "hi"}]})
        return body, status, send

    def test_open_dialog_is_refused_with_409_and_nothing_is_typed(self):
        body, status, send = self._chat("session:permission")
        self.assertEqual(status, 409)
        self.assertIn("dialog", body["error"]["message"])
        send.assert_not_called()

    def test_no_dialog_sends(self):
        _body, status, send = self._chat("")
        self.assertEqual(status, 200)
        send.assert_called_once()


class OrchDialogGuardTest(unittest.TestCase):
    def _turn(self, reason):
        p = SimpleNamespace(role="worker", host="local", name="w1", cli="claude")
        with mock.patch.object(web_orch, "get_provider", lambda c: mock.MagicMock()), \
                mock.patch.object(web_orch, "_fetch_exchange", lambda *a, **k: {"assistant": ""}), \
                mock.patch.object(web_orch, "open_dialog_reason", return_value=reason), \
                mock.patch.object(web_orch, "tmux_send_keys", return_value=False) as send, \
                mock.patch.object(web_orch, "diag_log"):
            res = web_orch._run_turn(p, 1, "worker_result", {("local", "w1"): SESSION}, "hi", 1.0,
                                     threading.Event(), "M", "r1")
        return res, send

    def test_open_dialog_is_send_failed_and_nothing_is_typed(self):
        res, send = self._turn("transcript")
        self.assertEqual(res.status, "send_failed")
        send.assert_not_called()

    def test_no_dialog_sends(self):
        _res, send = self._turn("")
        send.assert_called_once()


if __name__ == "__main__":
    unittest.main()
