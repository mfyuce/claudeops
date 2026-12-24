"""İnceleme 22 Ara: dosya uçları. F4 (doğrula-sonra-aç yarışı), F5 (göreli yol proje köküne göre), W4 (HTTP durumları),
W7 (iç hata 500, bozuk gövde 400). Yalnız geçici dizin; canlı servis/ağ yok."""
import io
import json
import os
import sys
import tempfile
import unittest
from types import SimpleNamespace as NS
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import files  # noqa: E402
from claudeops.commands import web  # noqa: E402


class _Base(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        base = os.path.realpath(d.name)
        self.root, self.out = os.path.join(base, "proj"), os.path.join(base, "out")
        os.makedirs(os.path.join(self.root, "src"))
        os.makedirs(self.out)
        self.s = NS(cwd=self.root, cli="shell")
        self.f = os.path.join(self.root, "src", "x.py")
        self.put(self.f, "ic\r\nsatir")
        self.put(os.path.join(self.out, "x.py"), "GIZLI")

    @staticmethod
    def put(path, text):
        with open(path, "w", newline="") as f:
            f.write(text)


class RelativePaths(_Base):
    def test_candidates_and_reads_use_the_project_root(self):
        self.assertEqual(files.validate_candidates(self.s, ["src/x.py", "./src/x.py", "yok.py", "../out/x.py"]), [self.f])
        self.assertEqual(files.resolve_download(self.s, "src/x.py"), (self.f, None))
        self.assertEqual(files.resolve_download(self.s, "../out/x.py"), (None, "forbidden"))

    def test_delete_relative_symlink_removes_the_link_only(self):
        os.symlink(self.f, os.path.join(self.root, "l"))
        self.assertTrue(files.delete_path(self.s, "l")["ok"])
        self.assertFalse(os.path.lexists(os.path.join(self.root, "l")))
        self.assertTrue(os.path.exists(self.f))

    def test_nul_is_forbidden_not_a_crash(self):
        self.assertEqual(files.resolve_download(self.s, "a\0b"), (None, "forbidden"))


class OpenAfterCheck(_Base):
    def test_plain_read(self):
        self.assertEqual(files.read_text(self.s, self.f), ("ic\nsatir", None))
        self.assertEqual(files.read_resolved(self.f, 100), (b"ic\r\nsatir", None))
        self.assertEqual(files.read_resolved(self.f, 3), (None, "too_large"))

    def test_directory_swapped_for_an_outside_symlink(self):
        orig = files._resolve_file

        def swap(*a):
            r = orig(*a)
            os.rename(os.path.join(self.root, "src"), os.path.join(self.root, "eski"))
            os.symlink(self.out, os.path.join(self.root, "src"))
            return r
        with mock.patch.object(files, "_resolve_file", swap):
            self.assertEqual(files.read_text(self.s, self.f), (None, "forbidden"))

    def test_without_proc_the_path_is_resolved_again(self):
        with mock.patch.object(files, "_fd_path", return_value=None):
            self.assertEqual(files.read_resolved(self.f, 100)[1], None)
            os.rename(os.path.join(self.root, "src"), os.path.join(self.root, "eski"))
            os.symlink(self.out, os.path.join(self.root, "src"))
            self.assertEqual(files.read_resolved(self.f, 100), (None, "forbidden"))

    def test_atomic_replace_meanwhile_is_retried(self):
        real_path, calls = files._fd_path, []

        def first_deleted(fd):
            calls.append(fd)
            return self.f + " (deleted)" if len(calls) == 1 else real_path(fd)
        with mock.patch.object(files, "_fd_path", first_deleted):
            self.assertEqual(files.read_resolved(self.f, 100), (b"ic\r\nsatir", None))

    def test_final_symlink_is_not_followed(self):
        link = os.path.join(self.root, "l")
        os.symlink(self.f, link)
        self.assertEqual(files.read_resolved(link, 100), (None, "not_found"))


class _Handler(web._Handler):
    def __init__(self, path, body=b""):      # noqa: super().__init__ soket ister
        self.path = path
        self.headers = {"Content-Length": str(len(body))}
        self.rfile, self.wfile = io.BytesIO(body), io.BytesIO()
        self.close_connection = False
        self.token = "t"
        self.sent = []

    def _gate(self, *a, **k):
        return True

    def _read_body(self, n):
        return self.rfile.read(n)

    def _body_timeout_ctx(self):
        import contextlib
        return contextlib.nullcontext()

    def _json(self, obj, status=200):
        self.sent.append((status, obj))


class Statuses(_Base):
    def setUp(self):
        super().setUp()
        p = mock.patch.object(web, "_files_resolve", lambda name, lang: (self.s, None))
        p.start()
        self.addCleanup(p.stop)

    def download(self, path):
        h = _Handler("/api/files/download")
        h._handle_files_download(params={"name": "a", "path": path, "host": "local"})
        return h.sent[0]

    def ticket(self, path):
        h = _Handler("/api/files/ticket", json.dumps({"name": "a", "path": path}).encode())
        h._files_ticket()
        return h.sent[0]

    def upload(self, qs):
        h = _Handler("/api/files/upload?name=a&" + qs, b"abc")
        h._handle_files_upload()
        return h.sent[0]

    def test_download_and_ticket(self):
        for call in (self.download, self.ticket):
            with self.subTest(call=call.__name__):
                self.assertEqual(call(os.path.join(self.out, "x.py"))[0], 403)
                self.assertEqual(call("yok")[0], 404)
                with mock.patch.object(files, "MAX_DOWNLOAD_BYTES", 2):
                    status, body = call(self.f)
                self.assertEqual((status, body["code"]), (413, "files_too_large"))

    def test_download_after_directory_swap_is_forbidden(self):
        orig = files.resolve_download

        def swap(*a):
            r = orig(*a)
            os.rename(os.path.join(self.root, "src"), os.path.join(self.root, "eski"))
            os.symlink(self.out, os.path.join(self.root, "src"))
            return r
        with mock.patch.object(files, "resolve_download", swap), mock.patch.object(web, "diag_log"):
            self.assertEqual(self.download(self.f)[0], 403)

    def test_upload(self):
        self.assertEqual(self.upload("filename=y&path=" + self.out)[0], 403)
        self.assertEqual(self.upload("filename=y&path=yok")[0], 404)
        self.assertEqual(self.upload("filename=x.py&path=src")[0], 409)
        self.assertEqual(self.upload("filename=..")[0], 400)
        self.assertEqual(self.upload("filename=y&path=src")[0], 200)


class InternalErrors(unittest.TestCase):
    def run_with(self, method, exc, started=False):
        h, logs = _Handler("/api/x"), []
        h._response_started = started
        inner = "_do_post_inner" if method == "do_POST" else "_do_get_inner"
        with mock.patch.object(h, inner, side_effect=exc), \
                mock.patch.object(web, "diag_log", lambda ev, **k: logs.append((ev, k))):
            getattr(h, method)()
        self.assertTrue(h.close_connection)
        return [s for s, _ in h.sent], logs

    def test_post(self):
        self.assertEqual(self.run_with("do_POST", AttributeError("'list' object has no attribute 'strip'"))[0], [400])
        sent, logs = self.run_with("do_POST", KeyError("bilinmeyen_anahtar"))
        self.assertEqual((sent, logs[0][0]), ([500], "post_internal_error"))
        self.assertIn(".py:", logs[0][1]["where"])

    def test_get(self):
        for exc in (KeyError("x"), TypeError("x"), ValueError("x"), AttributeError("x")):
            sent, logs = self.run_with("do_GET", exc)
            self.assertEqual((sent, logs[0][0]), ([500], "get_internal_error"))

    def test_started_response_gets_no_second_one(self):
        self.assertEqual(self.run_with("do_GET", ValueError("x"), started=True)[0], [])


if __name__ == "__main__":
    unittest.main()
