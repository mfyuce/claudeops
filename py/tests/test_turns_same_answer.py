"""Aynı soru iki kez sorulup cevap birebir aynı gelirse de "yeni yanıt" tanınır (`reply_marker`).

`last_exchange` yalnız metin döndürdüğü için taban çizgisinden fark çıkmıyor, `/v1` ve yerel orch zaman aşımına
düşüyordu. İşaret yalnız YENİ asistan mesajı yazılınca ilerler; yalnız kullanıcı mesajı eklenince ilerlemez."""
import json
import os
import sqlite3
import sys
import tempfile
import threading
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from claudeops import turns  # noqa: E402
from claudeops.providers import agy_provider, claude_provider, codex_provider, copilot_provider  # noqa: E402
from claudeops.providers.base import CliProvider  # noqa: E402
from test_agy_compaction_view import _ld  # noqa: E402

SAME = {"user": "soru", "assistant": "yanit"}
S = SimpleNamespace(name="x", cwd="/w", sid="s")


class Prov:
    """Her yoklamada `(çift, işaret)` dizisinin sıradaki adımı; dizi bitince sonuncusu."""

    def __init__(self, steps, pattern=None):
        self.steps, self.i, self.pattern = steps, 0, pattern

    def busy_status_pattern(self):
        return self.pattern

    def reply_marker(self, cwd, sid):
        return self.steps[min(self.i, len(self.steps) - 1)][1]

    def last_exchange(self, cwd, sid):
        exchange = self.steps[min(self.i, len(self.steps) - 1)][0]
        self.i += 1
        return exchange


def _wait(provider, **kw):
    with mock.patch.object(turns.time, "sleep"), mock.patch.object(turns, "is_busy_now", return_value=False):
        return turns.wait_for_reply(S, provider, dict(SAME), timeout=0.2, poll=0, stable_polls=2, **kw)


class WaitSameAnswer(unittest.TestCase):
    def test_new_marker_with_identical_text_is_a_reply(self):
        for pattern in (None, "Esc"):
            p = Prov([(dict(SAME), "m1"), (dict(SAME), "m2")], pattern)
            self.assertEqual(_wait(p, baseline_marker="m1"), "yanit", pattern)

    def test_unchanged_marker_times_out(self):
        for pattern in (None, "Esc"):
            self.assertIsNone(_wait(Prov([(dict(SAME), "m1")], pattern), baseline_marker="m1"), pattern)

    def test_unknown_marker_keeps_old_behaviour(self):
        self.assertIsNone(_wait(Prov([(dict(SAME), "m2")]), baseline_marker=None))
        self.assertIsNone(_wait(Prov([(dict(SAME), None)]), baseline_marker="m1"))

    def test_provider_without_method(self):
        p = SimpleNamespace(busy_status_pattern=lambda: None, last_exchange=lambda c, s: dict(SAME))
        self.assertIsNone(_wait(p, baseline_marker="m1"))
        self.assertIsNone(turns.reply_marker(p, "/w", "s"))

    def test_marker_moving_during_read_is_not_paired_with_old_text(self):
        # Çift okunurken yeni asistan mesajı yazıldı: eldeki metin o işarete ait değil, sonraki yoklama beklenir.
        class Racing:
            n = 0
            written = False

            def busy_status_pattern(self):
                return "Esc"

            def reply_marker(self, cwd, sid):
                return "m2" if self.written else "m1"

            def last_exchange(self, cwd, sid):
                self.n += 1
                old = not self.written
                self.written = True
                return {"user": "soru", "assistant": "eski" if old else "yeni"}

        with mock.patch.object(turns.time, "sleep"), mock.patch.object(turns, "is_busy_now", return_value=False):
            got = turns.wait_for_reply(S, Racing(), {"user": "soru", "assistant": "eski"}, timeout=5, poll=0,
                                       baseline_marker="m1")
        self.assertEqual(got, "yeni")

    def test_base_default_is_unsupported(self):
        self.assertIsNone(CliProvider.reply_marker(None, "/w", "s"))


def _jsonl(path, rows):
    with open(path, "a", encoding="utf-8") as f:
        for row in rows:
            f.write(json.dumps(row) + "\n")


class ClaudeMarker(unittest.TestCase):
    def test_advances_only_on_assistant(self):
        def u(t):
            return {"type": "user", "uuid": "u" + t, "message": {"role": "user", "content": t}}

        def a(uid, **kw):
            return dict({"type": "assistant", "uuid": uid,
                         "message": {"role": "assistant", "content": [{"type": "text", "text": "y"}]}}, **kw)

        with tempfile.TemporaryDirectory() as d, mock.patch.object(claude_provider, "PROJECTS_DIR", d):
            p = claude_provider.ClaudeProvider()
            os.makedirs(os.path.join(d, claude_provider._encode_cwd("/w")))
            path = os.path.join(d, claude_provider._encode_cwd("/w"), "s.jsonl")
            self.assertIsNone(p.reply_marker("/w", "s"))
            _jsonl(path, [u("1"), a("A1")])
            first = p.reply_marker("/w", "s")
            self.assertIsNotNone(first)
            _jsonl(path, [u("1"), a("S", isSidechain=True)])
            self.assertEqual(p.reply_marker("/w", "s"), first)
            _jsonl(path, [a("A2")])
            self.assertNotEqual(p.reply_marker("/w", "s"), first)


class CodexMarker(unittest.TestCase):
    def test_advances_only_on_assistant(self):
        def msg(role, ts):
            kind = "output_text" if role == "assistant" else "input_text"
            return {"timestamp": ts, "type": "response_item",
                    "payload": {"type": "message", "role": role, "content": [{"type": kind, "text": "x"}]}}

        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "r.jsonl")
            p = codex_provider.CodexProvider()
            with mock.patch.object(codex_provider.CodexProvider, "_rollout_path", lambda *a: path):
                self.assertIsNone(p.reply_marker("/w", "s"))          # dosya yok
                _jsonl(path, [msg("user", "t1"), msg("assistant", "t2")])
                first = p.reply_marker("/w", "s")
                self.assertIsNotNone(first)
                _jsonl(path, [msg("user", "t3")])
                self.assertEqual(p.reply_marker("/w", "s"), first)
                _jsonl(path, [msg("assistant", "t4")])
                self.assertNotEqual(p.reply_marker("/w", "s"), first)


class AgyMarker(unittest.TestCase):
    def test_advances_only_on_assistant_text(self):
        user, ai = _ld(19, _ld(2, b"s")), _ld(20, _ld(1, b"c"))
        with tempfile.TemporaryDirectory() as d, mock.patch.object(agy_provider, "CONVERSATIONS_DIR", d):
            p = agy_provider.AgyProvider()
            self.assertIsNone(p.reply_marker("/w", "abc"))
            db = sqlite3.connect(os.path.join(d, "abc.db"))
            db.execute("CREATE TABLE steps (idx INTEGER, step_type INTEGER, step_payload BLOB)")

            def add(*row):
                db.execute("INSERT INTO steps VALUES (?,?,?)", row)
                db.commit()

            add(0, 14, user)
            add(1, 15, ai)
            first = p.reply_marker("/w", "abc")
            self.assertIsNotNone(first)
            add(2, 14, user)
            add(3, 15, _ld(20, b""))
            self.assertEqual(p.reply_marker("/w", "abc"), first)
            add(4, 15, ai)
            self.assertNotEqual(p.reply_marker("/w", "abc"), first)
            db.close()


class CopilotMarker(unittest.TestCase):
    def test_advances_only_on_assistant_response(self):
        with tempfile.TemporaryDirectory() as d:
            store = os.path.join(d, "store.db")
            with mock.patch.object(copilot_provider, "SESSION_STORE_DB", store):
                p = copilot_provider.CopilotProvider()
                self.assertIsNone(p.reply_marker("/w", "s"))
                db = sqlite3.connect(store)
                db.execute("CREATE TABLE turns (session_id TEXT, turn_index INTEGER, user_message TEXT, "
                           "assistant_response TEXT)")

                def add(idx, answer):
                    db.execute("INSERT INTO turns VALUES ('s',?,'soru',?)", (idx, answer))
                    db.commit()

                add(0, "y")
                first = p.reply_marker("/w", "s")
                self.assertIsNotNone(first)
                add(1, None)
                self.assertEqual(p.reply_marker("/w", "s"), first)
                add(2, "y")
                self.assertNotEqual(p.reply_marker("/w", "s"), first)
                db.close()


class OrchPassesBaselineMarker(unittest.TestCase):
    def test_local_turn_captures_marker_before_send(self):
        from claudeops.commands import web_orch
        order = []
        prov = SimpleNamespace(
            last_exchange=lambda c, s: dict(SAME), snapshot_for_live_sid=lambda c: None,
            reply_marker=lambda c, s: order.append("marker") or "m1")
        session = SimpleNamespace(name="x", cwd="/w", sid="s", cli="claude")
        p = SimpleNamespace(host="local", name="x", role="worker", cli="claude")
        with mock.patch.object(web_orch, "get_provider", return_value=prov), \
                mock.patch.object(web_orch, "_deliverable", return_value="soru"), \
                mock.patch.object(web_orch, "_send_prompt", side_effect=lambda *a, **k: order.append("send") or True), \
                mock.patch.object(web_orch.turns, "wait_for_reply",
                                  side_effect=lambda *a, **k: order.append(k.get("baseline_marker")) or "ok"):
            web_orch._run_turn(p, 1, "worker_result", {("local", "x"): session}, "soru", 5.0,
                               threading.Event(), None, "run")
        self.assertEqual(order, ["marker", "send", "m1"])


if __name__ == "__main__":
    unittest.main()
