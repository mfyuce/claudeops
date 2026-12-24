"""Cevaplanmış "Açayım mı?" süpürme sorusu yeniden açılmaz (5-6 Ara hittite/wg_zk_pqs: "Paused kalsın" cevabından sonra
soru tam 24 saatte bir yeniden geldi). "Aç" demeyen cevaptan sonra yalnız GERÇEKTEN yeni iş gelirse sorulur; cevabın
TODO'ya yazdığı `(sahip cevabı q…)` satırı yeni iş sayılmaz.

Çalıştırma: python3 -m unittest discover -s py/tests"""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402

NOW = 10_000_000.0


def sweep(open_items, answer=None, asked_items=3, status="answered"):
    qs = []
    if answer is not None or status == "open":
        qs = [sw.Question(id="q1", project="p", text=sw.paused_sweep_text("p", asked_items), status=status,
                          answer=answer or "", created_at=NOW - 90000, answered_at=NOW - 80000, delivered_at=NOW - 70000)]
    acts, _ = sw.plan_tick([], {"p": sw.Project(name="p", phase="paused")}, {"todo_seen": {"p": "eski"}}, sw.Config(enabled=True),
                           NOW, qs, [], open_work=lambda p: open_items, todo_sha=lambda p: "yeni")
    return [a.kind for a in acts if a.name == "p"]


class AnsweredSweep(unittest.TestCase):
    def test_never_asked_is_asked(self):
        self.assertEqual(sweep(3), ["ask_user"])

    def test_hold_answer_is_not_asked_again_even_with_the_answer_line(self):
        for answer in ("Paused kalsın", "(sahip adına cops) Paused kalsın", "hayır", "node_b gelene dek"):
            for n in (2, 3, 4):      # 4 = eski 3 + cevabın kendi TODO satırı
                self.assertEqual(sweep(n, answer), [], (answer, n))

    def test_real_new_work_after_hold_is_asked(self):
        self.assertEqual(sweep(5, "Paused kalsın"), ["ask_user"])

    def test_open_answer_does_not_mute_the_next_sweep(self):
        self.assertEqual(sweep(3, "Aç"), ["ask_user"])


if __name__ == "__main__":
    unittest.main()
