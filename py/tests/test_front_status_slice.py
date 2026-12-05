"""`GET /api/_internal/status-slice` (TBD#477): loopback + ön kapı gizlisi, ret kapıları, bellek alanları + uzak birleştirme."""
import http.client
import json
import os
import sys
import threading
import unittest
from http.server import ThreadingHTTPServer
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from claudeops import authz, front, hosts  # noqa: E402
from claudeops.commands import web, web_hosts  # noqa: E402

SECRET = "slice-test-secret"
PATH = "/api/_internal/status-slice"
KEYS = ["ok", "server_started_at", "ext_routes", "extras", "build", "orch_active", "steward", "stewards", "diag", "remote"]


class StatusSlice(unittest.TestCase):
    def setUp(self):
        self.addCleanup(authz.reset)
        authz.reset()
        for target, name, value in ((hosts, "load_hosts", []), (web.web_steward, "summary", {"s": 1}),
                                    (web.web_steward, "stewards_summary", []), (web.web_orch, "active_summary", None),
                                    (web.build_info, "info", {"running": "x"}), (web.extensions, "routes", ["/api/x"])):
            p = mock.patch.object(target, name, return_value=value)
            p.start()
            self.addCleanup(p.stop)
        p = mock.patch.dict(os.environ, {"CLAUDEOPS_FRONT_SECRET": SECRET})
        p.start()
        self.addCleanup(p.stop)
        handler = type("H", (web._Handler,), {"token": "tok", "log_message": lambda *a: None})
        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
        self.addCleanup(self.srv.server_close)
        self.addCleanup(self.srv.shutdown)

    def get(self, path=PATH, secret=SECRET):
        c = http.client.HTTPConnection("127.0.0.1", self.srv.server_address[1], timeout=10)
        self.addCleanup(c.close)
        c.request("GET", path, headers={"X-Cops-Front": secret} if secret is not None else {})
        r = c.getresponse()
        return r.status, json.loads(r.read())

    def test_needs_front_secret(self):
        for secret in (None, "", "yanlis"):
            self.assertEqual(self.get(secret=secret), (404, {"error": "not found"}))
        self.assertEqual(self.get(PATH + "?token=tok", secret=None)[0], 404)       # panel token'ı yetmez

    def test_empty_configured_secret_trusts_nobody(self):
        with mock.patch.object(front, "read_secret", return_value=""):
            self.assertEqual(self.get(secret="")[0], 404)

    def test_non_loopback_peer_is_rejected(self):
        self.assertFalse(front.trusted_front("10.0.0.2", {"X-Cops-Front": SECRET}))
        with mock.patch.object(front, "LOOPBACK", ()):
            self.assertEqual(self.get()[0], 404)

    def test_only_memory_fields_and_running_names(self):
        status, body = self.get(PATH + "?running=a&running=b%20c")
        self.assertEqual(status, 200)
        self.assertEqual(list(body), KEYS)
        self.assertEqual(list(body["diag"]), ["skipped", "web_pid", "web_uptime_seconds"])
        self.assertEqual(body["diag"]["web_pid"], os.getpid())
        web.web_steward.summary.assert_called_once_with(running_names={"a", "b c"})
        web.web_steward.stewards_summary.assert_called_once_with(running_names={"a", "b c"})

    def test_no_running_sessions_is_an_empty_set(self):
        self.get()
        web.web_steward.summary.assert_called_once_with(running_names=set())

    def test_extension_extras_are_nested(self):
        authz.set_status_extra("fwd", lambda: {"mode": "off"})
        self.assertEqual(self.get()[1]["extras"], {"fwd": {"mode": "off"}})

    def test_remote_part_comes_from_poller_cache_only(self):
        hosts.load_hosts.return_value = [{"name": "uzak", "base_url": "http://x", "token": "GIZLI"},
                                         {"name": "yeni", "base_url": "http://y", "token": "GIZLI"}]
        cached = {"ok": True, "cli_list": ["claude"], "cli_options": {}, "dups": [], "closed": [], "retired": [],
                  "sessions": [{"name": "b", "cwd": "/z", "host": "uzak"}, {"name": "a", "cwd": "/y", "host": "uzak"}]}
        with mock.patch.object(web_hosts, "get_cached", side_effect=lambda n: dict(cached) if n == "uzak" else None), \
                mock.patch.object(web_hosts, "fetch_remote_status", side_effect=AssertionError("ag")):
            status, body = self.get(PATH + "?mirror=uzak%3Ab")
        self.assertEqual(status, 200)
        remote = body["remote"]
        self.assertEqual([(r["name"], r["mirror_open"]) for r in remote["sessions"]], [("a", False), ("b", True)])
        self.assertEqual([(h["name"], h["ok"]) for h in remote["hosts"]], [("uzak", True), ("yeni", False)])
        self.assertNotIn("GIZLI", json.dumps(body))

    def test_refuses_when_remote_part_cannot_be_built(self):
        with mock.patch.object(web_hosts, "merge_status", side_effect=KeyError("sessions")):
            self.assertEqual(self.get(), (200, {"ok": False, "reason": "hosts"}))
        web.web_steward.summary.assert_not_called()

    def test_refuses_when_any_authz_hook_is_registered(self):
        for register in (lambda: authz.set_status_filter(lambda p, d: d), lambda: authz.set_authenticator(lambda v: None),
                         lambda: authz.set_authorizer(lambda p, a, r: True)):
            authz.reset()
            register()
            self.assertEqual(self.get(), (200, {"ok": False, "reason": "authz"}))
        web.web_steward.summary.assert_not_called()


if __name__ == "__main__":
    unittest.main()
