"""cops'un sahip adına verdiği "Paused kalsın" sahibinki gibi sayılır: TODO satırı yazılmaz, süpürme yeniden açmaz (5 Ara)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402


class OnBehalf(unittest.TestCase):
    def test_hold_is_negative_and_not_an_action(self):
        for a in ("Paused kalsın", "hayır", "bekle"):
            t = sw.ON_BEHALF_PREFIX + a
            self.assertTrue(sw.is_negative_answer(t), t)
            self.assertFalse(sw.is_open_answer(t), t)
            self.assertFalse(sw.answer_has_action(t), t)

    def test_open_and_instruction_unchanged(self):
        self.assertTrue(sw.is_open_answer(sw.ON_BEHALF_PREFIX + "Aç"))
        self.assertTrue(sw.answer_has_action(sw.ON_BEHALF_PREFIX + "node_b adımını atla, açılınca yap"))


if __name__ == "__main__":
    unittest.main()
