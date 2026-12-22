"""Güncel Claude modellerinin fiyatı tabloda; bilinmeyen model bütçeyi eksik saymaz."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from claudeops import review
from claudeops.providers.ucli_provider import _claudeops_price


class AnthropicPricesTest(unittest.TestCase):
    def test_current_models(self):
        self.assertEqual(review.anthropic_price("claude-fable-5-2"), (8.0, 40.0, 0.20, 10.0))
        self.assertEqual(review.anthropic_price("claude-opus-5-6"), (4.0, 20.0, 0.20, 5.0))
        self.assertEqual(review.anthropic_price("claude-sonnet-5-6"), (2.0, 10.0, 0.10, 2.5))
        self.assertEqual(_claudeops_price("claude-fable-5-2"), "8,40,0.2,10")

    def test_unknown_model_never_cheaper_than_any_known(self):
        unknown = review.anthropic_price("claude-nova-9")
        for row in review.ANTHROPIC_PRICES.values():
            for got, known in zip(unknown, row):
                self.assertGreaterEqual(got, known)


if __name__ == "__main__":
    unittest.main()
