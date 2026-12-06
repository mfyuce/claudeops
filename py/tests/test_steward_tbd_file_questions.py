"""Projenin TOBEDECIDED.md'sindeki açık sahip sorusu değnekçi soru listesine düşer, cevap projeye yazılır (5 Ara)."""
import os
import shutil
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402
from claudeops import tbd_questions as tq  # noqa: E402
from steward_testlib import _Tmp  # noqa: E402

KULTUR = """# TOBEDECIDED

## Raised
- Q19. **A5 R7:** Keep minus 1 / restore. Recommend: keep.
- Q25. **A5 robustness:** fix? Öneri: evet.
- Q16. DECIDED 2026-11-27: sheet written. Enter 100?
- Q37. **Final 1900004115 (öneri 149):** (a) olduğu gibi (b) düşür. Öneri: a.

## Bağlanamayan sahip cevapları (TBD maddesi bulunamadı)
- Sahip cevabı (2026-12-05, değnekçi) [q1] (soru: Q25. A5 dayanıklılık): evet
"""
BUWEB = """# To Be Decided

## Raised
22. **Late final:** (a) accept (b) reject. Recommend: a.
19. CEVAPLANDI 2026-12-03: yazildi. **Round.** (a) write?
23. **Bonus:** nothing to decide here.
"""
FAIZ = """# TOBEDECIDED (faiz)

## #3 Erişim notları
Sahipten bir şey istenmiyor.

## #5 Bot kontrolü
Cevaplandı (29 Kas). Öneri: (a).

## #46 12. bölüme 2024 çalışması (5 Ara)
Seçenekler: (a) eklenir; (b) eklenmez. Öneri: (a).
"""


class Parse(unittest.TestCase):
    def refs(self, text):
        return [i.ref for i in tq.open_items(text)]

    def test_three_patterns_only_open(self):
        self.assertEqual(self.refs(KULTUR), ["Q19", "Q37"])
        self.assertEqual(self.refs(BUWEB), ["madde 22"])
        self.assertEqual(self.refs(FAIZ), ["TBD#46"])

    def test_closed_by_other_line(self):
        self.assertEqual(self.refs(FAIZ + "\n## #47 not\nTBD#46 KAPANDI: eklendi.\n"), [])

    def test_owner_approved_item_awaiting_writing_is_not_open(self):
        doc = ("1. ONERI ONAYLI (sahip 6 Ara), YAZIM BEKLIYOR: **Sheet cells.** (a) write (b) skip. Recommend: a.\n"
               "2. **Late final:** (a) accept (b) reject. Recommend: a.\n")
        self.assertEqual(self.refs(doc), ["madde 2"])

    def test_question_text_starts_with_ref(self):
        self.assertTrue(tq.open_items(KULTUR)[1].text.startswith("[TOBEDECIDED Q37] "))


class Sync(_Tmp):
    def setUp(self):
        super().setUp()
        self.docs = {"kw": KULTUR}

    def sync(self):
        return tq.sync(["kw"], lambda n: self.docs.get(n, ""))

    def test_once_per_item_silent_and_outside_limits(self):
        for t in ("birinci ayrı konu hakkında karar ne olsun", "ikinci bambaşka mesele için onay verir misiniz",
                  "üçüncü iş: sunucu taşınsın mı yoksa kalsın mı"):
            sw.add_question("kw", t, source="s")
        self.sync()
        self.sync()
        mine = [q for q in sw.load_questions() if tq.is_tbd_file(q)]
        self.assertEqual(sorted(q.text.split("]")[0] for q in mine), ["[TOBEDECIDED Q19", "[TOBEDECIDED Q37"])
        self.assertTrue(all(q.notified_at for q in mine))
        self.assertEqual(len(tq.engine_view(sw.load_questions())), 3)      # motor bunları "bekleyen soru" saymaz
        digest = sw.pending_digest_text(sw.load_questions(), time.time() + 10 ** 6)
        self.assertNotIn("TOBEDECIDED Q37", digest or "")
        self.assertEqual(sw.handover_questions_note(mine, "kw"), "")

    def test_shared_file_asked_once_and_without_recommendation_skipped(self):
        self.docs["kw2"] = self.docs["kw"]
        tq.sync(["kw2", "kw"], lambda n: self.docs[n])
        self.assertEqual(len(sw.open_questions()), 2)
        self.assertEqual(tq.open_items("- Q1. only a question?\n"), [])

    def test_session_question_not_merged_into_file_question(self):
        self.sync()
        text = next(q.text for q in sw.load_questions() if "Q37" in q.text)
        q = sw.add_question("kw", text, source="s")
        self.assertFalse(tq.is_tbd_file(q))

    def test_per_project_cap_newest_first(self):
        self.docs["kw"] = "".join(f"- Q{n}. soru {n}? Öneri: a.\n" for n in range(1, 12))
        self.sync()
        refs = sorted(int(q.source.split("Q")[1]) for q in sw.load_questions())
        self.assertEqual(refs, [7, 8, 9, 10, 11])

    def test_closed_in_file_closes_question_unreadable_does_not(self):
        self.sync()
        self.docs["kw"] = ""
        self.sync()
        self.assertEqual(len(sw.open_questions()), 2)
        self.docs["kw"] = KULTUR.replace("- Q37. **Final", "- Q37. DECIDED **Final")
        self.sync()
        self.assertEqual([q.source for q in sw.open_questions()], ["tbd-file:Q19"])
        self.assertEqual(sw.undelivered_answers(), [])

    def test_answer_reaches_project_file_and_is_not_reasked(self):
        from claudeops.commands import web_steward as ws
        cwd = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, cwd, True)
        path = os.path.join(cwd, "TOBEDECIDED.md")
        with open(path, "w", encoding="utf-8") as f:
            f.write(KULTUR)
        self.sync()
        q = next(q for q in sw.open_questions() if "Q37" in q.text)
        with mock.patch.object(ws, "_cwd_resolver", return_value=lambda n: cwd):
            r = ws.http_answer({"id": q.id, "answer": "a"}, "default")
        self.assertEqual(r["persisted"]["tbd"], "written")
        with open(path, encoding="utf-8") as f:
            self.docs["kw"] = f.read()
        self.assertEqual([i.ref for i in tq.open_items(self.docs["kw"])], ["Q19"])
        self.sync()
        self.assertEqual([x.source for x in sw.open_questions()], ["tbd-file:Q19"])


if __name__ == "__main__":
    unittest.main()
