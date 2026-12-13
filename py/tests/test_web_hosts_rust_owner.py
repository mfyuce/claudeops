"""B3b-2 (TBD#532): poller sahibi copsd (`front_poller_owner`) iken Python poller açılmaz, `get_cached`/`last_ok_at`/`last_try_at`
copsd iç ucundan (`/api/_internal/hosts-cache`) okunur. Sahte copsd: loopback HTTP sunucusu."""
import json
import os
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import front, paths  # noqa: E402
from claudeops.commands import web_hosts  # noqa: E402

SECRET = "test-front-secret"
SNAP = {"ok": True, "hosts": {"h1": {
    "status": {"ok": True, "error": None, "sessions": [{"name": "a", "host": "h1"}], "closed": [], "retired": [],
               "cli_list": ["claude"], "cli_options": {}, "dups": [], "disk_clean": None, "orphan_watch": None,
               "fwd": None, "build_running": None},
    "last_ok_at": 1234.5, "last_try_at": 1240.0}}}


class FakeCopsd:
    def __init__(self, status=200, body=None):
        self.seen = []
        outer = self

        class H(BaseHTTPRequestHandler):
            def do_GET(self):
                outer.seen.append((self.path, self.headers.get("X-Cops-Front")))
                ok = self.headers.get("X-Cops-Front") == SECRET and self.path == front.HOSTS_CACHE_PATH
                data = json.dumps(body if body is not None else SNAP).encode() if ok else b'{"error":"not found"}'
                self.send_response(status if ok else 404)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *a):
                pass

        self.srv = HTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
        self.addr = f"127.0.0.1:{self.srv.server_port}"

    def close(self):
        self.srv.shutdown()
        self.srv.server_close()


class RustOwnerTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="rust-owner-")
        self.addCleanup(lambda: __import__("shutil").rmtree(self.dir, True))
        p = mock.patch.object(paths, "CLAUDEOPS_DIR", self.dir)
        p.start()
        self.addCleanup(p.stop)
        e = mock.patch.dict(os.environ, {"CLAUDEOPS_FRONT_SECRET": SECRET}, clear=False)
        e.start()
        self.addCleanup(e.stop)
        web_hosts._rust_snap = (-1e9, None)
        with web_hosts._cache_lock:
            web_hosts._cache.pop("h1", None)
            web_hosts._last_ok_at.pop("h1", None)
            web_hosts._last_try_at.pop("h1", None)

    def own(self):
        open(os.path.join(self.dir, front.POLLER_OWNER_FILE), "w").close()

    def serve(self, **kw):
        s = FakeCopsd(**kw)
        self.addCleanup(s.close)
        e = mock.patch.dict(os.environ, {"COPSD_ADDR": s.addr})
        e.start()
        self.addCleanup(e.stop)
        return s

    def test_flag_off_python_owns_and_never_calls_copsd(self):
        s = self.serve()
        self.assertFalse(front.poller_owned_by_rust())
        self.assertIsNone(web_hosts.get_cached("h1"))
        self.assertEqual(web_hosts.last_ok_at("h1"), 0.0)
        self.assertEqual(s.seen, [])

    def test_flag_on_reads_from_copsd_with_secret(self):
        self.own()
        s = self.serve()
        c = web_hosts.get_cached("h1")
        self.assertEqual(c["sessions"][0]["name"], "a")
        self.assertTrue(c["ok"])
        self.assertEqual(s.seen[0], (front.HOSTS_CACHE_PATH, SECRET))
        self.assertEqual(web_hosts.last_ok_at("h1"), 1234.5)
        self.assertEqual(web_hosts.last_try_at("h1"), 1240.0)
        # 1 sn içinde tek istek (paylaşımlı), kopya döner (çağıran değiştirse önbellek bozulmaz)
        c["sessions"] = None
        self.assertEqual(web_hosts.get_cached("h1")["sessions"][0]["name"], "a")
        self.assertEqual(len(s.seen), 1)
        self.assertIsNone(web_hosts.get_cached("yok"))

    def test_unreachable_or_bad_reply_falls_back_to_local_cache(self):
        self.own()
        with mock.patch.dict(os.environ, {"COPSD_ADDR": "127.0.0.1:9"}):
            self.assertIsNone(web_hosts.get_cached("h1"))
        web_hosts._rust_snap = (-1e9, None)
        s = self.serve(status=503)
        self.assertIsNone(web_hosts.get_cached("h1"))
        web_hosts._rust_snap = (-1e9, None)
        with web_hosts._cache_lock:
            web_hosts._cache["h1"] = {"ok": False, "error": "yerel"}
        self.assertEqual(web_hosts.get_cached("h1")["error"], "yerel")
        self.assertTrue(s.seen)

    def test_no_secret_means_no_request(self):
        self.own()
        s = self.serve()
        with mock.patch.object(front, "read_secret", return_value=""):
            self.assertIsNone(front.hosts_cache())
        self.assertEqual(s.seen, [])

    def test_wrong_secret_gets_404_and_none(self):
        self.own()
        self.serve()
        with mock.patch.object(front, "read_secret", return_value="yanlis"):
            self.assertIsNone(front.hosts_cache())

    def test_foreign_listener_never_receives_secret(self):
        self.own()
        s = self.serve()
        with mock.patch("claudeops.upstream_guard.refusal", return_value="portu başka kullanıcı dinliyor (uid 1)"):
            self.assertIsNone(front.hosts_cache())
        self.assertEqual(s.seen, [])

    def test_malformed_replies_are_none(self):
        self.own()
        for body in ({"ok": False, "hosts": {}}, {"ok": True, "hosts": []}, ["x"]):
            self.serve(body=body)
            self.assertIsNone(front.hosts_cache())

    def test_poller_does_not_start_when_rust_owns(self):
        self.own()
        with mock.patch.object(web_hosts, "_spawn_poller_locked") as spawn, \
                mock.patch.object(web_hosts, "_poller_started", False), \
                mock.patch.object(web_hosts.threading, "Thread") as th:
            web_hosts.start_remote_poller()
        spawn.assert_not_called()
        th.assert_not_called()

    def test_poller_starts_when_python_owns(self):
        with mock.patch.object(web_hosts, "_spawn_poller_locked") as spawn, \
                mock.patch.object(web_hosts, "_poller_started", False), \
                mock.patch.object(web_hosts.threading, "Thread") as th:
            web_hosts.start_remote_poller()
        spawn.assert_called_once()
        th.assert_called_once()


if __name__ == "__main__":
    unittest.main()
