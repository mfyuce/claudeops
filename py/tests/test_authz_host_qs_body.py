"""authz.resources_from: gövde ve sorgudaki host FARKLIYSA ikisi de kaynak (POST işleyicileri host'u yalnız gövdeden okur)."""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import authz  # noqa: E402


def _pairs(res):
    return sorted((r.host, r.name) for r in res)


class HostQsBodyTest(unittest.TestCase):
    def test_post_query_host_without_body_host_also_checks_local(self):
        r = authz.resources_from("/api/term/input", {"host": ["rem"]}, {"name": "x"})
        self.assertEqual(_pairs(r), [("", "x"), ("rem", "x")])

    def test_post_body_and_query_differ_checks_both(self):
        r = authz.resources_from("/api/term/input", {"host": ["a"]}, {"name": "x", "host": "b"})
        self.assertEqual(_pairs(r), [("a", "x"), ("b", "x")])

    def test_get_query_host_only(self):
        self.assertEqual(_pairs(authz.resources_from("/api/term/output", {"host": ["rem"], "name": ["x"]}, None)), [("rem", "x")])

    def test_same_host_unchanged(self):
        self.assertEqual(_pairs(authz.resources_from("/api/stop", {}, {"name": "x", "host": "rem"})), [("rem", "x")])
        self.assertEqual(_pairs(authz.resources_from("/api/stop", {"host": ["rem"]}, {"name": "x", "host": "rem"})), [("rem", "x")])

    def test_agents_start_resource_is_parent_not_name(self):
        r = authz.resources_from("/api/agents/start", {}, {"name": "benim", "parent": "baskasi"})
        self.assertEqual(_pairs(r), [("", "baskasi")])

    def test_agents_start_without_parent_falls_back_to_name(self):
        r = authz.resources_from("/api/agents/start", {}, {"name": "benim"})
        self.assertEqual(_pairs(r), [("", "benim")])


if __name__ == "__main__":
    unittest.main()
