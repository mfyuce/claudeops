"""`cops close` ile kapatılan proje fazı `planned` kalsa da periyodik turda açılmaz (7 Ara rsstew); insanın verdiği aktif faz
`# CLOSED` işaretini kaldırır, beyninki kaldırmaz."""
import dataclasses
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import close as close_cmd, web_steward as ws  # noqa: E402

from steward_testlib import _Tmp  # noqa: E402

NOW = 1_000_000.0


class Due(unittest.TestCase):
    def starts(self, closed):
        world = dataclasses.replace(sw.World(sid="default", owners={"a": "default"}, brains={}), closed=frozenset(closed))
        acts, _ = sw.plan_tick([], {"a": sw.Project(name="a", phase="planned", cadence_minutes=60)}, {},
                               sw.Config(enabled=True, mode="act", auto_start=True), NOW, [], [], world=world)
        return [x.name for x in acts if x.kind == "start"]

    def test_closed_project_is_not_due(self):
        self.assertEqual(self.starts([]), ["a"])
        self.assertEqual(self.starts(["a"]), [])


class Reopen(_Tmp):
    def run_upsert(self, **data):
        calls = []
        with mock.patch.object(close_cmd, "uncomment_models", lambda n, dry_run=False: calls.append(n) or "restored"), \
                mock.patch.object(ws, "_in_roster", lambda n: True):
            self.assertTrue(ws.http_project_upsert(dict({"name": "zzclosed"}, **data))["ok"])
        return calls

    def test_human_active_phase_reopens_brain_and_pause_do_not(self):
        self.assertEqual(self.run_upsert(phase="planned"), ["zzclosed"])
        self.assertEqual(self.run_upsert(phase="planned", actor="brain"), [])
        self.assertEqual(self.run_upsert(phase="paused"), [])
        self.assertEqual(self.run_upsert(notes="x"), [])


if __name__ == "__main__":
    unittest.main()
