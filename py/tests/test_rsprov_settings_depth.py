"""Çok derin iç içe `settings.json` (TODO rs-prov, #397 ajanının gördüğü): `load_settings` `RecursionError` fırlatmasın.
Rust (`cops_state::json::MAX_DEPTH` = 512: aynı anda en çok 512 açık dizi/nesne) gibi belge bozuk sayılır:
varsayılanlar döner, `store_backend` son iyi değeri korur."""
import json
import os
import shutil
import tempfile
import unittest
from unittest import mock

from claudeops import jsonbound, settings as st


def _nested(levels: int, inner: str = "") -> str:
    return "[" * levels + inner + "]" * levels


class DeepSettingsDocument(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.d, True)
        self.p = os.path.join(self.d, "settings.json")
        patcher = mock.patch.object(st, "SETTINGS_JSON", self.p)
        patcher.start()
        self.addCleanup(patcher.stop)
        st._LOAD_CACHE.update(sig=None, val=None)
        self.addCleanup(st._LOAD_CACHE.update, sig=None, val=None)

    def _write(self, text: str):
        with open(self.p, "w", encoding="utf-8") as f:
            f.write(text)
        st._LOAD_CACHE.update(sig=None, val=None)

    def _doc(self, deep: str) -> str:
        return '{"fleet_sort": "cwd", "stewards": {"x": ' + deep + '}}'

    def test_parser_recursion_does_not_escape(self):
        self._write(self._doc(_nested(100000)))
        out = st.load_settings()
        self.assertEqual(out["fleet_sort"], st.DEFAULT_SETTINGS["fleet_sort"])
        self.assertEqual(out["stewards"], {})

    def test_deep_but_parseable_value_does_not_break_the_cache_copy(self):
        self._write(self._doc(_nested(990)))
        for _ in range(2):          # ikinci çağrı önbellekten derin kopya verir
            out = st.load_settings()
            self.assertEqual(out["fleet_sort"], st.DEFAULT_SETTINGS["fleet_sort"])

    def test_limit_matches_rust(self):
        # belge > stewards: iki kapsayıcı; `_nested(n)` ile toplam `n + 2` iç içe kapsayıcı. 512 izinli, 513 bozuk
        # (Rust `cops_state::json` ve sağlayıcı okuyucularının `jsonbound`u aynı sayar).
        for inner in ("", "1"):
            self._write(self._doc(_nested(510, inner)))
            self.assertEqual(st.load_settings()["fleet_sort"], "cwd", inner)
            self.assertEqual(st.load_settings()["fleet_sort"], "cwd", inner)      # önbellek kopyası da taşmaz
            self._write(self._doc(_nested(511, inner)))     # inner boşken de 513. kapsayıcı bozar
            self.assertEqual(st.load_settings()["fleet_sort"], st.DEFAULT_SETTINGS["fleet_sort"], inner)

    def test_same_boundary_as_provider_readers(self):
        for n in (510, 511, 512, 513):
            for text in (_nested(n), _nested(n, "1"), '{"a": ' * n + "1" + "}" * n):
                self.assertEqual(st._too_deep(json.loads(text)), jsonbound.too_deep(text), (n, text[:12]))

    def test_dropped_deep_key_still_counts(self):
        # tanınmayan anahtardaki derin değer de belgeyi bozar (Rust ayrıştırıcı bütün belgeyi reddeder)
        self._write('{"fleet_sort": "cwd", "bilinmeyen": ' + _nested(600) + '}')
        self.assertEqual(st.load_settings()["fleet_sort"], st.DEFAULT_SETTINGS["fleet_sort"])

    def test_store_backend_keeps_last_good_value(self):
        self._write('{"store_backend": "db"}')
        self.assertEqual(st.load_settings()["store_backend"], "db")
        self._write('{"store_backend": "db", "x": ' + _nested(100000) + '}')
        self.assertEqual(st.load_settings()["store_backend"], "db")


if __name__ == "__main__":
    unittest.main()
