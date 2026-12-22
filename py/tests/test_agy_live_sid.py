"""agy konuşma kimliği (22 Ara inceleme): yeni oturum klasör önbelleğindeki eski konuşmayı almaz; tur sırasında keşfedilen kimlik ada yazılır; `agy --print`/`agy models` oturum değildir."""
import json
import os
import shutil
import sys
import tempfile
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import statedocs as sd, store as S, turns  # noqa: E402
from claudeops.providers import agy_provider as ap  # noqa: E402

START = 1_000_000.0


class Base(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cops-agy-live-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.convs = os.path.join(self.d, "conversations")
        os.mkdir(self.convs)
        self.cache = os.path.join(self.d, "last_conversations.json")
        self.st = S.Store(os.path.join(self.d, "t.db"))
        self.addCleanup(self.st.close)
        for p in [mock.patch.object(S, "default_store", lambda: self.st), mock.patch("claudeops.paths.CLAUDEOPS_DIR", self.d),
                  mock.patch.object(ap, "AGY_SIDS_JSON", os.path.join(self.d, "agy_sids.json")),
                  mock.patch.object(ap, "CONVERSATIONS_DIR", self.convs), mock.patch.object(ap, "CONVERSATIONS_CACHE", self.cache),
                  mock.patch.dict(os.environ, {"CLAUDEOPS_STORE_BACKEND": "db", "CLAUDEOPS_DIAG_LOG": os.path.join(self.d, "diag.log")})]:
            p.start()
            self.addCleanup(p.stop)
        sd._SYNCED.clear()
        sd._DIRTY.clear()
        self.p = ap.AgyProvider()

    def conv(self, sid, mtime):
        path = os.path.join(self.convs, sid + ".db")
        open(path, "w").close()
        os.utime(path, (mtime, mtime))

    def cached(self, cwd, sid):
        with open(self.cache, "w", encoding="utf-8") as f:
            json.dump({cwd: sid}, f)

    def info(self, name="a", cmd=("agy",)):
        return self.p.extract_info(list(cmd), cwd="/w", session_name=name, started_at=START)


class ExtractInfoTest(Base):
    def test_conversation_older_than_process_is_not_adopted(self):
        self.conv("old", START - 60)
        self.cached("/w", "old")
        self.assertIsNone(self.info()["sid"])
        self.assertEqual(ap._load_agy_sids(), {})

    def test_conversation_written_after_start_is_adopted(self):
        self.conv("new", START + 5)
        self.cached("/w", "new")
        self.assertEqual(self.info()["sid"], "new")
        self.assertEqual(ap._load_agy_sids(), {"a": "new"})

    def test_own_fresh_sid_wins_over_cache(self):
        self.conv("mine", START + 5)
        self.conv("other", START + 9)
        ap._remember_agy_sid("a", "mine")
        self.cached("/w", "other")
        self.assertEqual(self.info()["sid"], "mine")
        self.assertEqual(ap._load_agy_sids(), {"a": "mine"})

    def test_own_stale_sid_is_not_given_to_fresh_process(self):
        self.conv("before", START - 60)
        ap._remember_agy_sid("a", "before")
        self.assertIsNone(self.info()["sid"])

    def test_resume_aliases_in_argv(self):
        for flag in ("--conversation", "--resume", "-r"):
            self.assertEqual(self.info(cmd=("agy", flag, "abc"))["sid"], "abc", flag)


class MatchesProcTest(Base):
    def test_one_shot_and_subcommands_are_not_sessions(self):
        for cmd in (["agy", "--print", "x"], ["agy", "-p", "x"], ["agy", "--prompt", "x"], ["agy", "--mode", "plan", "--print=x"],
                    ["agy", "models"], ["agy", "server", "run"], ["agy", "update"]):
            self.assertFalse(self.p.matches_proc(cmd), cmd)

    def test_interactive_session_still_matches(self):
        for cmd in (["agy"], ["/x/agy", "--model", "m"], ["agy", "-i", "-p"], ["agy", "--conversation", "s", "-i", "models"]):
            self.assertTrue(self.p.matches_proc(cmd), cmd)


class TurnRemembersSidTest(Base):
    def test_sid_discovered_during_turn_is_saved_for_name(self):
        session = types.SimpleNamespace(name="a", cwd="/w", sid=None)
        snap = self.p.snapshot_for_live_sid("/w")
        self.conv("fresh", START + 1)
        with mock.patch.object(self.p, "last_exchange", return_value={"user": "q", "assistant": "ans"}), \
                mock.patch.object(self.p, "busy_status_pattern", return_value=None):
            reply = turns.wait_for_reply(session, self.p, {"user": "", "assistant": ""}, snap, timeout=5, poll=0.01, stable_polls=1)
        self.assertEqual(reply, "ans")
        self.assertEqual(ap._load_agy_sids(), {"a": "fresh"})

    def test_sid_of_another_name_is_not_taken(self):
        ap._remember_agy_sid("b", "theirs")
        self.p.remember_live_sid("a", "theirs")
        self.assertEqual(ap._load_agy_sids(), {"b": "theirs"})


if __name__ == "__main__":
    unittest.main()
