"""Kimliği bilinmeyen (yeni açılmış) codex/copilot oturumunun turu yalnız KENDİ konuşmasından okunur: aynı cwd'deki kardeş
oturumun, `codex exec` koşusunun ya da eski konuşmanın cevabı dönmez; sahiplik belirsizse yanıt yok (kapalı yön)."""
import json
import os
import shutil
import sqlite3
import sys
import tempfile
import threading
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import discovery, turns  # noqa: E402
from claudeops.commands import web, web_orch  # noqa: E402
from claudeops.providers import base  # noqa: E402
from claudeops.providers import codex_provider as xp  # noqa: E402
from claudeops.providers import copilot_provider as pp  # noqa: E402

MINE = "11111111-1111-1111-1111-111111111111"
OTHER = "22222222-2222-2222-2222-222222222222"
ASK = "summarise the parser module\nand list its public functions"


class _Base(unittest.TestCase):
    cli = ""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cops-live-sid-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.cwd = os.path.join(self.d, "proje")
        self.live = [self.proc(1)]
        self.patch(discovery, "find_sessions", side_effect=lambda **k: list(self.live))
        self.patch(turns, "is_busy_now", return_value=False)
        env = mock.patch.dict(os.environ, {"CLAUDEOPS_DIAG_LOG": os.path.join(self.d, "diag.log")})
        env.start()
        self.addCleanup(env.stop)

    def patch(self, target, name, *a, **kw):
        p = mock.patch.object(target, name, *a, **kw)
        p.start()
        self.addCleanup(p.stop)

    def proc(self, pid, cli=None, cwd=None):
        return types.SimpleNamespace(name=f"s{pid}", pid=pid, cwd=cwd or self.cwd, cli=cli or self.cli, sid=None)

    def turn(self, *during, sent=None, report=None):
        """Taban + anlık görüntü, sonra (mesaj gönderilmiş gibi) `during` yazımları, sonra bekleme."""
        s = self.live[0]
        baseline = self.p.last_exchange(s.cwd, None)
        snap = self.p.snapshot_for_live_sid(s.cwd)
        marker = turns.reply_marker(self.p, s.cwd, None)
        for step in during:
            step()
        return turns.wait_for_reply(s, self.p, baseline, snap, timeout=0.3, poll=0.01, baseline_marker=marker, sent=sent, report=report)


class _Cases:
    def test_new_conversation_of_the_only_session_is_read(self):
        self.assertEqual(self.turn(lambda: self.say(MINE, "q", "mine")), "mine")

    def test_second_turn_in_the_same_conversation_is_read(self):
        self.say(MINE, "q", "same")
        self.assertEqual(self.turn(lambda: self.say(MINE, "q", "same")), "same")

    def test_sibling_reply_is_not_returned(self):
        self.live.append(self.proc(2))
        self.assertIsNone(self.turn(lambda: self.say(OTHER, "q2", "theirs")))

    def test_sibling_that_exits_during_the_turn_is_not_read(self):
        self.live.append(self.proc(2))
        self.assertIsNone(self.turn(lambda: self.say(OTHER, "q2", "theirs"), lambda: self.live.pop()))

    def test_sibling_that_starts_during_the_turn_is_not_read(self):
        self.assertIsNone(self.turn(lambda: self.live.append(self.proc(2)), lambda: self.say(OTHER, "q2", "theirs")))

    def test_two_answered_conversations_are_ambiguous(self):
        self.assertIsNone(self.turn(lambda: self.say(MINE, "q", "mine"), lambda: self.say(OTHER, "q2", "theirs")))

    def test_old_answer_is_not_returned_before_the_new_one(self):
        self.say(MINE, "q", "old")
        self.say(OTHER, "q2", "theirs")
        self.assertIsNone(self.turn(lambda: self.say(MINE, "q3", None)))

    def test_other_cli_or_other_directory_does_not_block(self):
        self.live += [self.proc(2, cli="claude"), self.proc(3, cwd=self.d)]
        self.assertEqual(self.turn(lambda: self.say(MINE, "q", "mine")), "mine")

    def test_failed_process_scan_reads_nothing(self):
        with mock.patch.object(discovery, "find_sessions", side_effect=OSError("x")):
            self.assertIsNone(self.turn(lambda: self.say(MINE, "q", "mine")))

    def test_conversation_in_another_directory_is_ignored(self):
        self.assertIsNone(self.turn(lambda: self.say(OTHER, "q", "theirs", cwd=self.d)))

    # Aynı cwd'de iki oturum: konuşma, gönderilen metnin TAM kullanıcı mesajı olduğu tek kayıttan bulunur.
    def shared(self, *during, sent=ASK):
        self.live.append(self.proc(2))
        self.report = {}
        return self.turn(*during, sent=sent, report=self.report)

    def test_shared_folder_reads_the_conversation_holding_the_sent_text(self):
        self.assertEqual(self.shared(lambda: self.say(MINE, ASK + "\n", "mine"), lambda: self.say(OTHER, "q2", "theirs")), "mine")
        self.assertEqual(self.report, {})

    def test_shared_folder_same_text_in_two_conversations_is_ambiguous(self):
        self.assertIsNone(self.shared(lambda: self.say(MINE, ASK, "mine"), lambda: self.say(OTHER, ASK, None)))
        self.assertEqual(self.report, {"sid_shared": True})

    def test_shared_folder_partial_or_short_text_does_not_match(self):
        self.assertIsNone(self.shared(lambda: self.say(OTHER, "please " + ASK, "theirs")))
        self.assertEqual(self.report, {"sid_shared": True})
        self.assertIsNone(self.turn(lambda: self.say(OTHER, "devam et", "theirs"), sent="devam et"))

    def test_shared_folder_text_from_before_the_send_does_not_match(self):
        self.say(OTHER, ASK, "old")
        self.assertIsNone(self.shared(lambda: self.say(OTHER, "q2", "theirs")))

    def test_shared_folder_unanswered_message_never_yields_the_previous_reply(self):
        self.say(MINE, "q", "old")
        self.say(OTHER, "q2", "theirs")
        self.assertIsNone(self.shared(lambda: self.say(MINE, ASK, None)))
        self.assertEqual(self.report, {})       # konuşma bulundu, yalnız yanıt gelmedi: neden klasör paylaşımı değil

    def test_second_match_seen_before_the_reply_is_returned_drops_the_first(self):
        real, calls = self.p.live_sid_by_message, []

        def late(*a):
            calls.append(1)
            if len(calls) == 2:
                self.say(OTHER, ASK, None)
            return real(*a)
        with mock.patch.object(self.p, "live_sid_by_message", late):
            self.assertIsNone(self.shared(lambda: self.say(MINE, ASK, "mine")))
        self.assertGreater(len(calls), 1)

    def test_same_text_awaited_by_two_sessions_in_the_folder_is_not_matched(self):
        other = turns._match_begin(self.proc(2), ASK)
        self.addCleanup(turns._match_end, other)
        self.assertIsNone(self.shared(lambda: self.say(MINE, ASK, "mine")))
        self.assertTrue(other["dup"])

    def test_wait_leaves_no_match_record(self):
        self.shared(lambda: self.say(MINE, ASK, "mine"))
        self.assertEqual(turns._MATCHING, [])

    def test_only_session_that_is_slow_is_not_reported_as_shared(self):
        report = {}
        self.assertIsNone(self.turn(sent=ASK, report=report))
        self.assertEqual(report, {})

    # Kimliği bilinmeyen kardeşin metni/bağlamı değnekçi verisine girmez.
    def facts(self):
        prov = mock.MagicMock()
        prov.last_exchange.return_value = {"assistant": "STEWARD-DONE"}
        prov.live_context.return_value = 5
        with mock.patch.object(web, "find_sessions", side_effect=lambda **k: list(self.live)), \
                mock.patch.object(web, "get_provider", return_value=prov), \
                mock.patch.object(web, "_process_started_at", return_value=None), \
                mock.patch.object(web.web_steward, "subagent_active_for", return_value=False), \
                mock.patch.object(web.web_steward, "owner_dialog_for", return_value=(False, 0, "", 0)):
            f = web._session_facts(["s1"])["sessions"]["s1"]
        return f["last_assistant"], f["context_tokens"]

    def test_facts_do_not_attribute_a_sibling_reply(self):
        for s in self.live:
            s.model = ""
        self.assertEqual(self.facts(), ("STEWARD-DONE", 5))
        self.live.append(self.proc(2))
        self.assertEqual(self.facts(), ("", None))
        self.live[0].sid = MINE
        self.assertEqual(self.facts(), ("STEWARD-DONE", 5))


class AmbiguousTest(unittest.TestCase):
    def test_only_unknown_id_with_a_same_cli_sibling_in_the_folder(self):
        def s(pid, cli="codex", cwd="/p", sid=None):
            return types.SimpleNamespace(pid=pid, cli=cli, cwd=cwd, sid=sid)
        for want, me, others in ((True, s(1), [s(1), s(2, cwd="/p/")]), (True, s(1), [s(2, sid="x")]), (False, s(1), [s(1)]),
                                 (False, s(1), [s(2, cli="copilot"), s(3, cwd="/q")]), (False, s(1, sid="x"), [s(2)]),
                                 (False, s(1, cli="claude"), [s(2, cli="claude")])):
            with self.subTest(me=me, others=others):
                self.assertIs(base.conversation_ambiguous(me, others), want)


class ReasonTest(unittest.TestCase):
    """Yanıt okunamayınca ileti gerçek nedeni söyler (klasörü paylaşan oturum), yalnız o durumda."""

    def setUp(self):
        self.s = types.SimpleNamespace(name="w1", cli="codex", cwd="/p", sid=None, pid=1, host="local", role="worker")
        self.prov = mock.MagicMock()
        self.prov.last_exchange.return_value = {"user": "", "assistant": ""}
        self.prov.prepare_input.side_effect = lambda t: t
        self.sent = []
        for target, name, kw in ((web, "_term_resolve", {"return_value": (self.s, None)}), (web, "get_provider", {"return_value": self.prov}),
                                 (web, "open_dialog_reason", {"return_value": ""}), (web, "tmux_send_keys", {"return_value": True}),
                                 (web, "diag_log", {}), (web, "_find_running_for_action", {"return_value": ("exact", [self.s])}),
                                 (web, "is_tmux_backed", {"return_value": True}), (web, "_handover", {"return_value": {"ok": True}}),
                                 (web_orch, "get_provider", {"return_value": self.prov}), (web_orch, "_send_prompt", {"return_value": True}),
                                 (web_orch, "diag_log", {})):
            p = mock.patch.object(target, name, **kw)
            p.start()
            self.addCleanup(p.stop)

    def waiting(self, shared):
        def wait(*a, report=None, sent=None, **k):
            self.sent.append(sent)
            if shared:
                report["sid_shared"] = True
        return mock.patch.object(turns, "wait_for_reply", wait)

    def test_v1(self):
        for shared in (True, False):
            with self.subTest(shared=shared), self.waiting(shared):
                body, status = web._v1_chat_completion({"model": "w1", "messages": [{"role": "user", "content": ASK}]})
                self.assertEqual((status, body["error"]["type"]), (504, "timeout_error"))
                self.assertIs("another session" in body["error"]["message"], shared)
        self.assertEqual(self.sent, [ASK, ASK])

    def test_stop_with_handover(self):
        with self.waiting(True):
            res = web._stop_with_handover("w1", lang="tr")
        self.assertEqual((res["ok"], res["code"]), (False, "handover_timeout"))
        self.assertIn("aynı klasörde", res["error"])
        self.assertEqual(self.sent, [None, None])      # kapatma kararı metin eşlemesine dayanmaz

    def test_orch(self):
        for shared in (True, False):
            with self.subTest(shared=shared), self.waiting(shared):
                r = web_orch._run_turn(self.s, 1, "worker_result", {("local", "w1"): self.s}, ASK, 1.0, threading.Event(), "M", "r1")
                self.assertEqual((r.status, "another session" in r.text), ("timeout", shared))


class CodexTest(_Cases, _Base):
    cli = "codex"

    def setUp(self):
        super().setUp()
        self.day = os.path.join(self.d, "sessions", "2026", "12", "22")
        os.makedirs(self.day)
        self.patch(xp, "SESSIONS_DIR", os.path.join(self.d, "sessions"))
        self.p = xp.CodexProvider()
        self.n = 0

    def say(self, sid, user, assistant, cwd=None, source="cli"):
        path = os.path.join(self.day, f"rollout-2026-12-22T10-00-00-{sid}.jsonl")
        rows = [] if os.path.exists(path) else [
            {"type": "session_meta", "payload": {"id": sid, "cwd": cwd or self.cwd, "source": source}}]
        for role, kind, text in (("user", "input_text", user), ("assistant", "output_text", assistant)):
            if text is not None:
                self.n += 1
                rows.append({"timestamp": f"t{self.n}", "type": "response_item", "payload": {
                    "type": "message", "role": role, "content": [{"type": kind, "text": text}]}})
        with open(path, "a", encoding="utf-8") as f:
            f.writelines(json.dumps(r) + "\n" for r in rows)

    def test_exec_and_desktop_runs_are_not_the_session(self):
        for i, source in enumerate(("exec", "vscode", {"subagent": "review"})):
            sid = OTHER[:-1] + str(i)
            with self.subTest(source=source):
                self.assertIsNone(self.turn(lambda: self.say(sid, "q", "theirs", source=source)))
        self.assertEqual(self.turn(lambda: self.say(MINE, "q", "mine"),
                                   lambda: self.say(OTHER, "q", "theirs", source="exec")), "mine")


class CopilotTest(_Cases, _Base):
    cli = "copilot"

    def setUp(self):
        super().setUp()
        self.db = os.path.join(self.d, "session-store.db")
        self.patch(pp, "SESSION_STORE_DB", self.db)
        self.p = pp.CopilotProvider()
        self.n = 0

    def say(self, sid, user, assistant, cwd=None):
        self.n += 1
        db = sqlite3.connect(self.db)
        db.execute("CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, cwd TEXT, updated_at TEXT)")
        db.execute("CREATE TABLE IF NOT EXISTS turns (session_id TEXT, turn_index INTEGER, user_message TEXT, assistant_response TEXT)")
        db.execute("INSERT OR REPLACE INTO sessions VALUES (?,?,?)", (sid, cwd or self.cwd, f"{self.n:04d}"))
        db.execute("INSERT INTO turns VALUES (?,?,?,?)", (sid, self.n, user, assistant))
        db.commit()
        db.close()

    def test_unreadable_store_at_snapshot_reads_nothing(self):
        with open(self.db, "w") as f:
            f.write("not a database, longer than a header " * 10)
        self.assertIsNone(self.turn(lambda: os.remove(self.db), lambda: self.say(MINE, "q", "mine")))


if __name__ == "__main__":
    unittest.main()
