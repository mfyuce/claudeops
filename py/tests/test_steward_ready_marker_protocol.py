import unittest

from claudeops import steward as sw


class ProtocolMarkerExampleTest(unittest.TestCase):
    def test_protocol_examples_are_recognised(self):
        for text in (sw._PROTOCOL_TR, sw._PROTOCOL_EN):
            examples = [part for part in text.split("`") if part.startswith("STEWARD-NEXT:") and "(logs/" in part]
            self.assertEqual(len(examples), 1, examples)
            self.assertEqual(sw.awaited_markers(examples[0]), ["logs/train.done"])
