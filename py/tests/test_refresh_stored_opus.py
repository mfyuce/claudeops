"""refresh_stored_model: sonnet VE opus pinleri aynı ailenin en yenisine taşınır; geri düşmez, aile değişmez (22 Ara)."""
import unittest
from unittest import mock

from claudeops.providers.claude_provider import ClaudeProvider

CHOICES = ["claude-fable-5-2", "claude-haiku-5-5", "claude-opus-5-5", "claude-opus-5-6", "claude-sonnet-5-5", "claude-sonnet-5-6"]


class RefreshStored(unittest.TestCase):
    def r(self, stored):
        p = ClaudeProvider()
        with mock.patch.object(ClaudeProvider, "model_choices", lambda self: CHOICES):
            return p.refresh_stored_model(stored)

    def test_opus_pin_moves_to_newest_opus(self):
        self.assertEqual(self.r("claude-opus-5-5"), "claude-opus-5-6")
        self.assertEqual(self.r("claude-opus-5-5[1m]"), "claude-opus-5-6[1m]")
        self.assertEqual(self.r("claude-opus-5"), "claude-opus-5-6")

    def test_sonnet_still_moves(self):
        self.assertEqual(self.r("claude-sonnet-5-5"), "claude-sonnet-5-6")

    def test_never_downgrades_or_crosses_family(self):
        self.assertEqual(self.r("claude-opus-5-7"), "claude-opus-5-7")
        self.assertEqual(self.r("claude-opus-5-6"), "claude-opus-5-6")
        for keep in ("opus", "sonnet", "claude-fable-5-1", "claude-haiku-5-0", "", "claude-opus-5-5-20250101"):
            self.assertEqual(self.r(keep), keep)


if __name__ == "__main__":
    unittest.main()
