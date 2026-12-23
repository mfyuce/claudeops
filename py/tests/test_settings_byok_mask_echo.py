"""`/api/settings` yanıtı byok'u bool maskeyle verir ({ENV: true}); istemci o maskeyi geri yollarsa gerçek anahtar
`"True"` ile EZİLMEMELİ (Rust C6a ile aynı kural). Her şey geçici dizinde."""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from claudeops import settings  # noqa: E402


class ByokMaskEcho(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = os.path.join(tmp.name, "settings.json")
        p = mock.patch.object(settings, "SETTINGS_JSON", self.path)
        p.start()
        self.addCleanup(p.stop)
        settings._LOAD_CACHE.update(sig=None, val=None)
        with open(self.path, "w") as f:
            json.dump({"byok": {"claude": {"ANTHROPIC_API_KEY": "sk-test-gercek", "OTHER_KEY": "x"}}}, f)

    def test_bool_mask_keeps_real_value(self):
        for mask in (True, False):
            out = settings.save_settings({"byok": {"claude": {"ANTHROPIC_API_KEY": mask}}})
            self.assertEqual(out["byok"]["claude"]["ANTHROPIC_API_KEY"], "sk-test-gercek", mask)
        with open(self.path) as f:
            self.assertEqual(json.load(f)["byok"]["claude"],
                             {"ANTHROPIC_API_KEY": "sk-test-gercek", "OTHER_KEY": "x"})

    def test_empty_string_still_removes_and_string_sets(self):
        out = settings.save_settings({"byok": {"claude": {"OTHER_KEY": "", "NEW_KEY": "v"}}})
        self.assertEqual(out["byok"]["claude"], {"ANTHROPIC_API_KEY": "sk-test-gercek", "NEW_KEY": "v"})

    def test_non_dict_provider_entry_does_not_break_patch(self):
        with open(self.path, "w") as f:
            json.dump({"byok": {"claude": "bozuk", "codex": {"OPENAI_API_KEY": "k"}}}, f)
        out = settings.save_settings({"byok": {"codex": {"NEW": "v"}}})
        self.assertEqual(out["byok"]["codex"], {"OPENAI_API_KEY": "k", "NEW": "v"})


if __name__ == "__main__":
    unittest.main()
