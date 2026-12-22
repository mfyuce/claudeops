"""orch uzun istem (22 Ara inceleme): uzak katılımcıya yerel dosya yolu gitmez; decider yedeği ve controller devri de sınırda kalır."""
import os
import shutil
import sys
import tempfile
import threading
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import orch_store  # noqa: E402
from claudeops import orchestration as orch  # noqa: E402
from claudeops.commands import web_orch as w  # noqa: E402

LONG = "soru " * 2000


class Base(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cops-orch-long-")
        self.addCleanup(shutil.rmtree, self.d, True)
        p = mock.patch.object(orch_store, "run_dir", lambda run_id: os.path.join(self.d, run_id))
        p.start()
        self.addCleanup(p.stop)
        self.sent = []

    def turn(self, host, cli, prompt):
        p = orch.Participant(host=host, name="n", cli=cli, role="worker")
        index = {(host, "n"): types.SimpleNamespace(name="n", cli=cli, cwd="/w", sid="s", pid=1)}

        def send(h, name, c, text, session=None):
            self.sent.append(text)
            return False        # gönderim sonrası bekleme döngüsüne girilmesin

        with mock.patch.object(w, "_fetch_exchange", return_value={"user": "", "assistant": ""}), \
                mock.patch.object(w, "_send_prompt", send):
            return w._run_turn(p, 1, "worker_result", index, prompt, 1.0, threading.Event(), orch.END_MARKER, "r1")


class DispatchTest(Base):
    def test_local_long_prompt_uses_file(self):
        self.turn("local", "codex", w._build_dispatch_prompt("r1", LONG, ""))
        self.assertIn(os.path.join(self.d, "r1", "task.md"), self.sent[0])
        self.assertLess(len(self.sent[0]), w.INLINE_LIMIT_CHARS)

    def test_remote_claude_gets_full_text_without_local_path(self):
        self.turn("h2", "claude", w._build_dispatch_prompt("r1", LONG, ""))
        self.assertEqual(self.sent[0], orch.build_worker_prompt(LONG, ""))
        self.assertNotIn(self.d, self.sent[0])

    def test_remote_other_cli_is_refused_with_reason(self):
        res = self.turn("h2", "codex", w._build_dispatch_prompt("r1", LONG, ""))
        self.assertEqual(self.sent, [])
        self.assertEqual(res.status, "send_failed")
        self.assertIn("remote", res.text)

    def test_remote_short_prompt_unchanged(self):
        self.turn("h2", "codex", w._build_dispatch_prompt("r1", "kisa", ""))
        self.assertEqual(self.sent[0], orch.build_worker_prompt("kisa", ""))

    def test_decider_fallback_with_long_task_stays_within_limit(self):
        out = w._build_decider_dispatch("r1", LONG, "", "cevaplar")
        self.assertLessEqual(len(out), w.INLINE_LIMIT_CHARS)
        self.assertIn(orch.verdict_contract(), out)
        self.assertEqual(out.full, orch.build_decider_prompt(LONG, "", "cevaplar"))

    def test_handoff_is_bounded_locally_and_full_remotely(self):
        msg = orch.build_handoff_message(LONG, orch.Outcome(method="none", final=None))
        out = w._inline_or_file("r1", msg, msg, "", "handoff.md")
        self.assertLessEqual(len(out), w.INLINE_LIMIT_CHARS)
        self.assertEqual(w._deliverable("h2", "claude", out), msg)
        self.assertIsNone(w._deliverable("h2", "codex", out))


if __name__ == "__main__":
    unittest.main()
