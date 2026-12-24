"""Uzak host'tan gelen kare metni yerel terminali yönetemesin (opus incelemesi, 22 Ara): yalnız SGR geçer."""
import unittest

from claudeops.commands import watch


class FrameSanitize(unittest.TestCase):
    def test_sgr_kept(self):
        s = "\x1b[31mkırmızı\x1b[0m düz"
        self.assertEqual(watch.truncate_ansi(s, 40), s)

    def test_osc_title_dropped(self):
        self.assertEqual(watch.truncate_ansi("a\x1b]0;node_b:baska\x07b", 40), "ab")

    def test_dcs_and_window_ops_dropped(self):
        self.assertEqual(watch.truncate_ansi("a\x1b[8;50;200tb\x1b[3;0;0tc", 40), "abc")
        out = watch.truncate_ansi("a\x1bPq#0\x1b\\b", 40)      # DCS başlatıcısı atılır; kalan düz metin zararsız
        self.assertNotIn("\x1b", out)

    def test_cursor_moves_dropped(self):
        self.assertEqual(watch.truncate_ansi("a\x1b[2Jb\x1b[1;1Hc", 40), "abc")

    def test_raw_controls_dropped(self):
        self.assertEqual(watch.truncate_ansi("a\x07b\x08c\x85d\x9be", 40), "abcde")

    def test_width_still_counted(self):
        self.assertEqual(watch.truncate_ansi("\x1b[1mabcdef", 3), "\x1b[1mabc")


if __name__ == "__main__":
    unittest.main()
