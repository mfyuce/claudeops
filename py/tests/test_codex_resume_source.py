"""cwd'den konuşma seçimi (`resolve_resume_id` ve kimliksiz transkript yedeği) alt ajan ya da `codex exec` rollout'unu
oturumun konuşması saymaz; etkileşimli kaynaklar (`cli`, `vscode`, kaynaksız eski kayıt) seçilmeye devam eder."""
import json
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops.providers import codex_provider as xp  # noqa: E402

MINE = "11111111-1111-1111-1111-111111111111"
OTHER = "22222222-2222-2222-2222-222222222222"


class CodexResumeSourceTest(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="cops-codex-source-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.cwd = os.path.join(self.d, "proje")
        p = mock.patch.object(xp, "SESSIONS_DIR", os.path.join(self.d, "sessions"))
        p.start()
        self.addCleanup(p.stop)
        self.p = xp.CodexProvider()

    def rollout(self, sid, mtime, **meta):
        day = os.path.join(xp.SESSIONS_DIR, "2026", "12", "22")
        os.makedirs(day, exist_ok=True)
        path = os.path.join(day, f"rollout-2026-12-22T10-00-00-{sid}.jsonl")
        with open(path, "w", encoding="utf-8") as f:
            f.write(json.dumps({"type": "session_meta", "payload": {"id": sid, "cwd": self.cwd, **meta}}) + "\n")
        os.utime(path, (mtime, mtime))
        return path

    def test_newer_non_interactive_rollout_is_skipped(self):
        for meta in ({"source": "exec"}, {"source": "mcp"}, {"source": {"subagent": "review"}},
                     {"source": {"subagent": {"thread_spawn": {"parent_thread_id": MINE, "depth": 1}}}},
                     {"source": {"internal": "memory_consolidation"}}, {"source": "cli", "thread_source": "subagent"}):
            with self.subTest(meta=meta):
                mine = self.rollout(MINE, 1000, source="cli")
                self.rollout(OTHER, 2000, **meta)
                self.assertEqual(self.p.resolve_resume_id(self.cwd), MINE)
                self.assertEqual(self.p._rollout_path(self.cwd, None), mine)

    def test_only_non_interactive_rollouts_resume_nothing(self):
        self.rollout(OTHER, 2000, source="exec")
        self.assertIsNone(self.p.resolve_resume_id(self.cwd))
        self.assertIsNone(self.p._rollout_path(self.cwd, None))

    def test_interactive_sources_are_accepted(self):
        for meta in ({"source": "cli"}, {"source": "vscode"}, {"source": {"custom": "atlas"}}, {}):
            with self.subTest(meta=meta):
                self.rollout(MINE, 1000, source="cli")
                self.rollout(OTHER, 2000, **meta)
                self.assertEqual(self.p.resolve_resume_id(self.cwd), OTHER)

    def test_exact_sid_is_read_whatever_its_source(self):
        path = self.rollout(OTHER, 2000, source="exec")
        self.assertEqual(self.p._rollout_path(self.cwd, OTHER), path)


if __name__ == "__main__":
    unittest.main()
