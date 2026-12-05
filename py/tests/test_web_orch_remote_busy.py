"""Uzak meşguliyet denetimi yalnız pane'in alt kısmına bakar (yerel `turns.is_busy_now` gibi).

`/api/term/output`'un tam karesi 2000 satıra kadar scrollback taşır; oradaki eski "esc to interrupt"
(ya da konuşmada geçen aynı sözcükler) oturumu sürekli meşgul gösteriyordu.
"""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from claudeops.commands import web_orch  # noqa: E402

PATTERN = "esc to interrupt"


def _busy(text, rows=24):
    frame = {"ok": True, "text": text, "rows": rows}
    with mock.patch.object(web_orch.web_hosts, "proxy_get", return_value=(frame, 200)):
        return web_orch._remote_busy_now("h", "s", PATTERN)


class RemoteBusyTest(unittest.TestCase):
    def test_marker_only_in_scrollback_is_idle(self):
        self.assertFalse(_busy("esc to interrupt\n" + "x\n" * 100))

    def test_marker_on_screen_is_busy(self):
        self.assertTrue(_busy("x\n" * 100 + "(esc to interrupt)\n" + "\n" * 3))

    def test_unknown_rows_searches_whole_text(self):
        self.assertTrue(_busy("esc to interrupt\n" + "x\n" * 100, rows=None))


if __name__ == "__main__":
    unittest.main()
