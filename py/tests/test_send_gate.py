"""`compact`/`handover` gönderim kapısı: açık diyalog, parola istemi, yazılı taslak ve eşzamanlı iki çağrı. Gerçek
tmux/claude YOK (sahte pane + sahte gönderim); kilit dosyaları test koşucusunun geçici CLAUDEOPS_DIR'inde.

Çalıştırma:  python3 -m unittest tests.test_send_gate  (py/ içinden)
"""
import contextlib
import io
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from types import SimpleNamespace as N
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from claudeops import handover, paths, send_gate  # noqa: E402
from claudeops import tmux_backend as tb  # noqa: E402
from claudeops.commands import web, web_steward  # noqa: E402
from claudeops.providers.claude_provider import ClaudeProvider  # noqa: E402
from tui_screens import BUSY, DIALOG, DRAFT, EFFORT, IDLE, PERMISSION, RULE, SUGGESTION  # noqa: E402

# AskUserQuestion ekranı: seçenekler altında ikinci çizgi + yardım satırı (biri çizginin hemen altında "kutu" gibi durur)
ASK = (RULE + "\n \u2610 Karar\n\n Hangisi?\n\n\u276f 1. A\n  2. B\n  3. Type something.\n" + RULE +
       "\n  4. Chat about this\n\nEnter to select \u00b7 \u2191/\u2193 to navigate \u00b7 Esc to cancel\n")
ASK_UNDER_RULE = (RULE + "\n\u276f 1. A\n  2. B\n" + RULE + "\n  3. Chat about this\n\n Enter to select \u00b7 Esc to cancel\n")


class ScreenTests(unittest.TestCase):
    def test_idle_suggestion_and_busy_are_free(self):
        for screen in (IDLE, SUGGESTION, BUSY):
            self.assertEqual(send_gate.screen_refusal(screen), "")

    def test_typed_draft(self):
        self.assertEqual(send_gate.screen_refusal(DRAFT), "input_draft")

    def test_dialogs(self):
        for screen in (DIALOG, EFFORT, PERMISSION, ASK, ASK_UNDER_RULE):
            self.assertEqual(send_gate.screen_refusal(screen), "question_open")

    def test_masked_pane_is_refused_for_every_cli(self):
        with mock.patch.object(tb, "pane_is_masked_input", return_value=True):
            for cli in ("claude", "codex"):
                self.assertEqual(send_gate.pane_refusal("s", cli), "secret_prompt")


class _Fleet(unittest.TestCase):
    """Tek canlı claude oturumu; `self.screen` pane, `self.sent` yazılanlar."""

    def setUp(self):
        self.screen, self.sent, self.dialog = IDLE, [], ""
        self.sess = N(name="s", base="s", pid=1, pid_str="1", cli="claude", cwd="/w", sid="sid", model=None, effort=None)
        self.gate = threading.Event()      # `block` açıkken gönderim burada bekler
        self.gate.set()
        self.entered = threading.Event()
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.jsonl = Path(tmp.name) / "x.jsonl"
        self.jsonl.write_text("")
        patches = [
            (tb, "pane_is_masked_input", lambda name: False),
            (tb, "tmux_pane_snapshot", lambda name: ((80, 24, 0, False, ""), self.screen)),
            (web, "_find_running_for_action", lambda name: ("exact", [self.sess])),
            (web, "_nested_refusal", lambda *a: None),
            (web, "is_tmux_backed", lambda pid: True),
            (web, "_fleet_status", lambda: {}),
            (web, "jsonl_path_for", lambda cwd, sid: self.jsonl),
            (web, "tmux_send_keys", self._send),
            (web, "tmux_submit_pending", lambda name, text: True),
            (web, "open_dialog_reason", lambda *a, **k: self.dialog),
            (web, "apply_handover_downgrades", lambda *a, **k: handover.HandoverDowngrade()),
            (web, "diag_log", lambda *a, **k: None),
            (web, "COMPACT_POLL_INTERVAL_SECONDS", 0.0),
            (web, "COMPACT_TIMEOUT_SECONDS", 0.05),
            (handover, "find_sessions", lambda **k: [self.sess]),
            (handover, "ancestor_pids", lambda: set()),
            (handover, "is_tmux_backed", lambda pid: True),
            (handover, "tmux_host_pane", lambda pid, name: None),
            (handover, "tmux_send_keys", self._send),
            (handover, "tmux_submit_pending", lambda name, text: True),
            (handover, "open_dialog_reason", lambda *a, **k: self.dialog),
            (handover, "apply_handover_downgrades", lambda *a, **k: handover.HandoverDowngrade()),
            (handover, "diag_log", lambda *a, **k: None),
            (ClaudeProvider, "dismiss_stray_dialog", lambda self_, name: None),
        ]
        for target, attr, value in patches:
            p = mock.patch.object(target, attr, value)
            p.start()
            self.addCleanup(p.stop)

    def _send(self, name, text, *a, **k):
        self.sent.append(text)
        self.entered.set()
        self.gate.wait(10)
        return True

    def faz1(self):
        with contextlib.redirect_stdout(io.StringIO()):
            return handover.handover_faz1(message="HO", names=["s"]).results[0].status

    def calls(self):
        return {"compact": lambda: web._compact("s"), "handover": lambda: web._handover("s")}


class RefusalTests(_Fleet):
    def test_idle_empty_box_still_sends(self):
        for screen in (IDLE, SUGGESTION):
            self.screen, self.sent[:] = screen, []
            web._compact("s")
            self.assertTrue(web._handover("s")["ok"])
            self.assertEqual(self.faz1(), "sent")
            self.assertEqual(len(self.sent), 3)
            self.assertEqual(self.sent[0], "/compact")

    def test_screen_refusals_write_nothing(self):
        for screen, code, status in ((DRAFT, "input_draft", "skipped-draft"), (ASK, "question_open", "skipped-dialog"),
                                     (PERMISSION, "question_open", "skipped-dialog")):
            self.screen = screen
            for op, call in self.calls().items():
                self.assertEqual(call().get("code"), code, (op, code))
            self.assertEqual(self.faz1(), status)
        self.assertEqual(self.sent, [])

    def test_dialog_known_only_from_the_session_record(self):
        self.dialog = "session:input needed"
        for op, call in self.calls().items():
            self.assertEqual(call().get("code"), "question_open", op)
        self.assertEqual(self.faz1(), "skipped-dialog")
        self.assertEqual(self.sent, [])

    def test_masked_writes_nothing(self):
        with mock.patch.object(tb, "pane_is_masked_input", return_value=True):
            for op, call in self.calls().items():
                self.assertEqual(call().get("code"), "secret_prompt", op)
            self.assertEqual(self.faz1(), "skipped-secret")
        self.assertEqual(self.sent, [])

    def test_draft_typed_during_the_model_switch(self):
        def switch(*a, **k):
            self.screen = DRAFT
            return handover.HandoverDowngrade(model_to="sonnet")

        with mock.patch.object(web, "apply_handover_downgrades", switch):
            self.assertEqual(web._handover("s").get("code"), "input_draft")
        self.screen = IDLE
        with mock.patch.object(handover, "apply_handover_downgrades", switch):
            self.assertEqual(self.faz1(), "skipped-draft")
        self.assertEqual(self.sent, [])


class LockTests(_Fleet):
    def test_second_caller_is_refused_while_the_first_is_typing(self):
        for first in ("compact", "handover"):
            for second in ("compact", "handover"):
                self.sent[:] = []
                self.gate.clear()
                self.entered.clear()
                t = threading.Thread(target=self.calls()[first])
                t.start()
                try:
                    self.assertTrue(self.entered.wait(10))
                    self.assertEqual(self.calls()[second]().get("code"), "send_busy", (first, second))
                    self.assertEqual(self.faz1(), "skipped-busy")
                finally:
                    self.gate.set()
                    t.join(10)
                self.assertEqual(len(self.sent), 1, (first, second))

    def test_lock_is_released_and_is_per_session(self):
        with send_gate.send_lock("s") as a:
            self.assertTrue(a)
            with send_gate.send_lock("s") as b, send_gate.send_lock("t") as c:
                self.assertFalse(b)
                self.assertTrue(c)
        with send_gate.send_lock("s") as d:
            self.assertTrue(d)

    def test_another_process_holding_the_file_blocks(self):
        path = send_gate.lock_path("a b/ç")
        self.assertEqual(path, os.path.join(paths.CLAUDEOPS_DIR, "send-locks", "a%20b%2F%C3%A7.lock"))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        holder = subprocess.Popen(
            [sys.executable, "-c", "import fcntl,sys;f=open(sys.argv[1],'w');fcntl.flock(f,fcntl.LOCK_EX);"
             "print('ok',flush=True);sys.stdin.read()", path], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        try:
            self.assertEqual(holder.stdout.readline().strip(), b"ok")
            with send_gate.send_lock("a b/ç") as got:
                self.assertFalse(got)
        finally:
            holder.communicate(timeout=10)


class StewardOutcomeTests(unittest.TestCase):
    def test_new_refusals(self):
        for code in ("secret_prompt", "input_draft", "question_open"):
            self.assertEqual(web_steward._handover_delivery({"ok": False, "code": code}), "not_sent")
        self.assertEqual(web_steward._handover_delivery({"ok": False, "code": "send_busy"}), "unsure")


if __name__ == "__main__":
    unittest.main()
