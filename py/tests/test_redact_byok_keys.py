"""BYOK hizmet anahtarları (Evren, Groq, xAI) yedek maskesi, hafıza taraması ve inceleme çıktısında. Anahtarlar UYDURMA."""
import json
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

from claudeops import periodic, review  # noqa: E402
from claudeops.commands import memory_backup  # noqa: E402

FAKE = {
    "evren_llm_": "evren_llm_" + "Zz9-Qq8_" * 5 + "abc",
    "gsk_": "gsk_" + "Aa1Bb2Cc3Dd4" * 4 + "Ee5f",
    "xai-": "xai-" + "Ff6Gg7Hh8Ii9" * 6,
}
OR_KEY = "sk-or-v1-" + "0a1b2c3d" * 8
GOOGLE_KEY = "AIza" + ("Sy0Kk1Ll" * 5)[:35]


def forms(key):
    """ham, JSON içinde kaçışlı (çift kodlanmış), kesik."""
    return [f"key {key} son", json.dumps({"m": json.dumps({"env": f"A\n{key}\n"})}), f'"{key[:len(key) // 2]}']


class BackupMaskTests(unittest.TestCase):
    def test_masked_raw_escaped_truncated(self):
        for prefix, key in FAKE.items():
            for text in forms(key):
                with self.subTest(prefix=prefix, text=text[:30]):
                    out, n = periodic.redact(text)
                    self.assertGreaterEqual(n, 1)
                    self.assertNotIn(key[len(prefix):len(prefix) + 8], out)

    def test_review_output_masked(self):
        for prefix, key in FAKE.items():
            for text in forms(key):
                with self.subTest(prefix=prefix, text=text[:30]):
                    self.assertNotIn(key[len(prefix):len(prefix) + 8], review.redact_secrets(text))


class MemoryScanTests(unittest.TestCase):
    def test_keys_block_the_backup(self):
        for key in list(FAKE.values()) + [OR_KEY, GOOGLE_KEY]:
            with self.subTest(key=key[:6]):
                self.assertTrue(memory_backup.scan_secrets({"a.md": f"anahtar: `{key}`"}))

    def test_plain_names_do_not_block(self):
        text = "evren_llm_ öneki, gsk_ ve xai- biçimi; `evren_llm_provider` ayarı"
        self.assertEqual(memory_backup.scan_secrets({"a.md": text}), [])


if __name__ == "__main__":
    unittest.main()
