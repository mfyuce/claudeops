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

    # ── S26: silme / yeniden adlandırma / klasör açma da üst dizini sabitler ──

    def _call(self, fn, *args, swap_after="resolve"):
        """`fn`i kök=`root` ile koşar; doğrulama ile sistem çağrısı arasında `sub` dışarıyı gösteren bağa çevrilir."""
        roots = [("project", os.path.join(self.tmp, "root"))]
        name = "_resolve_entry" if fn is not files.make_folder else "_resolve_within_roots"
        resolve = getattr(files, name)

        def resolve_then_swap(path, r):
            real = resolve(path, r)
            self._swap()
            return real

        with mock.patch.object(files, "_writable_roots", return_value=roots), \
                mock.patch.object(files, name, resolve_then_swap):
            return fn(None, *args)

    def _outside_intact(self):
        self.assertEqual(os.listdir(self.out), ["a.txt"])
        self.assertEqual(self._read(self.out), "eski")

    def test_delete_refuses_swapped_parent(self):
        res = self._call(files.delete_path, os.path.join(self.sub, "a.txt"))
        self.assertEqual(res, {"ok": False, "error": "forbidden"})
        self._outside_intact()

    def test_delete_tree_refuses_swapped_parent(self):
        for d in (self.sub, self.out):
            os.mkdir(os.path.join(d, "t"))
        res = self._call(files.delete_path, os.path.join(self.sub, "t"))
        self.assertEqual(res, {"ok": False, "error": "forbidden"})
        self.assertTrue(os.path.isdir(os.path.join(self.out, "t")))

    def test_rename_refuses_swapped_parent(self):
        res = self._call(files.rename_path, os.path.join(self.sub, "a.txt"), "b.txt")
        self.assertEqual(res, {"ok": False, "error": "forbidden"})
        self._outside_intact()

    def test_mkdir_refuses_swapped_parent(self):
        res = self._call(files.make_folder, self.sub, "yeni")
        self.assertEqual(res, {"ok": False, "error": "forbidden"})
        self._outside_intact()

    def test_delete_swap_after_pin_stays_in_pinned_dir(self):
        roots = [("project", os.path.join(self.tmp, "root"))]
        remove = os.remove

        def swap_then_remove(p):
            self._swap()
            remove(p)

        with mock.patch.object(files, "_writable_roots", return_value=roots), \
                mock.patch.object(files.os, "remove", swap_then_remove):
            self.assertEqual(files.delete_path(None, os.path.join(self.sub, "a.txt")), {"ok": True})
        self._outside_intact()
        self.assertEqual(os.listdir(self.sub + ".old"), [])

    def test_rename_returns_real_path(self):
        roots = [("project", os.path.join(self.tmp, "root"))]
        with mock.patch.object(files, "_writable_roots", return_value=roots):
            res = files.rename_path(None, os.path.join(self.sub, "a.txt"), "b.txt")
            made = files.make_folder(None, self.sub, "k")
        self.assertEqual(res, {"ok": True, "path": os.path.join(self.sub, "b.txt")})
        self.assertEqual(made, {"ok": True, "path": os.path.join(self.sub, "k")})


if __name__ == "__main__":
    unittest.main()
