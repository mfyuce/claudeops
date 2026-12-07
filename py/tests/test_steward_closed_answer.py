"""`cops close` ile kapatılan projeye sahip cevabı oturum AÇMAZ; cevap bekler (7 Ara rsstew: "answer → start" 8 kez
denendi, loop_break). Süpürme sorusuna açık "aç" cevabı eskisi gibi açar.

Çalıştırma: python3 -m unittest discover -s py/tests"""
import dataclasses
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402

NOW = 100000.0


def plan(phase, closed, text="Hangi renk?", answer="mavi"):
    cfg = sw.Config(enabled=True)
    world = dataclasses.replace(sw.world_for("default", {"owners": {"p": "default"}}, cfg.brain_name, None, owned={}),
                                closed=frozenset(closed))
    q = sw.Question(id="q1", project="p", text=text, status="answered", answer=answer, created_at=NOW - 100,
                    answered_at=NOW - 50)
    acts, _ = sw.plan_tick([], {"p": sw.Project(name="p", phase=phase)}, {}, cfg, NOW, [q], [], world=world)
    return [(a.kind, a.reason) for a in acts if a.name == "p"]


class ClosedProjectAnswer(unittest.TestCase):
    def test_open_project_still_starts(self):
        for phase in ("planned", "paused"):
            self.assertIn(("start", "answer → start"), plan(phase, [], answer="evet"), phase)

    def test_closed_project_is_not_started_by_an_answer_and_phase_is_untouched(self):
        for phase in ("planned", "paused", "done"):
            got = plan(phase, ["p"], answer="evet")
            self.assertNotIn(("start", "answer → start"), got, phase)
            self.assertNotIn("set_phase", [k for k, _ in got], phase)

    def test_explicit_open_answer_to_sweep_question_still_opens(self):
        text = "p duraklatılmış, TODO.md'sinde 3 açık madde var. Açayım mı?"
        self.assertTrue(sw._PAUSED_SWEEP_RE.match(text), "test sorusu süpürme kalıbına uymalı")
        self.assertIn(("start", "answer → start"), plan("paused", ["p"], text=text, answer="Aç"))


if __name__ == "__main__":
    unittest.main()
