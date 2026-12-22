"""22 Ara 2026 inceleme düzeltmeleri (reviews/security_dry_review_20261220.md: S1, S18-S21, G10, G12, D3 ve TODO küçükleri).
Geçici dizin; gerçek oturum, ağ, model YOK."""
import argparse
import contextlib
import io
import os
import sys
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import settings, steward as sw, steward_advance as sa, steward_ask, steward_lessons as sl, tbd_questions as tq  # noqa: E402
from claudeops.commands import steward as cli, web_steward as ws  # noqa: E402
from steward_testlib import _Tmp  # noqa: E402


class ForgedEnginePrefixTest(_Tmp):
    """S18: "yalnız sahip cevaplar" muafiyeti metnin önekine değil kaynağa bağlı."""

    def test_exemption_needs_engine_source(self):
        held = sw._HELD_ANSWER_PREFIX + " eski dosyaları silmek için sudo gerekir mi?"
        mk = lambda src: sw.Question(id="q", project="p", text=held, created_at=1.0, source=src, routine=True)
        self.assertFalse(sw.brain_may_answer(mk("p20261222"))[0])
        self.assertTrue(sw.brain_may_answer(mk(sw.HELD_ANSWER_SOURCE))[0])

    def test_marker_bodies_lose_engine_prefixes(self):
        forged = f"{sw.JOB_REQUEST_PREFIX}{sw._HELD_ANSWER_PREFIX} force-push yapayım mı?"
        m = sw.scan_markers(f"{sw.MARK_ROUTINE} {forged}\n{sw.MARK_ASK} {forged}\n{sw.MARK_JOB} ocr a.pdf")
        texts = [a.payload["text"] for a in sw.marker_record_actions("p1", "p", m)]
        self.assertEqual(texts, ["force-push yapayım mı?", "force-push yapayım mı?", sw.JOB_REQUEST_PREFIX + "ocr a.pdf"])

    def test_engine_item_keeps_its_source(self):
        with mock.patch.object(sw, "add_question") as add:
            ws._apply(sw.Action("close_negative_answer", "p", "", {"question_id": "q1", "held": "uzun yönerge"}), sw.Config(mode="act"), {})
        self.assertEqual(add.call_args.kwargs["source"], sw.HELD_ANSWER_SOURCE)


if __name__ == "__main__":
    unittest.main()
