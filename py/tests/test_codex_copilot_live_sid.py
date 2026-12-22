"""Kimliği bilinmeyen (yeni açılmış) codex/copilot oturumunun turu yalnız KENDİ konuşmasından okunur: aynı cwd'deki kardeş
oturumun, `codex exec` koşusunun ya da eski konuşmanın cevabı dönmez; sahiplik belirsizse yanıt yok (kapalı yön)."""
import json
import os
import shutil
import sqlite3
import sys
import tempfile
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import discovery, turns  # noqa: E402
from claudeops.providers import codex_provider as xp  # noqa: E402
from claudeops.providers import copilot_provider as pp  # noqa: E402

MINE = "11111111-1111-1111-1111-111111111111"
OTHER = "22222222-2222-2222-2222-222222222222"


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

    def turn(self, *during):
        """Taban + anlık görüntü, sonra (mesaj gönderilmiş gibi) `during` yazımları, sonra bekleme."""
        s = self.live[0]
        baseline = self.p.last_exchange(s.cwd, None)
        snap = self.p.snapshot_for_live_sid(s.cwd)
        marker = turns.reply_marker(self.p, s.cwd, None)
        for step in during:
            step()
        return turns.wait_for_reply(s, self.p, baseline, snap, timeout=0.3, poll=0.01, baseline_marker=marker)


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
