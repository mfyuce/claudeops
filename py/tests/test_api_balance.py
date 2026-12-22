"""byok sağlayıcı bakiye okuması: anahtar yalnız başlıkta, ücretsiz uç yoksa dürüst no_endpoint, hata metnine anahtar girmez."""
import io
import json
import unittest
import urllib.error
from unittest import mock

from claudeops import api_balance

KEY = "sk-or-v1-SECRETSECRET"


class _Resp(io.BytesIO):
    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False


class Balance(unittest.TestCase):
    def test_openrouter_parses_and_key_only_in_header(self):
        seen = {}

        def opener(req, timeout=None):
            seen["url"], seen["auth"], seen["timeout"] = req.full_url, req.get_header("Authorization"), timeout
            return _Resp(json.dumps({"data": {"usage": 1.5, "limit": 10, "limit_remaining": 8.5}}).encode())

        res = api_balance.openrouter(KEY, opener)
        self.assertTrue(res["available"])
        self.assertNotIn(KEY, seen["url"])
        self.assertEqual(seen["auth"], "Bearer " + KEY)
        self.assertEqual(res["entries"][1]["percent"], "15")
        self.assertNotIn(KEY, json.dumps(res))

    def test_openrouter_no_limit(self):
        opener = lambda req, timeout=None: _Resp(json.dumps({"data": {"usage": 0, "limit": None}}).encode())
        res = api_balance.openrouter(KEY, opener)
        self.assertEqual(res["entries"][1]["detail"], "limit yok")

    def test_openrouter_errors(self):
        def auth(req, timeout=None):
            raise urllib.error.HTTPError(req.full_url, 401, "no", {}, None)

        def net(req, timeout=None):
            raise OSError(f"boom {KEY}")

        self.assertEqual(api_balance.openrouter(KEY, auth)["reason"], "auth_failed")
        r = api_balance.openrouter(KEY, net)
        self.assertEqual(r["reason"], "request_failed")
        self.assertNotIn(KEY, json.dumps(r))

    def test_collect_only_configured_keys_and_no_network_for_others(self):
        calls = []
        opener = lambda req, timeout=None: calls.append(req.full_url) or _Resp(b'{"data": {"usage": 0, "limit": null}}')
        with mock.patch("claudeops.evren_scale.fetch_quota", return_value=None):       # Evren ağa gitmesin
            out = api_balance.collect({"GROQ_API_KEY": "g", "UCLI_API_KEY": "e", "ANTHROPIC_API_KEY": "a"},
                                      {"today_usd": 0.5, "cap_usd": 0, "pct": None}, opener)
        self.assertEqual(calls, [])                                  # OpenRouter ağına çıkılmadı
        self.assertEqual(out["api:Groq"]["reason"], "no_endpoint")
        self.assertEqual(out["api:Evren"]["reason"], "request_failed")     # yerel ucli sayacını KOPYALAMAZ (eski hata)
        self.assertEqual(out["api:Anthropic API"]["checked_via"], "local")
        self.assertNotIn("api:OpenRouter", out)                      # anahtarı yok
        for v in out.values():
            self.assertNotIn('"g"', json.dumps(v))

    def test_evren_quota_entries_percent_is_remaining(self):
        q = {"used_tokens": 500000, "cap": 2500000, "window_minutes": 5, "reset_at": "2026-11-18T13:12:00+00:00",
             "daily_limit_tokens": 15000000, "daily_remaining_tokens": 3000000, "daily_reset_at": "2026-11-19T00:00:00Z",
             "concurrent_requests": 2, "concurrency_limit": 8}
        r = api_balance.evren("k", fetch=lambda: q)
        self.assertTrue(r["available"])
        e = {x["label"]: x for x in r["entries"]}
        self.assertEqual(e["Günlük kalan (token)"]["percent"], "20")
        self.assertIn("3.00M / 15.00M", e["Günlük kalan (token)"]["detail"])
        self.assertEqual(e["5 dk pencere kalan (token)"]["percent"], "80")
        self.assertEqual(e["Eşzamanlı istek"]["detail"], "2 / 8")
        self.assertEqual(api_balance.evren("k", fetch=lambda: None)["reason"], "request_failed")
        self.assertEqual(api_balance.evren("k", fetch=lambda: {})["reason"], "parse_failed")

    def test_english_response_translates_api_rows_and_keeps_stored_turkish(self):
        from claudeops.commands import web
        q = {"used_tokens": 1, "cap": 10, "daily_limit_tokens": 10, "daily_remaining_tokens": 5, "daily_reset_at": "R",
             "reset_at": "S", "concurrency_limit": 2}
        cost = {"today_usd": 1.0, "cap_usd": 16, "pct": 6, "credit_left_usd": 100, "days_left": 3, "credit_until": "2026-12-01",
                "daily_budget_usd": 33}
        opener = lambda req, timeout=None: _Resp(b'{"data": {"usage": 1, "limit": 4, "limit_remaining": 3}}')
        with mock.patch("claudeops.evren_scale.fetch_quota", return_value=q):
            rows = api_balance.collect({"UCLI_API_KEY": "e", "ANTHROPIC_API_KEY": "a", "OPENROUTER_API_KEY": "o"}, cost, opener)
        res = {"ok": True, "providers": rows}
        before = json.dumps(res, ensure_ascii=False)
        en = web._usage_localized(res, "en")
        shown = " ".join(f"{e['label']} {e['detail']}" for row in en["providers"].values() for e in row["entries"])
        for turkish in "çğışöüÇĞİŞÖÜ":
            self.assertNotIn(turkish, shown)
        for word in ("kald", "tavan", "limit yok", "harcand", "Kredi", "Anahtar"):
            self.assertNotIn(word, shown)
        self.assertIn("3 days left (2026-12-01)", shown)
        self.assertEqual(json.dumps(res, ensure_ascii=False), before)
        self.assertIn("Günlük kalan (token)", before)

    def test_collect_empty(self):
        self.assertEqual(api_balance.collect({}, None), {})
        self.assertEqual(api_balance.collect(None, None), {})
        self.assertEqual(api_balance.collect({"GROQ_API_KEY": "g"}, None)["api:Groq"]["reason"], "no_endpoint")


class NonDictResponse(unittest.TestCase):
    def test_openrouter_non_dict_does_not_drop_other_rows(self):
        import io
        from unittest import mock
        for body in (b"[]", b'"x"', b'{"data":"x"}'):
            op = lambda *a, **k: io.BytesIO(body)
            with self.subTest(body=body), mock.patch.object(ab, "evren", return_value={"supported": True, "available": True}):
                out = ab.collect({"OPENROUTER_API_KEY": "k", "UCLI_API_KEY": "e"}, opener=op)
                self.assertEqual((out["api:OpenRouter"]["available"], out["api:OpenRouter"]["reason"]), (False, "request_failed"))
                self.assertTrue(out["api:Evren"]["available"])

    def test_provider_exception_is_contained(self):
        from unittest import mock
        with mock.patch.object(ab, "evren", side_effect=AttributeError("x")):
            self.assertEqual(ab.collect({"UCLI_API_KEY": "e"})["api:Evren"]["reason"], "request_failed")


if __name__ == "__main__":
    unittest.main()


class NonDictResponse(unittest.TestCase):
    def test_openrouter_non_dict_does_not_drop_other_rows(self):
        for body in (b"[]", b'"x"', b'{"data":"x"}'):
            op = lambda *a, **k: io.BytesIO(body)
            with self.subTest(body=body), mock.patch.object(api_balance, "evren", return_value={"supported": True, "available": True}):
                out = api_balance.collect({"OPENROUTER_API_KEY": "k", "UCLI_API_KEY": "e"}, opener=op)
                self.assertEqual((out["api:OpenRouter"]["available"], out["api:OpenRouter"]["reason"]), (False, "request_failed"))
                self.assertTrue(out["api:Evren"]["available"])

    def test_provider_exception_is_contained(self):
        with mock.patch.object(api_balance, "evren", side_effect=AttributeError("x")):
            self.assertEqual(api_balance.collect({"UCLI_API_KEY": "e"})["api:Evren"]["reason"], "request_failed")
