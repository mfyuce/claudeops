"""TBD#397 madde 5 (sahip, 4 Ara): satır sonuyla biten ama ayrıştırılamayan (ya da UTF-8 olmayan) kullanım satırı içindeki
isteği sayılamaz: açık günlük tavanı ve inceleme bütçe kapısı bunu "0 harcama" saymaz, reddeder. Satır sonusuz SON satır şu
an yazılıyor olabilir: o ve boş satır sorun değildir. Rust eşi: `cops-providers` `tests/usage_two_copies.rs`
(`a_complete_unparsable_line_is_uncountable_and_a_torn_tail_is_not`), `parity_ledger` `ayristirilamayan-*`."""
import json
import os
import shutil
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from claudeops import review as rv  # noqa: E402
from claudeops import ucli_cost  # noqa: E402

GOOD = json.dumps({"t": 0, "usage": {"prompt_tokens": 1000, "completion_tokens": 0}})


def good(t_ms=None):
    return json.dumps({"t": time.time() * 1000.0 if t_ms is None else t_ms,
                       "usage": {"prompt_tokens": 1_000_000, "completion_tokens": 0}}) + "\n"


class _Ledger(unittest.TestCase):
    def setUp(self):
        self.base = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.base, True)
        p = mock.patch("claudeops.settings.SETTINGS_JSON", os.path.join(self.base, "yok", "settings.json"))
        p.start()
        self.addCleanup(p.stop)
        for fn in (ucli_cost.invalidate, rv._BAD_SEEN.clear):
            fn()
            self.addCleanup(fn)
        p = mock.patch.object(rv, "diag_log", lambda *a, **k: None)
        p.start()
        self.addCleanup(p.stop)

    def put(self, data, name="a.jsonl"):
        path = os.path.join(self.base, name)
        with open(path, "wb") as f:
            f.write(data if isinstance(data, bytes) else data.encode())
        return path

    def cap(self, cap):
        return mock.patch.object(ucli_cost, "ucli_cost_config",
                                 lambda: {"daily_cap_usd": cap, "credit_total_usd": 0.0, "cache_ttl": "5m"})

    def reserve(self):
        ucli_cost.reserve("s", base=self.base)
        ucli_cost.release("s")


COMPLETE_BROKEN = [
    '{"t": 5, "usage": {"prompt_to\n',          # yarıda kesilip ardına satır sonu gelmiş kayıt
    "{bozuk}\n",
    "x\r\n",
    '{"t": 1}{"t": 2}\n',                          # iki kayıt yapışmış (ikinci yazar araya girmiş)
]
FINE = [
    "\n",
    "   \t\r\n",
    "[]\n",
    "5\n",
    '{"usage": null}\n',
]


class CompleteUnparsableLineRefuses(_Ledger):
    def test_scan_reports_the_line(self):
        for body in COMPLETE_BROKEN:
            path = self.put(good() + body + good())
            usd, why = rv._scan_usage(path, "", 0.0, 1.0)
            self.assertEqual(why, "ayrıştırılamayan satır", repr(body))
            self.assertGreater(usd, 0, repr(body))         # öteki satırlar yine sayılır

    def test_non_utf8_complete_line(self):
        path = self.put(good().encode() + b"\xff\xfe\n" + good().encode())
        self.assertEqual(rv._scan_usage(path, "", 0.0, 1.0)[1], "ayrıştırılamayan satır")

    def test_open_cap_refuses(self):
        for body in COMPLETE_BROKEN:
            self.put(good() + body)
            with self.cap(10.0), self.assertRaises(ValueError) as cm:
                ucli_cost.reserve("s", base=self.base)
            self.assertNotIsInstance(cm.exception, ucli_cost.DailyCapExceeded)
            self.assertIn("a.jsonl: ayrıştırılamayan satır", str(cm.exception), repr(body))
        with self.cap(0.0):
            self.reserve()          # tavan kapalı: denetim yok

    def test_review_budget_gate_refuses(self):
        root = os.path.join(self.base, "reviews")
        path = os.path.join(root, "p", "anthropic", "claude-sonnet-5-5", "a.usage.jsonl")
        os.makedirs(os.path.dirname(path))
        with open(path, "w", encoding="utf-8") as f:
            f.write(GOOD + "\n{bozuk\n")
        self.assertEqual(rv._anthropic_spend(root)[1],
                         os.path.join("p", "anthropic", "claude-sonnet-5-5", "a.usage.jsonl") + ": ayrıştırılamayan satır")


class TornTailAndBlankLinesDoNotBlock(_Ledger):
    def test_torn_last_line_is_skipped(self):
        for tail in ('{"t": 5, "usage": {"prompt_to', "{", b"\xc4", "x\r"):
            data = good().encode() + (tail if isinstance(tail, bytes) else tail.encode())
            path = self.put(data)
            self.assertEqual(rv._scan_usage(path, "", 0.0, 1.0)[1], "", repr(tail))
            with self.cap(10.0):
                self.reserve()

    def test_blank_and_non_record_lines(self):
        for body in FINE:
            path = self.put(good() + body + good())
            self.assertEqual(rv._scan_usage(path, "", 0.0, 1.0)[1], "", repr(body))
            with self.cap(10.0):
                self.reserve()


class _Growing:
    """Okuma sırasında büyüyen dosya: ilk `readline` yarım satırı (o anki dosya sonu) verir, sonraki yazarın eklediği kalanı."""

    def __init__(self, *chunks):
        self.chunks = list(chunks)

    def readline(self, limit=-1):
        return self.chunks.pop(0) if self.chunks else b""


class ReadingStopsAtTheTornTail(_Ledger):
    def test_the_rest_written_meanwhile_is_not_a_separate_broken_line(self):
        head, rest = good()[:30].encode(), good()[30:].encode()
        self.assertEqual(list(rv._usage_lines(_Growing(b'{"t": 1}\n', head, rest))), [b'{"t": 1}\n', head])

    def test_a_concurrent_appender_never_flags_the_ledger(self):
        import subprocess
        path = self.put(b"")
        line = good()
        head, rest = line[:len(line) // 2], line[len(line) // 2:].rstrip("\n")
        script = (f"i=0; while [ $i -lt 300 ]; do printf '%s' '{head}' >> {path}; printf '%s\\n' '{rest}' >> {path}; "
                  "i=$((i+1)); done")
        writer = subprocess.Popen(["/bin/sh", "-c", script])
        try:
            deadline = time.monotonic() + 60
            while writer.poll() is None and time.monotonic() < deadline:
                self.assertEqual(rv._scan_usage(path, "", 0.0, 1.0)[1], "")
        finally:
            writer.kill() if writer.poll() is None else None
            writer.wait(timeout=10)
        self.assertEqual(rv._scan_usage(path, "", 0.0, 1.0)[1], "")


if __name__ == "__main__":
    unittest.main()
