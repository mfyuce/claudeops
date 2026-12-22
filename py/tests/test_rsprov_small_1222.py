"""22 Ara inceleme küçükleri: ucli sürdürme nesne olmayan JSON, kota okuması iki kez düşünce son iyi değer, `abstained` host ayrımı."""
import os
import shutil
import sys
import tempfile
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import orchestration as orch, ucli_approval, ucli_client, usage_state  # noqa: E402


class ResumeOutputTest(unittest.TestCase):
    def test_non_object_json_is_bad_output(self):
        for out in ("[1]", '"x"', "3", "null"):
            saved = []
            done = types.SimpleNamespace(returncode=0, stdout=out, stderr="")
            with mock.patch.object(ucli_client, "_run_grouped", return_value=done), \
                    mock.patch.object(ucli_approval, "set_result", lambda *a: saved.append(a)):
                res = ucli_client._run_resume("k", "ap", ["ucli"], 5.0, None)
            self.assertEqual(res, {"ok": False, "error": "bad output"}, out)
            self.assertEqual(saved[0][1], "done", out)


class UsageKeepTest(unittest.TestCase):
    def test_second_failure_keeps_last_good_value(self):
        d = tempfile.mkdtemp(prefix="cops-usage-")
        self.addCleanup(shutil.rmtree, d, True)
        with mock.patch.object(usage_state, "STATE_PATH", os.path.join(d, "u.json")):
            usage_state.set_all({"claude": {"available": True, "entries": [1]}}, now=100.0)
            for t in (200.0, 300.0, 400.0):
                usage_state.set_all({"claude": {"available": False, "reason": "x"}}, now=t)
            got = usage_state.get(now=400.0)["providers"]["claude"]
        self.assertEqual(got["entries"], [1])
        self.assertEqual(got["ok_at"], 100.0)
        self.assertTrue(got["stale_data"])


class AbstainedTest(unittest.TestCase):
    def test_same_name_on_other_host_is_still_listed(self):
        def r(seq, host, status, key=None):
            return orch.RunResult(seq=seq, kind="worker_result", role="worker", host=host, name="n", cli="claude",
                                  created_at=0.0, status=status, verdict=key, verdict_key=key)
        out = orch.resolve_outcome([r(1, "local", "ok", "a"), r(2, "h2", "timeout")])
        self.assertEqual(out.abstained, [{"name": "n", "status": "timeout"}])


if __name__ == "__main__":
    unittest.main()
