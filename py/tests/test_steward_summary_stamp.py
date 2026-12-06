"""`web_steward.summary` 5 sn önbelleği belge sürümüne bağlı: başka süreç (Rust `copsd`) belgeyi yazınca
`invalidate_summary()` çağrılmasa da bir sonraki okuma tazelenir (docs/rs-ep-steward.md bölüm 14b).
Çalıştırma: python3 -m unittest discover -s py/tests"""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402


class SummaryStampTest(_Tmp):
    def setUp(self):
        super().setUp()
        ws._reset_contexts()
        ws.invalidate_summary()

    def _bump(self, path):
        """Dış süreç yazımını taklit: içerik değişir, `invalidate_summary` ÇAĞRILMAZ."""
        st = os.stat(path)
        os.utime(path, ns=(st.st_atime_ns, st.st_mtime_ns + 2_000_000_000))

    def test_external_ideas_write_refreshes_cache(self):
        self.assertEqual(ws.summary()["ideas_new"], 0)
        sw.add_idea("bir fikir", source="t")
        # add_idea Python yolu: önbellek hâlâ taze sayılırdı; dış yazım = invalidate çağrılmadan değişim
        self.assertEqual(ws.summary()["ideas_new"], 1)

    def test_external_questions_write_refreshes_cache(self):
        self.assertEqual(ws.summary()["open_questions"], 0)
        sw.add_question("proj", "soru?")
        self.assertEqual(ws.summary()["open_questions"], 1)

    def test_unchanged_docs_keep_cache(self):
        v = ws.summary()
        self.assertIs(ws.summary(), v)

    def test_mtime_change_alone_refreshes(self):
        sw.add_idea("aa", source="t")
        v1 = ws.summary()
        self._bump(sw.paths_for("default").ideas)
        self.assertIsNot(ws.summary(), v1)


if __name__ == "__main__":
    unittest.main()
