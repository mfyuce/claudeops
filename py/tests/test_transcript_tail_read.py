"""Büyük transkript okuma (29 Kas node_b askısı): son mesajlar dosya sonundan, geçmiş artımlı okunur."""
import json
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from claudeops import jsonbound  # noqa: E402
from claudeops.providers import claude_provider as cp  # noqa: E402


def _line(t, text, **kw):
    return json.dumps(dict({"type": t, "message": {"content": text}}, **kw), ensure_ascii=False).encode() + b"\n"


class Base(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.path = Path(d.name) / "s.jsonl"
        self.path.write_bytes(b"")
        patcher = mock.patch.object(cp, "jsonl_path_for", return_value=self.path)
        patcher.start()
        self.addCleanup(patcher.stop)
        cp._HISTORY_CACHE.clear()
        self.addCleanup(cp._HISTORY_CACHE.clear)
        self.p = cp.ClaudeProvider()
        self.parsed = []
        real = cp._parse_row
        counter = mock.patch.object(cp, "_parse_row", side_effect=lambda raw: self.parsed.append(raw) or real(raw))
        counter.start()
        self.addCleanup(counter.stop)

    def write(self, *lines, mode="ab"):
        with self.path.open(mode) as f:
            f.write(b"".join(lines))

    def texts(self):
        return [e["text"] for e in self.p.full_history("/x", "s")]


class TailReadTest(Base):
    def test_last_exchange_and_role_do_not_parse_the_whole_file(self):
        self.write(*[_line("assistant", f"eski {i}") for i in range(500)], _line("user", "soru"), _line("assistant", "cevap"))
        self.assertEqual(self.p.last_exchange("/x", "s"), {"user": "soru", "assistant": "cevap"})
        self.assertEqual(self.p.last_message_role("/x", "s"), "assistant")
        self.assertLessEqual(len([r for r in self.parsed if r]), 5)

    def test_lines_across_chunk_boundaries_and_all_line_endings(self):
        raw = ("ilk\r\nikinci ü\rüçüncü uzun " + "x" * 50 + "\n\nson").encode()
        self.path.write_bytes(raw)
        for size in (1, 2, 3, 7, 64, 10_000):
            with self.subTest(size=size), mock.patch.object(cp, "_BACK_CHUNK_BYTES", size):
                self.assertEqual([ln for ln in cp._lines_newest_first(self.path) if ln],
                                 [ln for ln in reversed(raw.splitlines()) if ln])

    def test_user_far_before_answer_and_missing_user(self):
        self.write(_line("user", "uzak soru"), *[_line("user", [{"type": "tool_result"}]) for _ in range(200)],
                   _line("assistant", "cevap"))
        with mock.patch.object(cp, "_BACK_CHUNK_BYTES", 128):
            self.assertEqual(self.p.last_exchange("/x", "s"), {"user": "uzak soru", "assistant": "cevap"})
        self.write(_line("assistant", "yalnız"), mode="wb")
        self.assertEqual(self.p.last_exchange("/x", "s"), {"user": "", "assistant": "yalnız"})


class IncrementalHistoryTest(Base):
    def test_only_appended_lines_are_parsed(self):
        self.write(*[_line("user", f"m{i}") for i in range(100)])
        self.assertEqual(len(self.texts()), 100)
        self.parsed.clear()
        self.assertEqual(len(self.texts()), 100)
        self.assertEqual(self.parsed, [])
        self.write(_line("assistant", "yeni"))
        self.assertEqual(self.texts()[-1], "yeni")
        self.assertEqual(len(self.parsed), 1)

    def test_half_written_last_line_is_returned_once(self):
        full = _line("assistant", "tam")
        self.write(_line("user", "soru"), full.rstrip(b"\n"))
        self.assertEqual(self.texts(), ["soru", "tam"])
        self.write(b"\n")
        self.assertEqual(self.texts(), ["soru", "tam"])
        self.write(full[:10])
        self.assertEqual(self.texts(), ["soru", "tam"])
        self.write(full[10:])
        self.assertEqual(self.texts(), ["soru", "tam", "tam"])

    def test_rewritten_truncated_or_replaced_file_is_read_again(self):
        self.write(_line("user", "aaaa"), _line("user", "bbbb"))
        self.assertEqual(self.texts(), ["aaaa", "bbbb"])
        self.write(_line("user", "c"), mode="wb")                                   # kısaldı
        self.assertEqual(self.texts(), ["c"])
        self.write(_line("user", "yeniden yazılmış uzun içerik"), mode="wb")         # aynı inode, daha uzun
        self.assertEqual(self.texts(), ["yeniden yazılmış uzun içerik"])
        other = self.path.with_suffix(".tmp")
        other.write_bytes(_line("user", "başka dosya, daha da uzun bir içerik ile"))
        os.replace(other, self.path)
        self.assertEqual(self.texts(), ["başka dosya, daha da uzun bir içerik ile"])

    def test_returned_entries_are_copies_and_cache_is_bounded(self):
        self.write(_line("user", "soru"))
        self.p.full_history("/x", "s")[0]["text"] = "bozuldu"
        self.assertEqual(self.texts(), ["soru"])
        for i in range(cp._HISTORY_CACHE_MAX + 3):
            other = self.path.parent / f"{i}.jsonl"
            other.write_bytes(_line("user", "x"))
            cp._history_of(other)
        self.assertEqual(len(cp._HISTORY_CACHE), cp._HISTORY_CACHE_MAX)

    def test_concurrent_polls_parse_the_file_once(self):
        self.write(*[_line("user", f"m{i}") for i in range(2000)])
        results = []
        threads = [threading.Thread(target=lambda: results.append(len(self.texts()))) for _ in range(8)]
        for t in threads:
            t.start()
        for t in threads:
            t.join(30)
        self.assertEqual(results, [2000] * 8)
        self.assertEqual(len([r for r in self.parsed if r]), 2000)


class SurrogateGuardTest(unittest.TestCase):
    def test_tree_is_walked_only_when_a_surrogate_is_possible(self):
        with mock.patch.object(jsonbound, "_replace_lone_surrogates", side_effect=lambda v: v) as walk:
            jsonbound.loads('{"a": "düz \\u00fc \\n metin"}')
            jsonbound.loads(b'{"a": "x"}')
            walk.assert_not_called()
            for text in ('{"a": "\\ud83d"}', '{"a": "\\uDC00"}', '{"a": "\ud800"}', b'{"a": "\\udbff"}'):
                walk.reset_mock()
                jsonbound.loads(text)
                walk.assert_called_once()
        self.assertEqual(jsonbound.loads('{"\\ud83d": "\\uD83D"}'), {"�": "�"})


if __name__ == "__main__":
    unittest.main()
