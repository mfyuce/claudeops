"""web_grpc `_AuthInterceptor`: boş token fail-CLOSED (boş Bearer boş token'la eşleşip kapıyı açmasın; web.py ile aynı)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))


class _Det:
    def __init__(self, md):
        self.invocation_metadata = md


class GrpcEmptyTokenTest(unittest.TestCase):
    def setUp(self):
        try:
            from claudeops.commands import web_grpc
        except Exception as e:      # grpc kurulu değil
            self.skipTest(str(e))
        self.cls = web_grpc._AuthInterceptor

    def test_empty_token_rejects_empty_bearer(self):
        self.assertFalse(self.cls("")._authorized(_Det((("authorization", "Bearer "),))))

    def test_valid_token_still_works(self):
        self.assertTrue(self.cls("abc")._authorized(_Det((("authorization", "Bearer abc"),))))
        self.assertFalse(self.cls("abc")._authorized(_Det((("authorization", "Bearer abd"),))))


if __name__ == "__main__":
    unittest.main()
