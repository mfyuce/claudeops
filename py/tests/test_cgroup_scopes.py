"""tmux sunucusu/oturumları ayrı systemd kapsamlarına taşınır (23 Ara: oomd bütün filoyu tek birimle öldürdü)."""
import os
import sys
import unittest
from types import SimpleNamespace as NS
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import cgroup_scopes as cg  # noqa: E402

TERM = "/user.slice/app.slice/gnome-terminal-server.service"


class CgroupScopesTest(unittest.TestCase):
    def run_ensure(self, groups, rows="10\t20\tab.c\n", start_rc=0):
        calls = []

        def run(cmd, **kw):
            if cmd[0] == "tmux":
                return NS(returncode=0, stdout=rows)
            calls.append(cmd)
            return NS(returncode=start_rc if "StartTransientUnit" in cmd else 0, stdout="")

        with mock.patch.object(cg.shutil, "which", lambda n: "/usr/bin/busctl"), mock.patch.object(cg, "diag_log", lambda *a, **k: None):
            res = cg.ensure(run=run, cgroup=lambda p: groups.get(p, ""), tree=lambda p: [20, 21, 22] if p == 20 else [p])
        return res, calls

    def test_server_and_pane_tree_get_own_scopes(self):
        res, calls = self.run_ensure({10: TERM, 20: TERM, 21: TERM, 22: "/user.slice/app.slice/build.scope"})
        self.assertEqual(res["moved"], ["cops-tmux.scope", "cops-s-ab_c.scope"])
        self.assertIn("10", calls[0])
        self.assertNotIn("20", calls[0])                       # sunucu yalnız kendisi
        self.assertEqual(calls[1][calls[1].index("au") + 1:calls[1].index("au") + 4], ["2", "20", "21"])   # ayrı birimdeki torun kalır

    def test_already_in_place_is_left_alone(self):
        res, calls = self.run_ensure({10: "/a/cops-tmux.scope", 20: "/a/cops-s-ab_c.scope"})
        self.assertEqual((res, calls), ({"moved": [], "failed": []}, []))

    def test_existing_unit_is_attached(self):
        res, calls = self.run_ensure({10: "/a/cops-tmux.scope", 20: TERM, 21: TERM}, start_rc=1)
        self.assertEqual(res["moved"], ["cops-s-ab_c.scope"])
        self.assertIn("AttachProcessesToUnit", calls[1])

    def test_no_server_does_nothing(self):
        res, calls = self.run_ensure({}, rows="")
        self.assertEqual(calls, [])


if __name__ == "__main__":
    unittest.main()
