"""F4 yazma yolu: doğrulamadan sonra üst dizin symlink'e çevrilirse yazım kök dışına çıkmaz."""
import io
import os
import tempfile
import unittest
from unittest import mock

from claudeops import files


class TestWriteToctou(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.tmp = os.path.realpath(d.name)
        self.sub = os.path.join(self.tmp, "root", "sub")
        self.out = os.path.join(self.tmp, "out")
        os.makedirs(self.sub)
        os.makedirs(self.out)
        for p in (self.sub, self.out):
            with open(os.path.join(p, "a.txt"), "w") as f:
                f.write("eski")

    def _swap(self):
        os.rename(self.sub, self.sub + ".old")
        os.symlink(self.out, self.sub)

    def _read(self, d):
        with open(os.path.join(d, "a.txt")) as f:
            return f.read()

    def test_upload_refuses_swapped_parent(self):
        self._swap()
        err = files.write_upload(os.path.join(self.sub, "a.txt"), io.BytesIO(b"yeni"), 4, 1024)
        self.assertEqual(err, "forbidden")
        self.assertEqual(self._read(self.out), "eski")

    def test_upload_swap_after_pin_stays_in_pinned_dir(self):
        test = self

        class Body(io.BytesIO):
            def read(self, n=-1):
                if not os.path.islink(test.sub):
                    test._swap()
                return super().read(n)

        self.assertIsNone(files.write_upload(os.path.join(self.sub, "a.txt"), Body(b"yeni"), 4, 1024))
        self.assertEqual(self._read(self.out), "eski")
        self.assertEqual(self._read(self.sub + ".old"), "yeni")
        self.assertEqual(os.listdir(self.out), ["a.txt"])

    def test_write_text_refuses_swapped_parent(self):
        resolve = files._resolve_within_roots

        def resolve_then_swap(path, roots):
            real = resolve(path, roots)
            self._swap()
            return real

        roots = [("project", os.path.join(self.tmp, "root"))]
        with mock.patch.object(files, "_writable_roots", return_value=roots), \
                mock.patch.object(files, "_resolve_within_roots", resolve_then_swap):
            res = files.write_text(None, os.path.join(self.sub, "a.txt"), "yeni")
        self.assertEqual(res, {"ok": False, "error": "forbidden"})
        self.assertEqual(self._read(self.out), "eski")


if __name__ == "__main__":
    unittest.main()
