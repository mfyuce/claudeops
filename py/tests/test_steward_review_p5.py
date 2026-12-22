"""rsstew incelemesi 22 Ara 2026, Parça 5 (küçük modüller) düzeltmelerinin testleri. Canlı tmux/CLI/ağ YOK.
Çalıştırma: python3 -m unittest discover -s py/tests"""
import os
import sys
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402


class OwnerOnlyTest(unittest.TestCase):
    """P5-08: kesin silme, git geçmişi yazma ve şifre sahibindir; genel "kaldır/temizle" (sahip kararı bekliyor) değişmedi."""

    def _brain(self, text):
        return sw.brain_may_answer(sw.Question(id="q", project="p", text=text, created_at=1.0, routine=True))[0]

    def test_destructive_history_and_password_are_owner_questions(self):
        for t in ("rm -rf build/ çalıştırayım mı?", "sudosuz rm -R eski", "tabloyu truncate edeyim mi?", "DROP TABLE jobs çalışsın mı?",
                  "dosyaları yok edeyim mi?", "eskiler yok edilsin mi?", "commit geçmişini yeniden yazayım mı?", "should I rewrite the git history?",
                  "filter-repo koşayım mı?", "ŞİFRE yazayım mı?", "şifreleri nereye koyayım?"):
            self.assertFalse(self._brain(t), t)

    def test_neighbours_stay_routine(self):
        for t in ("docker run --rm -it ile deneyeyim mi?", "çıktı truncated görünüyor, tekrar edeyim mi?", "farkı yok etkisi az, devam mı?",
                  "şifreleme AES mi olsun?", "şifreli bağlantı testi koşsun mu?", "şifresiz http reddedilsin mi?", "geçmişi okuyayım mı?",
                  "eski klasörü kaldırayım mı?", "önbelleği temizleyeyim mi?"):
            self.assertTrue(self._brain(t), t)


if __name__ == "__main__":
    unittest.main()
