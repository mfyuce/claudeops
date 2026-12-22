"""Soru anahtarı (/q/<id>?k=) beyne/listelere sızmaz (22 Ara inceleme WS-1): token'sız sahip-cevabı kapısı."""
import dataclasses
import inspect
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_steward as ws  # noqa: E402


class QuestionKeyTest(unittest.TestCase):
    def test_public_dict_has_no_key(self):
        q = sw.Question(id="q1", project="p", text="t", created_at=1.0, key="SECRETKEY")
        self.assertIsNotNone(q)
        d = ws._question_public(q)
        self.assertNotIn("key", d)
        self.assertEqual(d["id"], "q1")
        self.assertEqual(q.key, "SECRETKEY")          # nesnenin kendisi değişmez

    def test_list_endpoints_use_the_public_form(self):
        for fn in (ws.http_state, ws.http_questions, ws.http_context):
            src = inspect.getsource(fn)
            self.assertIn("_question_public", src, fn.__name__)
            self.assertNotIn("asdict(q) for q in", src, fn.__name__)


class FileReadGateTest(unittest.TestCase):
    def test_non_default_identity_is_gated_even_for_nonstandard_names(self):
        from unittest import mock
        with mock.patch.object(ws, "_read_denied", return_value={"ok": False, "error": "not own"}) as gate, \
                mock.patch.object(ws, "_project_cwd", side_effect=AssertionError("dosyaya inilmemeli")):
            r = ws.http_file("9digit", "README.md", sid="other")
        gate.assert_called_once()
        self.assertFalse(r["ok"])


class RegisterObserveTest(unittest.TestCase):
    def test_brain_register_in_observe_mode_is_dry_and_touches_nothing(self):
        import tempfile
        from types import SimpleNamespace as NS
        from unittest import mock
        d = os.path.join(tempfile.mkdtemp(), "yeni")
        cfg = NS(sid="default", role="brain", mode="observe")
        with mock.patch.object(ws, "steward_config", return_value=cfg), mock.patch.object(ws, "_remember_dry"), \
                mock.patch.object(ws, "_upper_model_gate", return_value=None):
            r = ws.http_register({"name": "yeniproje", "cwd": d, "actor": "brain", "goal": "x"})
        self.assertTrue(r.get("dry"), r)
        self.assertFalse(os.path.exists(d))          # klasör açılmadı


if __name__ == "__main__":
    unittest.main()
