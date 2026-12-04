"""ucli başlatma payı: başarısız başlatmada `release` payı hemen geri verir (TTL'i beklemez). Pay, ayrıldığı depodan
silinir (TBD#397 madde 4: süreçler arası ortak depo); depo geçici dizinde."""
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import ucli_cost as uc  # noqa: E402


class ReleaseOnFailedStart(unittest.TestCase):
    def test_release_returns_the_reserved_share_immediately(self):
        base = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, base, True)
        with mock.patch.object(uc, "state", lambda *a, **k: {"cap_usd": 10.0, "today_usd": 0.0}), \
                mock.patch.object(uc, "_ucli_cap_problem", lambda: ""):
            uc.reserve("zz-rel", base=base)
            self.assertIn("zz-rel", uc.reserved_shares(base))
            uc.release("zz-rel")
            self.assertNotIn("zz-rel", uc.reserved_shares(base))
            uc.release("zz-rel")        # ikinci kez: sorun değil


if __name__ == "__main__":
    unittest.main()
