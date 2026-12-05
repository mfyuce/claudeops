"""1 Ara bitlisippr: devir metni yapıştırıldı, Enter tutmadı; kutuda kaldı, 25 dk READY beklendi."""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import tmux_backend as tb  # noqa: E402

RULE = "─" * 40
MSG = "Devir notu yaz.\n\n- ikinci satır\n- üçüncü"


def screen(box):
    return "önceki çıktı\n%s\n❯ %s\n%s\n  durum\n" % (RULE, box, RULE)


class SubmitPending(unittest.TestCase):
    def run_it(self, screens, **kw):
        keys = []
        it = iter(screens)
        last = [screens[-1]]
        with mock.patch.object(tb, "tmux_pane_snapshot", lambda _n: (None, next(it, last[0]))), \
                mock.patch.object(tb, "tmux_send_special_key", lambda _n, k: keys.append(k) or True), \
                mock.patch.object(tb.time, "sleep", lambda _s: None):
            return tb.tmux_submit_pending("x", MSG, **kw), keys

    def test_enter_again_until_box_empties(self):
        for box in ("Devir notu yaz.", "[Pasted text #1 +3 lines]"):
            self.assertEqual(self.run_it([screen(box), screen("")]), (True, ["Enter"]))

    def test_gives_up_when_text_stays(self):
        self.assertEqual(self.run_it([screen("[Pasted text #1 +3 lines]")], tries=2), (False, ["Enter", "Enter"]))

    def test_never_presses_enter_on_foreign_text_dialog_or_unknown(self):
        for s in (screen(""), screen("sahibin yarım cümlesi"), "%s\n❯ 1. Yes\n  2. No\n" % RULE, "kutusuz ekran"):
            self.assertEqual(self.run_it([s]), (True, []), s)


if __name__ == "__main__":
    unittest.main()
