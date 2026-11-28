"""Alt ajan üstün web/betik yetkisini AŞAMAZ (unified-cli K-3 denetimi R2, 2026-11-28): çocuğun `--search-url`,
`--allow-fetch(-domain)` ve `--allow-script` bayrakları güncel ayardan değil, üstün ÇALIŞAN argv'siyle kesişimden gelir.
Gerçek Popen/ağ/tmux YOK."""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from claudeops import ucli_agents as ag  # noqa: E402
from claudeops.providers import ucli_provider as up  # noqa: E402
from test_ucli_agents import AgBase  # noqa: E402

_WEB = ["--search-url", "http://s", "--search-flavor", "searxng",
        "--allow-fetch", "--allow-fetch-domain", "a.org", "--allow-fetch-domain", "b.org"]


class ParentCapsTests(unittest.TestCase):
    def test_reads_flags_in_both_forms(self):
        caps = ag.parent_caps(["ucli", "chat", "--search-url=http://s", "--allow-fetch", "--allow-fetch-domain", "a.org",
                               "--allow-fetch-domain=b.org", "--allow-script=full"])
        self.assertEqual(caps, {"search": True, "fetch_domains": ["a.org", "b.org"], "script": "full"})

    def test_empty_or_unreadable_argv_grants_nothing(self):
        none = {"search": False, "fetch_domains": [], "script": ""}
        self.assertEqual(ag.parent_caps([]), none)
        self.assertEqual(ag.parent_caps(ag.read_cmdline(None)), none)
        self.assertEqual(ag.parent_caps(ag.read_cmdline(-1)), none)

    def test_domains_without_allow_fetch_and_bare_script(self):
        caps = ag.parent_caps(["ucli", "--allow-fetch-domain", "a.org", "--allow-script"])
        self.assertEqual(caps, {"search": False, "fetch_domains": [], "script": "read"})

    def test_read_cmdline_of_live_process(self):
        self.assertTrue(ag.read_cmdline(os.getpid()))


class ChildArgvTests(AgBase):
    def setUp(self):
        super().setUp()
        for p in (mock.patch.object(up, "resolve_binary", lambda: "/bin/ucli"),
                  mock.patch.object(up, "_sync_api_key_file", lambda: False),
                  mock.patch.object(up, "_web_args", lambda *a: list(_WEB)),
                  mock.patch.object(up, "_script_args", lambda *a: ["--allow-script=full"]),
                  mock.patch.object(up, "ucli_limit_overrides", lambda: {}),
                  mock.patch.object(up, "binary_derives_context", lambda b: True),
                  mock.patch.object(up, "binary_supports_flag", lambda b, f: False),
                  mock.patch.object(up, "diag_log", lambda *a, **k: None)):
            p.start()
            self.addCleanup(p.stop)

    def _argv(self, name, **fields):
        if fields.pop("reserve", True):
            got, _ = ag.reserve_child("p", set(), lambda n: False, {"cwd": "/tmp", **fields})
            self.assertEqual(got, name)
        return up.UcliProvider().build_inner_command("/tmp", "m", "read-only", "medium", None, "", name).split()

    def test_parent_without_web_gives_child_none(self):
        argv = self._argv("p_aj1", parent_caps=ag.parent_caps(["ucli", "chat"]))
        for flag in ("--search-url", "--search-flavor", "--allow-fetch", "--allow-fetch-domain", "--allow-script=full"):
            self.assertNotIn(flag, argv)
        self.assertNotIn("http://s", argv)
        self.assertNotIn("a.org", argv)

    def test_child_gets_intersection(self):
        argv = self._argv("p_aj1", parent_caps={"search": True, "fetch_domains": ["b.org", "c.org"], "script": "read"})
        self.assertIn("--search-url", argv)
        self.assertEqual([argv[i + 1] for i, a in enumerate(argv) if a == "--allow-fetch-domain"], ["b.org"])
        self.assertIn("--allow-fetch", argv)
        self.assertIn("--allow-script=read", argv)
        self.assertNotIn("--allow-script=full", argv)

    def test_no_common_domain_drops_fetch(self):
        argv = self._argv("p_aj1", parent_caps={"search": False, "fetch_domains": ["c.org"], "script": "full"})
        self.assertNotIn("--allow-fetch", argv)
        self.assertNotIn("--allow-fetch-domain", argv)
        self.assertIn("--allow-script=full", argv)

    def test_missing_or_broken_record_fails_closed(self):
        for argv in (self._argv("p_aj1"), self._argv("q_aj7", reserve=False),
                     self._argv("p_aj2", parent_caps="all")):
            self.assertNotIn("--search-url", argv)
            self.assertNotIn("--allow-fetch", argv)
            self.assertNotIn("--allow-script=full", argv)

    def test_normal_session_unchanged(self):
        argv = self._argv("p", reserve=False)
        for tok in _WEB + ["--allow-script=full"]:
            self.assertIn(tok, argv)


if __name__ == "__main__":
    unittest.main()
