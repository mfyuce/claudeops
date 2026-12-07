"""Devir istendikten sonra sahip konuşmayı sürdürdüyse süre dolunca kapatma yok, yeni devir notu istenir (6 Ara cops:
devir notu 17:30'da yazıldı, sahip 17:34'e dek konuştu, 17:50'de "grace expired" ile kapatıldı)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402

NOW = 1_000_000.0
CFG = sw.Config(enabled=True, mode="act")
SENT = NOW - 40 * 60


def tick(owner_at, state=None, last="sahibe cevap", now=NOW):
    v = sw.SessionView(name="p", running=True, cwd="/w", cli="claude", busy=False, tmux=True, started_at=1.0,
                       last_activity=now - 20 * 60, last_assistant=last, owner_input_at=owner_at)
    projs = {"p": sw.Project(name="p", phase="planned", cadence_minutes=0)}
    st = {"ho_pending": {"p": SENT}} if state is None else state
    res = sw.plan_tick([v], projs, st, CFG, now, [], [])
    acts, new = res[0], res[1]
    return [a.kind for a in acts if a.name == "p" and a.kind in ("handover", "respawn", "stop")], new


class Reask(unittest.TestCase):
    def test_owner_talk_after_request_asks_again_once(self):
        kinds, st = tick(NOW - 16 * 60)
        self.assertEqual(kinds, ["handover"])
        self.assertEqual(st["ho_pending"]["p"], NOW)
        later = NOW + 40 * 60
        kinds, st = tick(later - 16 * 60, state=st, now=later)         # sahip yine konuştu: ikinci kez istenmez
        self.assertEqual(kinds, ["respawn"])
        self.assertNotIn("p", st.get("ho_reasked") or {})

    def test_the_request_itself_is_not_owner_talk(self):
        self.assertEqual(tick(SENT + 5)[0], ["respawn"])
        self.assertEqual(tick(0.0)[0], ["respawn"])

    def test_ready_marker_still_closes(self):
        self.assertEqual(tick(NOW - 16 * 60, last="not yazıldı\nREADY FOR HANDOVER")[0], ["respawn"])


if __name__ == "__main__":
    unittest.main()
