"""Boşta dürtmeyi bastıran üç hâl (6 Ara iso): uzak koşu bekleyen oturum 4 kez, notunda "dürtüsü gönderme" yazan cops ve
beynin `skip` dediği sesotappr yine dürtülüyordu."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402

NOW = 1_000_000.0
WAIT = "Koşu sürüyor.\nSTEWARD-NEXT: D1 bitince (logs/d1.done) D2 değerlendirmesi"
ETA = "STEWARD-NEXT: sonuçları topla (yaklaşık 16:45)"
PLAIN = "Bir parça bitti."


def plan(txt=PLAIN, idle=3100, notes="", state=None):
    view = sw.SessionView(name="p", running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0,
                          last_activity=NOW - idle, last_assistant=txt)
    projs = {"p": sw.Project(name="p", phase="planned", cadence_minutes=0, notes=notes)}
    cfg = sw.Config(enabled=True, mode="act", claude_idle="act")
    acts, _ = sw.plan_claude_idle([view], projs, state or {}, cfg, NOW, [], open_work=lambda _p: 2, owner_todo=lambda _p: 0,
                                  todo_sha=lambda _p: "")
    return [a.kind for a in acts]


class NudgeHold(unittest.TestCase):
    def test_plain_idle_is_still_nudged(self):
        self.assertEqual(plan(), ["idle_nudge"])

    def test_waiting_for_a_run_holds_two_hours(self):
        for txt in (WAIT, ETA):
            self.assertEqual(plan(txt), [], txt)
            self.assertEqual(plan(txt, idle=sw.NUDGE_WAIT_HOLD_SECONDS + 1), ["idle_nudge"], txt)

    def test_project_note_forbids_nudges(self):
        for note in ("idle/keepwarm/iş-yok dürtüsü gönderme", "Bu oturuma dürtme gönderme.", "no idle nudges here"):
            self.assertEqual(plan(notes=note, idle=10 ** 5), [], note)
        self.assertEqual(plan(notes="dürtme göndermeden önce bak"), ["idle_nudge"])

    def test_brain_skip_holds_one_hour(self):
        self.assertEqual(plan(state={"skip_at": {"p": NOW - 300}}), [])
        self.assertEqual(plan(state={"skip_at": {"p": NOW - sw.NUDGE_SKIP_HOLD_SECONDS - 1}}), ["idle_nudge"])
        self.assertEqual(plan(state={"skip_at": {"baska": NOW}}), ["idle_nudge"])


if __name__ == "__main__":
    unittest.main()
