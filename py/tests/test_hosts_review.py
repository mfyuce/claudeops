"""22 Ara incelemesi: uzak host kaydı ve yoklaması (token sızıntısı, bozuk adres, https→http, bayat geçiş, yeniden adlandırma)."""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import hosts, instances  # noqa: E402
from claudeops.commands import web_hosts as wh  # noqa: E402

SECRET = "SECRETSECRET"


class _Tmp(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.TemporaryDirectory()
        self.addCleanup(self.d.cleanup)
        self.path = os.path.join(self.d.name, "hosts.json")
        p = mock.patch.object(hosts, "HOSTS_JSON", self.path)
        p.start()
        self.addCleanup(p.stop)

    def rec(self):
        return hosts.load_hosts()[0]


class TokenNeverInErrorTest(unittest.TestCase):
    def test_http_json_does_not_echo_the_request_path(self):
        for url in (f"http://127.0.0.1:9/ x?token={SECRET}", f"http://127.0.0.1:9/?token={SECRET} y",
                    f"http://127.0.0.1:9/?token={SECRET}ş"):
            status, parsed, err = wh._http_json("GET", url, None, 0.2)
            self.assertEqual((status, parsed), (0, None))
            self.assertNotIn(SECRET, err or "")

    def test_http_raw_does_not_echo_the_request_path(self):
        status, _body, _h, err = wh._http_raw(f"http://127.0.0.1:9/ x?token={SECRET}", 0.2)
        self.assertEqual(status, 0)
        self.assertNotIn(SECRET, err or "")

    def test_malformed_addresses_return_an_error_instead_of_raising(self):
        for url in ("http://10.0.0.5:87655/a", "http://a b/a", "http://:8765/a", "http://a..b/a"):
            status, parsed, err = wh._http_json("GET", url, None, 0.2)
            self.assertEqual((status, parsed), (0, None), url)
            self.assertTrue(err, url)

    def test_token_is_url_encoded(self):
        seen = []
        with mock.patch.object(wh, "_http_json", lambda m, url, *a, **k: seen.append(url) or (0, None, "x")):
            wh._fetch_status_from("http://h", "a&b#c+d%e", 1)
        self.assertEqual(seen, ["http://h/api/status?token=a%26b%23c%2Bd%25e"])


class SaveValidationTest(_Tmp):
    def test_unusable_addresses_are_rejected(self):
        for bad in ("http://10.0.0.5:87655", "http://a b", "http://:8765", "http://a..b", "https://h/ panel",
                    "http://h\x01x"):
            self.assertFalse(hosts.save_host("a", bad, "t")["ok"], bad)
            self.assertFalse(hosts.save_host("a", "http://10.0.0.1", "t", extra_urls=bad)["ok"], bad)
            self.assertFalse(hosts.save_host("a", "http://10.0.0.1", "t", grpc_url=bad)["ok"], bad)
        self.assertEqual(hosts.load_hosts(), [])

    def test_token_with_space_or_non_ascii_is_rejected(self):
        for bad in ("ab cd", "ab\ncd", "abş"):
            self.assertFalse(hosts.save_host("a", "http://10.0.0.1", bad)["ok"], bad)
        self.assertEqual(hosts.load_hosts(), [])

    def test_reach_base_url_stays_editable_but_cannot_be_introduced(self):
        reach = "http://127.0.0.1:18765"
        self.assertTrue(hosts.save_host("a", "http://10.0.0.1", "t", extra_urls=reach)["ok"])
        self.assertFalse(hosts.save_host("a", reach, "t2")["ok"])
        hosts.promote_base_url("a", reach)
        r = hosts.save_host("a", reach, "t2", extra_urls="http://10.0.0.1")
        self.assertTrue(r["ok"], r)
        self.assertEqual((self.rec()["base_url"], self.rec()["token"]), (reach, "t2"))
        self.assertFalse(hosts.save_host("b", reach, "t")["ok"])
        self.assertFalse(hosts.save_host("a", "http://127.0.0.1:18766", "t")["ok"])


class PromoteTest(_Tmp):
    def test_removed_candidate_is_not_promoted(self):
        self.assertTrue(hosts.save_host("a", "http://10.0.0.1", "t", extra_urls="http://10.0.0.3")["ok"])
        hosts.promote_base_url("a", "http://10.0.0.2")          # kullanıcının bu arada sildiği aday
        self.assertEqual((self.rec()["base_url"], self.rec()["extra_urls"]), ("http://10.0.0.1", ["http://10.0.0.3"]))


class DowngradeAfterSwitchTest(unittest.TestCase):
    def test_public_http_stays_refused_after_base_moves_to_lan(self):
        base, extras = "http://192.168.1.5:8765", ["https://tunnel.example", "http://public.example"]
        self.assertFalse(wh._candidate_allowed(base, "http://public.example", extras))
        self.assertTrue(wh._candidate_allowed(base, "https://tunnel.example", extras))
        self.assertTrue(wh._candidate_allowed(base, "http://10.0.0.2", extras))
        self.assertTrue(wh._candidate_allowed("http://a.example", "http://b.example", ["http://b.example"]))

    def test_probe_does_not_send_the_token_to_public_http(self):
        from claudeops import host_probe
        rec = {"base_url": "http://192.168.1.5:8765",
               "extra_urls": ["https://tunnel.example", "http://public.example"]}
        self.assertEqual(host_probe.candidates(rec), ["http://192.168.1.5:8765", "https://tunnel.example"])


class PollIsolationTest(_Tmp):
    def test_one_failing_host_does_not_skip_the_rest(self):
        for n in ("a", "b"):
            self.assertTrue(hosts.save_host(n, f"http://10.0.0.{1 if n == 'a' else 2}", "t")["ok"])
        seen = []

        def fetch(h):
            if h["name"] == "a":
                raise ValueError(SECRET)
            return {"ok": False, "error": "x", **wh._EMPTY_REMOTE}

        def record(name, result, **_kw):
            seen.append((name, result.get("error")))

        with mock.patch.object(wh, "fetch_remote_status", fetch), mock.patch.object(wh, "_record_poll_result", record), \
                mock.patch.object(wh, "_ensure_status_consumer", lambda h: False), \
                mock.patch.object(wh, "_reap_status_consumers", lambda names: None), mock.patch.object(wh, "diag_log"):
            wh._poll_once()
        self.assertEqual([n for n, _ in seen], ["a", "b"])
        self.assertNotIn(SECRET, seen[0][1])


class FreshProbeTest(unittest.TestCase):
    def test_explicit_test_does_not_reuse_an_in_flight_answer(self):
        seen = []

        def fetch(url, token, timeout, dedup=True):
            seen.append(dedup)
            return None, "x"

        rec = {"name": "a", "base_url": "http://10.0.0.1", "token": "t"}
        with mock.patch.object(wh, "_fetch_status_from", fetch), mock.patch.object(wh, "_record_poll_result"), \
                mock.patch.object(wh.hosts_mod, "get_host", lambda n: rec), \
                mock.patch.object(wh, "_probe_tier", lambda h: "rest"):
            wh.test_now("a")
            wh.fetch_remote_status(rec)
        self.assertEqual(seen, [False, True])


class TokenInHeaderTest(unittest.TestCase):
    """Uzak token sorgu dizesinde değil `Authorization: Bearer` başlığında gider (vekil/tünel erişim kaydına düşmez)."""

    def _serve(self):
        import http.server
        import threading
        seen = []

        class H(http.server.BaseHTTPRequestHandler):
            def _go(self):
                seen.append((self.path, self.headers.get("Authorization")))
                self.rfile.read(int(self.headers.get("Content-Length") or 0))
                self.send_response(200)
                self.send_header("Content-Length", "2")
                self.end_headers()
                self.wfile.write(b"{}")
            do_GET = do_POST = _go

            def log_message(self, *a):
                pass

        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        self.addCleanup(srv.server_close)
        self.addCleanup(srv.shutdown)
        return f"http://127.0.0.1:{srv.server_address[1]}", seen

    def test_rest_calls(self):
        base, seen = self._serve()
        wh._http_json("GET", f"{base}/api/status?token=a%26b", None, 5)
        wh._http_raw(f"{base}/api/files/download?path=%2Fx&token={SECRET}", 5)
        wh._http_json("POST", f"{base}/api/stop?token={SECRET}", {}, 5)
        self.assertEqual(seen, [("/api/status", "Bearer a&b"), ("/api/files/download?path=%2Fx", f"Bearer {SECRET}"),
                                ("/api/stop", f"Bearer {SECRET}")])

    def test_websocket_handshake(self):
        seen = []
        with mock.patch.object(wh, "ws_connect", lambda url, **kw: seen.append((url, kw.get("additional_headers")))):
            wh._guarded_ws_connect(f"ws://10.0.0.1:1/ws/term?token={SECRET}&name=x", additional_headers={"X-S": "1"})
        self.assertEqual(seen, [("ws://10.0.0.1:1/ws/term?name=x", {"X-S": "1", "Authorization": f"Bearer {SECRET}"})])


class TermRelayEndpointTest(unittest.TestCase):
    def test_edited_host_record_rebuilds_the_open_relay(self):
        made = []

        class Fake:
            def __init__(self, tier, make_call, parse_item, on_item, label=""):
                self.tier, self.stopped, self.error = tier, False, None
                made.append(self)

            def is_alive(self):
                return True

            def silent_seconds(self):
                return 0.0

            def stop(self):
                self.stopped = True

        rec = {"name": "a", "base_url": "http://10.0.0.1", "token": "old"}
        with mock.patch.object(wh, "_PushConsumer", Fake), mock.patch.object(wh, "_term_relays", {}), \
                mock.patch.object(wh.hosts_mod, "get_host", lambda n: dict(rec)), \
                mock.patch.object(wh, "_stream_tier", lambda n, h: "ws"):
            fetch = wh.term_output_relay("a", "s", "tr")
            fetch()
            fetch()
            self.assertEqual(len(made), 1)
            rec["token"] = "new"
            fetch()
        self.assertEqual((len(made), made[0].stopped), (2, True))


class NonObjectInstanceRecordTest(unittest.TestCase):
    def test_rename_and_model_marks_skip_non_objects(self):
        items = {"bad": 5, "x": {"blueprint": "old", "cli": "c", "model": "gone"}}
        with mock.patch.object(instances, "_mutate", lambda fn: fn(items)):
            self.assertEqual(instances.rename_blueprint("old", "new"), 1)
            self.assertEqual(instances.mark_models_gone({"c": {"m"}}), 1)
        self.assertEqual((items["bad"], items["x"]["blueprint"], items["x"]["model_gone"]), (5, "new", True))


class RenameOrderTest(unittest.TestCase):
    def test_failed_instance_rename_leaves_the_roster_untouched(self):
        from claudeops import atomic_json
        from claudeops.commands import web
        with tempfile.TemporaryDirectory() as d:
            roster, models = os.path.join(d, "roster.tsv"), os.path.join(d, "models.tsv")
            text = f"name\tcwd\nold\t{d}\tm\tclaude\n"
            for p in (roster, models):
                with open(p, "w") as f:
                    f.write(text)

            def busy(_old, _new):
                raise atomic_json.LockError("busy")

            with mock.patch.object(web, "ROSTER_TSV", roster), mock.patch.object(web, "MODELS_TSV", models), \
                    mock.patch.object(web, "find_sessions", lambda **_kw: []), \
                    mock.patch.object(web.inst_mod, "get_instance", lambda _n: None), \
                    mock.patch.object(web.inst_mod, "rename_blueprint", busy):
                with self.assertRaises(atomic_json.LockError):
                    web._edit_project("old", "new", d, "m", "claude")
            for p in (roster, models):
                with open(p) as f:
                    self.assertEqual(f.read(), text)


if __name__ == "__main__":
    unittest.main()
