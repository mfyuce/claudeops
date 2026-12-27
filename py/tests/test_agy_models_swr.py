"""agy model listesi: çekim HER ZAMAN arka planda; soğukta boş döner (istek iş parçacığı bekletilmez), sonraki çağrı dolu gelir."""
import os
import sys
import threading
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import providers  # noqa: E402
from claudeops.providers import agy_provider as ap  # noqa: E402
from claudeops.providers import ucli_provider as up  # noqa: E402
from claudeops.commands import web_review  # noqa: E402


class _Out:
    def __init__(self, text):
        self.returncode, self.stdout = 0, text


class AgyModelsSwr(unittest.TestCase):
    def test_review_target_list_fills_after_the_background_fetch(self):
        """`web_review.available_models` ortak örneği kullanır: ilk çağrı boş, çekim bitince dolu (yeni örnek = hep boş)."""
        prov = ap.AgyProvider()
        with mock.patch.dict(providers.PROVIDERS, {"agy": prov}), \
                mock.patch.object(ap, "_run_grouped", lambda cmd, **kw: _Out("Fetching...\nm-one\tBir\n")), \
                mock.patch.object(ap, "resolved_binary", lambda n: n), \
                mock.patch.object(up, "_live_models", lambda: []):
            self.assertEqual(web_review.available_models()[0], [])
            for _ in range(50):
                if prov._cache_models:
                    break
                time.sleep(0.05)
            self.assertEqual(web_review.available_models()[0], ["m-one"])

    def test_cold_is_background_then_stale_returns_old_immediately_and_refreshes_in_background(self):
        p = ap.AgyProvider()
        gate = threading.Event()
        calls = []

        def fake_run(cmd, **kw):
            calls.append(cmd)
            if len(calls) > 1:
                gate.wait(5)                     # arka plan yenilemesi yavaş
                return _Out("Fetching...\nm-new\tYeni\n")
            return _Out("Fetching...\nm-old\tEski\n")
        with mock.patch.object(ap, "_run_grouped", fake_run), mock.patch.object(ap, "resolved_binary", lambda n: n):
            t0 = time.monotonic()
            self.assertEqual(p.model_choices(), [])                 # soğuk: boş döner, arka planda çeker
            self.assertLess(time.monotonic() - t0, 1.0)
            for _ in range(50):
                if p._cache_models == ["m-old"]:
                    break
                time.sleep(0.05)
            self.assertEqual(p.model_choices(), ["m-old"])          # sonraki çağrı dolu
            p._cache_ts = time.monotonic() - ap._MODELS_TTL - 1      # TTL doldu
            t = time.monotonic()
            self.assertEqual(p.model_choices(), ["m-old"])          # bayat: eskiyi hemen döndürür
            self.assertLess(time.monotonic() - t, 1.0)
            gate.set()
            for _ in range(50):
                if p._cache_models == ["m-new"]:
                    break
                time.sleep(0.05)
            self.assertEqual(p.model_choices(), ["m-new"])          # arka plan yeniledi
            self.assertEqual(len(calls), 2)


if __name__ == "__main__":
    unittest.main()
