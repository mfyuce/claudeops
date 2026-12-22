"""dbcopy.migrate_store hedef Store'u da kapatır (hata yolunda da). Gerçek Postgres YOK."""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import dbcopy, store  # noqa: E402


class CloseTest(unittest.TestCase):
    def test_destination_store_closed(self):
        for fail in (False, True):
            src_store, dst_store = mock.Mock(), mock.Mock()
            effect = dbcopy.MigrateError("x") if fail else None
            with self.subTest(fail=fail), mock.patch.object(store, "Store", side_effect=[src_store, dst_store]), \
                    mock.patch.object(dbcopy.dbapi, "connect"), \
                    mock.patch.object(dbcopy, "migrate_tables", side_effect=effect, return_value={}):
                try:
                    dbcopy.migrate_store("/nonexistent", "postgresql://x/y")
                except dbcopy.MigrateError:
                    self.assertTrue(fail)
                src_store.close.assert_called_once()
                dst_store.close.assert_called_once()


if __name__ == "__main__":
    unittest.main()
