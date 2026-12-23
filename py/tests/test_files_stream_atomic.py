"""İndirme belleğe alınmadan parça parça akar; `write_text(create=True)` atomik. Canlı servis/ağ YOK."""
import io
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import files  # noqa: E402
from claudeops.commands import web  # noqa: E402


class _Sink(io.BytesIO):
    def __init__(self):
        super().__init__()
        self.sizes = []

    def write(self, b):
        self.sizes.append(len(b))
        return super().write(b)


class _H:
    def __init__(self, path):
        self.path = f"/api/files/download?name=p&path={path}"
        self.wfile = _Sink()
        self.sent = {}
        self.status = None
        self.close_connection = False

    def _json(self, obj, status=200):
        self.status = status

    def send_response(self, s):
        self.status = s

    def send_header(self, k, v):
        self.sent[k] = v

    def end_headers(self):
        pass


class DownloadStreams(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cops-dl-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.f = os.path.join(self.d, "big.bin")
        self.data = os.urandom(3 * 1024 * 1024 + 17)
        with open(self.f, "wb") as fh:
            fh.write(self.data)
        for p in (mock.patch.object(web, "_files_resolve", lambda name, lang: (object(), None)),
                  mock.patch.object(web.files_mod, "resolve_download", lambda s, p: (self.f, None))):
            p.start()
            self.addCleanup(p.stop)

    def _get(self):
        h = _H(self.f)
        web._Handler._handle_files_download(h)
        return h

    def test_chunked_not_whole_file(self):
        h = self._get()
        self.assertEqual(h.status, 200)
        self.assertEqual(h.sent["Content-Length"], str(len(self.data)))
        self.assertEqual(h.wfile.getvalue(), self.data)
        self.assertLessEqual(max(h.wfile.sizes), 1024 * 1024)
        self.assertFalse(h.close_connection)

    def _with_fstat_size(self, delta):
        real = os.fstat

        def fake(fd):
            st = list(real(fd))
            st[6] += delta
            return os.stat_result(st)

        with mock.patch("os.fstat", fake):
            return self._get()

    def test_grown_file_never_exceeds_content_length(self):
        h = self._with_fstat_size(-100)
        self.assertEqual(h.wfile.getvalue(), self.data[:-100])
        self.assertEqual(h.sent["Content-Length"], str(len(self.data) - 100))

    def test_shrunk_file_closes_connection(self):
        h = self._with_fstat_size(100)
        self.assertTrue(h.close_connection)


class CreateIsAtomic(unittest.TestCase):
    def setUp(self):
        self.d = os.path.realpath(tempfile.mkdtemp(prefix="cops-cr-"))
        self.addCleanup(shutil.rmtree, self.d, True)
        self.path = os.path.join(self.d, "TODO.md")
        p = mock.patch.object(files, "_writable_roots", lambda s: [("cwd", self.d)])
        p.start()
        self.addCleanup(p.stop)

    def test_failed_write_leaves_nothing(self):
        def boom(fd):
            raise OSError(28, "No space left on device")

        with mock.patch("os.fsync", boom):
            res = files.write_text(None, self.path, "icerik", create=True)
        self.assertEqual(res["error"], "io_error")
        self.assertEqual(os.listdir(self.d), [])        # yarım hedef de geçici dosya da yok

    def test_creates_whole_file_without_leftovers(self):
        self.assertEqual(files.write_text(None, self.path, "icerik ş\n", create=True), {"ok": True, "created": True})
        self.assertEqual(os.listdir(self.d), ["TODO.md"])
        with open(self.path, encoding="utf-8") as f:
            self.assertEqual(f.read(), "icerik ş\n")

    def test_race_does_not_clobber(self):
        real_fsync = os.fsync

        def racer(fd):
            real_fsync(fd)
            if not os.path.exists(self.path):
                with open(self.path, "w") as f:
                    f.write("baskasi")

        with mock.patch("os.fsync", racer):
            res = files.write_text(None, self.path, "icerik", create=True)
        self.assertEqual(res["error"], "io_error")
        self.assertEqual(os.listdir(self.d), ["TODO.md"])
        with open(self.path) as f:
            self.assertEqual(f.read(), "baskasi")


if __name__ == "__main__":
    unittest.main()
