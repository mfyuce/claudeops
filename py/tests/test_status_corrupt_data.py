"""D2a-1: bozuk durum verisi /api/status'u düşürmez; uç nokta kullanıcı:parola@ ve ntfy topic'i tarayıcıya gitmez."""
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import dist_check, instances, model_usage, periodic, snapshot  # noqa: E402
from claudeops.commands import web  # noqa: E402


class CorruptStatusDataTest(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.addCleanup(lambda: __import__("shutil").rmtree(self.d, ignore_errors=True))

    def test_tunnel_url_not_utf8(self):
        with mock.patch.object(web, "CLAUDEOPS_DIR", self.d):
            open(os.path.join(self.d, "tunnel_url.txt"), "wb").write(b"\xff\xfe")
            self.assertEqual(web._tunnel_info(), {"url": None, "label": None})

    def test_legacy_snapshot_not_utf8(self):
        p = os.path.join(self.d, "last_snapshot.json")
        open(p, "wb").write(b"\xff")
        with mock.patch.object(snapshot, "SNAPSHOT_JSON", p):
            self.assertEqual(snapshot._migrate_legacy(), [])

    def test_snapshot_info_wrong_types(self):
        for snap in ({"sessions": 5}, {"mirrors": 5}, {"sessions": "abc", "mirrors": "xyz"}):
            with mock.patch.object(web, "load_latest_snapshot", lambda s=snap: s):
                info = web._snapshot_info()
            self.assertEqual((info["count"], info["mirrors"]), (0, 0))

    def test_periodic_summaries_wrong_types(self):
        for st in ({"orphan_watch": 5, "disk_clean": [1]},
                   {"orphan_watch": {"detail": {"procs": 5, "hogs": "ab", "sockets": []}}, "disk_clean": {"detail": 7}}):
            with mock.patch.object(periodic, "load_state", lambda s=st: s):
                o = periodic.orphan_summary()
                periodic.disk_summary()
            self.assertEqual((o["servers"], o["procs"], o["hogs"]), (0, 0, 0))

    def test_dist_index_not_utf8(self):
        open(os.path.join(self.d, "index.html"), "wb").write(b"\xff\xfe")
        self.assertEqual(dist_check.check_dist(self.d), {"ok": False, "missing": ["index.html"], "reason": "index.html okunamadı"})

    def test_non_object_instance_record_dropped_for_readers(self):
        p = os.path.join(self.d, "instances.json")
        open(p, "w").write('{"version": 1, "instances": {"a": 5, "b": {"cwd": "/x"}, "c": [1]}}')
        with mock.patch.object(instances, "INSTANCES_JSON", p), mock.patch.object(instances, "_cache_key", None):
            self.assertEqual(list(instances.view_instances()), ["b"])
            self.assertEqual(len(instances.read_strict()["instances"]), 3)      # yazıcı ham veriyi korur
        instances._cache_key = None

    def test_fable_label_noise_from_home(self):
        self.assertEqual(model_usage.label_noise("/home/biri.x/.claude/projects"), "-home-biri-x-work-")

    def test_redaction_strips_userinfo_and_ntfy_topic(self):
        out = web._redact_settings_for_wire({
            "ucli_endpoint": "https://kul:SIR@host.example/v1",
            "ucli_services": [{"id": "xx", "env": "XX_KEY", "endpoint": "http://a:SIR@h:8080/v1/"},
                              {"id": "yy", "env": "YY_KEY", "endpoint": "https://temiz.example/v1"}],
            "stewards": {"iso": {"label": "i", "ntfy_topic": "SIR"}, "bos": {"ntfy_topic": ""}, "kotu": 5}})
        self.assertNotIn("SIR", repr(out))
        self.assertEqual(out["ucli_endpoint"], "https://host.example/v1")
        eps = {s["id"]: s["endpoint"] for s in out["ucli_services"]}
        self.assertEqual((eps["xx"], eps["yy"]), ("http://h:8080/v1", "https://temiz.example/v1"))
        self.assertEqual(out["stewards"]["iso"], {"label": "i", "ntfy_topic_set": True})
        self.assertEqual(out["stewards"]["bos"], {"ntfy_topic_set": False})
        self.assertEqual(out["stewards"]["kotu"], 5)


if __name__ == "__main__":
    unittest.main()
