"""Review raporu/bulgu yolu (`review.redact_secrets`) soru/cevap kaydındaki parola kalıplarını da maskeler
(`pwd <kullanıcı> <parola>`, `parola:` / `şifre=`, "X / X (kullanıcı adı ve parola aynı)"). Değerler uydurma."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import review as rv  # noqa: E402


class ReviewRedactCredentialsTests(unittest.TestCase):
    def test_password_patterns_are_masked(self):
        for text in ("Sunucu parola: Zz9!uydurma1 olarak gömülü", "şifre=Uyd0rmaPw", "pwd deneme Uyd0rmaPw",
                     "ayse1 / ayse1 (kullanıcı adı ve parola aynı)"):
            with self.subTest(text):
                out = rv.redact_secrets(text)
                for raw in ("uydurma", "Uyd0rmaPw", "ayse1"):
                    self.assertNotIn(raw, out)

    def test_plain_prose_is_untouched_and_idempotent(self):
        for text in ("parola: sorulmuyor", "pwd -P >| /tmp/x1", "şifre: $PAROLA", "compwd: Zz9!uydurma1",
                     "def f(password: str) -> None:"):
            with self.subTest(text):
                self.assertEqual(rv.redact_secrets(text), text)
        once = rv.redact_secrets("password: Zz9!uydurma1 ve parola: Yy8!uydurma2")
        self.assertEqual(rv.redact_secrets(once), once)


if __name__ == "__main__":
    unittest.main()
