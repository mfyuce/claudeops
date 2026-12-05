"""Danış (4), sahip 28 Kas: soru/cevap kaydında parola benzeri dizgeler maskelenir (`steward._mask_credentials`).
Bütün parolalar uydurmadır."""
import os
import sys
import time
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402
from steward_testlib import _Tmp  # noqa: E402

M = sw.CRED_MASK


class MaskText(unittest.TestCase):
    def check(self, text, want):
        self.assertEqual(sw._mask_credentials(text), want)

    def test_keyword_with_separator(self):
        self.check("host x password: Zz9!uydurma1 bitti", f"host x password: {M} bitti")
        self.check("DB_PASSWORD=abc12345, devam", f"DB_PASSWORD={M}, devam")
        self.check('"parola": "Qw3rtyUydur"', f'"parola": "{M}"')
        self.check("şifre : AbCdEfGh.", f"şifre : {M}.")
        self.check("sudo parolası: k9#kkkkk", f"sudo parolası: {M}")

    def test_json_escaped_quotes(self):
        # JSON içine JSON: tırnaklar ters bölüyle kaçışlı (Rust `cops-credmask` ile aynı sonuç).
        self.check(r'{\"parola\": \"Uydurma123x\"}', r'{\"parola\": \"' + M + r'"}')
        self.check(r'{\"password\":\"Uydurma123x\"}', r'{\"password\":\"' + M + r'"}')

    def test_pwd_user_value(self):
        self.check("ssh pwd deneme Uyd0rmaPw sonra", f"ssh pwd deneme {M} sonra")

    def test_same_user_and_password(self):
        tail = "(kullanıcı adı ve parola aynı)"
        self.check(f"giriş zzuser / zzuser {tail}", f"giriş {M} / {M} {tail}")
        self.check(f"zzuser/zzuser {tail}", f"{M}/{M} {tail}")
        self.check(f"ahmet / mehmet {tail}", f"ahmet / mehmet {tail}")

    def test_plain_text_untouched(self):
        for text in ("", "parola: maskelensin", "Parola: Sahip değiştirir", "pwd -P >| /tmp/claude-1-cwd",
                     "password: $DB_PASS", "password = /etc/secrets/db1", "api_token: yok", "parolayı sen değiştirirsin",
                     "pwd komutu çalıştır", "(a) iki kopyada parola maskelensin", "password: <değer>",
                     "kullanıcı adı ve parola aynı olmasın"):
            self.check(text, text)

    def test_idempotent(self):
        once = sw._mask_credentials("password: Zz9!uydurma1 ve pwd u Abc12345")
        self.assertEqual(sw._mask_credentials(once), once)
        self.assertEqual(once.count(M), 2)

    def test_long_unbroken_token_is_linear(self):
        # 28 Kas: tek seferlik betikteki geri başvurulu kalıp uzun boşluksuz jetonda O(n²) idi (8 bin karakter 0,6 sn).
        tail = " (kullanıcı adı ve parola aynı)"
        text = ("a1B2" * 150_000) + tail + " password:" * 20_000 + " pwd " * 20_000
        start = time.monotonic()
        sw._mask_credentials(text)
        self.assertLess(time.monotonic() - start, 5.0)


class MaskRecords(_Tmp):
    def test_question_and_answer_are_masked_on_record(self):
        q = sw.add_question("alpha", "Sunucu parola: Zz9!uydurma1 doğru mu?", detail="pwd u Abc12345")
        self.assertIn(M, q.text)
        self.assertIn(M, q.detail)
        done = sw.answer_question(q.id, "evet, password: Yy8!uydurma2", by="owner_panel")
        self.assertEqual(done.answer, f"evet, password: {M}")
        raw = open(sw._pp(None).questions, encoding="utf-8").read()
        for secret in ("uydurma1", "Abc12345", "uydurma2"):
            self.assertNotIn(secret, raw)

    def test_same_question_still_deduplicated(self):
        text = "Sunucu parola: Zz9!uydurma1 doğru mu?"
        a = sw.add_question_ex("alpha", text)
        b = sw.add_question_ex("alpha", text)
        self.assertEqual((a[1], b[1], a[0].id), ("new", "same", b[0].id))

    def test_detail_set_later_and_options_are_masked(self):
        q = sw.add_question("alpha", "Hangisi?", options=["password: Zz9!uydurma1", "hiçbiri"])
        self.assertEqual(q.options[0], f"password: {M}")
        self.assertTrue(sw.set_question_detail(q.id, "parola=Qq7uydurma3"))
        self.assertNotIn("uydurma", open(sw._pp(None).questions, encoding="utf-8").read())


if __name__ == "__main__":
    unittest.main()
