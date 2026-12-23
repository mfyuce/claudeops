"""rsproc C5: claude açılışındaki ilk mesaj hiçbir argv'ye girmez (`/proc/<pid>/cmdline`ı başka hesap okur); oturum promptsuz
açılır, metin YALNIZ hazır ve boş giriş kutusuna tmux tamponuyla yazılır. Süreç/tmux YOK: hepsi taklit."""
import contextlib
import os
import sys
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from claudeops import handover  # noqa: E402
from claudeops.commands import rc, web  # noqa: E402
from claudeops.session import Session  # noqa: E402

RULE = "─" * 40
READY = f"Welcome\n\n{RULE}\n\x1b[38;5;246m❯ \x1b[39m\x1b[2mTry \"fix lint\"\x1b[22m\n{RULE}\n  ? for shortcuts\n"
DRAFT = f"{RULE}\n❯ sahibin taslağı\n{RULE}\n  ? for shortcuts\n"
BUSY = f"{RULE}\n❯ \n{RULE}\n  esc to interrupt\n"
TRUST = f"{RULE}\n Is this a project you created or one you trust?\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm\n"
CONFIRM = f"{RULE}\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n Esc to cancel\n"
SECRET = "gizli-soru-metni"


class FirstPrompt(unittest.TestCase):
    def send(self, screens, sessions=None, waiting="", reason="", keys=True, submitted=True, sid=None, timeout=10.0):
        """`screens`: sıradaki ekranlar (sonuncusu tekrarlanır, None = pane yok). Dönen: (sonuç, gönderilen metinler)."""
        clock, sent, left = [0.0], [], list(screens)

        def snap(name):
            text = left.pop(0) if len(left) > 1 else left[0]
            return None if text is None else ((80, 24, 0, False, "/dev/x"), text)

        def sleep(sec):
            clock[0] += sec

        def send_keys(name, text, settle_delay=0.0, guard=True):
            self.assertTrue(guard, "maskeli girdi denetimi kapatılamaz")
            sent.append(text)
            return keys
        live = [Session(name="aa", pid=7, cwd="/", sid=sid)] if sessions is None else sessions
        with mock.patch.object(handover, "time", types.SimpleNamespace(monotonic=lambda: clock[0], sleep=sleep, time=lambda: 0)), \
                mock.patch.object(handover, "tmux_pane_snapshot", side_effect=snap), \
                mock.patch.object(handover, "find_sessions", return_value=live), \
                mock.patch.object(handover.owner_dialog, "session_waiting_for", return_value=waiting), \
                mock.patch.object(handover, "open_dialog_reason", return_value=reason) as odr, \
                mock.patch.object(handover, "tmux_send_keys", side_effect=send_keys), \
                mock.patch.object(handover, "tmux_submit_pending", return_value=submitted), \
                mock.patch.object(handover, "diag_log") as dl:
            out = handover._send_first_prompt("aa", "claude", SECRET, timeout)
        self.assertNotIn(SECRET, repr(dl.call_args_list))
        self.odr, self.elapsed = odr, clock[0]
        return out, sent

    def test_ready_empty_box_gets_the_text(self):
        self.assertEqual(self.send([None, "", READY]), ("", [SECRET]))

    def test_never_typed_into_anything_else(self):
        for label, screen in (("trust", TRUST), ("confirm", CONFIRM), ("draft", DRAFT), ("busy", BUSY), ("none", None),
                              ("splash", "Welcome\n"), ("password", "[sudo] password for x: ")):
            with self.subTest(label):
                out, sent = self.send([screen])
                self.assertTrue(out)
                self.assertEqual(sent, [])
                self.assertLessEqual(self.elapsed, 12)

    def test_dialog_kind_is_reported(self):
        self.assertEqual(self.send([TRUST])[0], "dialog:trust")

    def test_dialog_opening_just_before_the_send_blocks_it(self):
        out, sent = self.send([READY, READY, READY, CONFIRM])
        self.assertEqual((bool(out), sent), (True, []))

    def test_process_record_waiting_blocks(self):
        out, sent = self.send([READY], waiting="permission prompt")
        self.assertEqual((out, sent), ("session:permission prompt", []))

    def test_known_conversation_uses_strict_dialog_check(self):
        out, sent = self.send([READY], sid="s1", reason="unreadable")
        self.assertEqual((out, sent), ("unreadable", []))
        self.assertTrue(self.odr.call_args.kwargs["strict"])

    def test_unknown_conversation_does_not_guess_a_transcript(self):
        """Taze oturumun sid'i yoksa transkript tahmini aynı klasördeki BAŞKA oturumu okurdu."""
        self.assertEqual(self.send([READY], reason="transcript"), ("", [SECRET]))
        self.odr.assert_not_called()

    def test_process_not_found_is_not_verifiable(self):
        out, sent = self.send([READY], sessions=[Session(name="aa1", pid=8)])
        self.assertEqual((bool(out), sent), (True, []))

    def test_failed_scan_is_not_verifiable(self):
        with mock.patch.object(handover, "find_sessions", side_effect=OSError("x")):
            with mock.patch.object(handover, "tmux_send_keys") as sk:
                self.assertTrue(handover._first_prompt_blocker("aa", "claude"))
        sk.assert_not_called()

    def test_refused_or_stuck_send_is_reported(self):
        self.assertTrue(self.send([READY], keys=False)[0])
        self.assertTrue(self.send([READY], submitted=False)[0])

    def test_only_claude_with_tmux_is_deferred(self):
        with mock.patch.object(handover, "tmux_available", return_value=True):
            self.assertTrue(handover._defers_first_prompt("claude"))
            for cli in ("codex", "agy", "copilot", "ucli", "shell"):
                self.assertFalse(handover._defers_first_prompt(cli), cli)
        with mock.patch.object(handover, "tmux_available", return_value=False):
            self.assertFalse(handover._defers_first_prompt("claude"))


class DiagAsk(unittest.TestCase):
    def ask(self, cli="claude", tmux=True, result=""):
        provider, order = mock.Mock(), []
        provider.permission_modes.return_value = ["default"]

        @contextlib.contextmanager
        def lock(timeout):
            order.append("lock")
            yield
            order.append("unlock")

        def send(name, cli, text, timeout):
            order.append("send")
            self.assertLessEqual(timeout, 30)
            self.text = text
            return result
        with mock.patch.object(web, "get_provider", lambda c: provider), \
                mock.patch.object(web, "default_model_for", lambda p: "m"), \
                mock.patch.object(web, "default_effort_for", lambda p: "high"), \
                mock.patch.object(web, "_generate_new_chat_name", lambda p: "diag1"), \
                mock.patch.object(web, "_diag_status", lambda: {"web_pid": 1, "web_uptime_seconds": 1, "gt": None}), \
                mock.patch.object(web, "diag_log_tail", lambda n: []), \
                mock.patch.object(web, "diag_log") as dl, \
                mock.patch.object(web, "inst_mod") as inst, \
                mock.patch.object(web, "guard_lock", lock), \
                mock.patch.object(web, "detect_display", lambda: ":0"), \
                mock.patch.object(web, "_wait_stable", return_value=True), \
                mock.patch.object(handover, "tmux_available", return_value=tmux), \
                mock.patch.object(web, "_send_first_prompt", side_effect=send), \
                mock.patch.object(web, "spawn_session", return_value="new") as sp:
            res = web._diag_ask(cli, SECRET)
        self.assertNotIn(SECRET, repr(dl.call_args_list))
        inst.forget_instance.assert_not_called()
        self.order = order
        return res, sp.call_args.kwargs["prompt"]

    def test_question_is_sent_after_the_lock_and_never_spawned(self):
        res, prompt = self.ask()
        self.assertEqual(res, {"ok": True, "name": "diag1", "kind": "new"})
        self.assertIsNone(prompt)
        self.assertIn(SECRET, self.text)
        self.assertEqual(self.order, ["lock", "unlock", "send"])

    def test_unsent_question_is_an_error_and_session_stays(self):
        res, _ = self.ask(result="dialog:trust")
        self.assertFalse(res["ok"])
        self.assertEqual(res["code"], "diag_question_not_sent")
        self.assertIn("soru gitmedi", res["error"])
        self.assertIn("dialog:trust", res["error"])

    def test_other_cli_and_no_tmux_keep_argv(self):
        for kw in ({"cli": "codex"}, {"tmux": False}):
            with self.subTest(**kw):
                res, prompt = self.ask(**kw)
                self.assertTrue(res["ok"])
                self.assertIn(SECRET, prompt)
                self.assertNotIn("send", self.order)


class RcPrompt(unittest.TestCase):
    def run_rc(self, result="", cli="claude", dry_run=False, prompt=SECRET, opened=True):
        args = types.SimpleNamespace(
            names=["aa"], fresh=True, kill_first=False, model="m", permission_mode=None, effort=None, prompt=prompt,
            one_by_one=False, proc_wait=5.0, grace=0.0, kill_settle=0.0, dry_run=dry_run, display=":0", force=False)
        with mock.patch.object(rc, "guard_lock", lambda timeout: contextlib.nullcontext()), \
                mock.patch.object(rc, "read_models", return_value={}), \
                mock.patch.object(rc, "roster_by_name", return_value={}), \
                mock.patch.object(rc, "get_instance", return_value={"cwd": "/", "cli": cli, "model": "m"}), \
                mock.patch.object(rc, "_wait_opened", return_value={"aa"} if opened else set()), \
                mock.patch.object(rc, "mark_started"), mock.patch.object(rc, "repo_baseline_set"), \
                mock.patch.object(handover, "tmux_available", return_value=True), \
                mock.patch.object(rc, "_send_first_prompt", return_value=result) as send, \
                mock.patch.object(rc, "spawn_session", return_value="new") as sp, mock.patch("builtins.print") as pr:
            code = rc.run(args)
        return code, sp.call_args.kwargs["prompt"], send, repr(pr.call_args_list)

    def test_message_goes_through_tmux(self):
        code, spawned, send, _ = self.run_rc()
        self.assertEqual((code, spawned), (0, None))
        self.assertEqual(send.call_args.args[:3], ("aa", "claude", SECRET))

    def test_unsent_message_is_an_error(self):
        code, _, _, out = self.run_rc(result="not_ready")
        self.assertEqual(code, 1)
        self.assertIn("mesaj gitmedi", out)

    def test_not_opened_dry_run_or_no_prompt_sends_nothing(self):
        self.run_rc(opened=False)[2].assert_not_called()
        self.run_rc(dry_run=True)[2].assert_not_called()
        self.run_rc(prompt=None)[2].assert_not_called()

    def test_other_cli_keeps_argv(self):
        code, spawned, send, _ = self.run_rc(cli="codex")
        self.assertEqual((code, spawned), (0, SECRET))
        send.assert_not_called()


if __name__ == "__main__":
    unittest.main()
