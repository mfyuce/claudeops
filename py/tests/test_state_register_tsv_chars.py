"""TBD#374 (a) S3: model alanı TSV'ye sahte satır yazamaz."""
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops.commands import web  # noqa: E402


class _Tmp(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.d = d.name

    def patch(self, obj, name, value):
        p = mock.patch.object(obj, name, value)
        p.start()
        self.addCleanup(p.stop)


class RegisterRejectsControlChars(_Tmp):
    def setUp(self):
        super().setUp()
        self.patch(web, "ROSTER_TSV", os.path.join(self.d, "roster.tsv"))
        self.patch(web, "MODELS_TSV", os.path.join(self.d, "models.tsv"))
        self.patch(web, "find_sessions", lambda **k: [])
        self.patch(web.inst_mod, "get_instance", lambda name: None)

    def _files(self):
        return [os.path.exists(web.ROSTER_TSV), os.path.exists(web.MODELS_TSV)]

    def test_s3_register_model_with_newline_or_tab(self):
        for bad in ("m\nsahte\t/etc", "a\tb", "a\rb"):
            with self.subTest(bad=bad):
                res = web._register_project("zza", self.d, bad, lang="en")
                self.assertFalse(res["ok"])
                self.assertEqual(res["error"], "model contains invalid characters")
                self.assertEqual(self._files(), [False, False])

    def test_s3_edit_model_with_newline(self):
        self.assertTrue(web._register_project("zza", self.d, "m")["ok"])
        with open(web.ROSTER_TSV, encoding="utf-8") as f:
            before = f.read()
        res = web._edit_project("zza", "zza", self.d, "m\nsahte\t/etc", lang="en")
        self.assertEqual(res.get("error"), "model contains invalid characters")
        with open(web.ROSTER_TSV, encoding="utf-8") as f:
            self.assertEqual(f.read(), before)

    def _names(self):
        return [r["name"] for r in web._read_tsv_raw(web.ROSTER_TSV)]

    def _edit_with_race(self, race):
        """`race`, kilitsiz denetimden SONRA ve kilitli yazımdan ÖNCE koşar (`default_model_for` o arada çağrılır)."""
        for n in ("a", "b"):
            self.assertTrue(web._register_project(n, self.d, "m")["ok"])
        renamed = []
        self.patch(web.inst_mod, "rename_blueprint", lambda o, n: renamed.append((o, n)))
        self.patch(web, "default_model_for", lambda p: race() or "m")
        return web._edit_project("b", "x", self.d, "", lang="en"), renamed

    def test_w5_name_taken_meanwhile_is_refused(self):
        res, renamed = self._edit_with_race(lambda: web._append_tsv_line(web.ROSTER_TSV, ["x", self.d, "m", "claude"]))
        self.assertEqual(res.get("code"), "already_registered")
        self.assertEqual((self._names(), renamed), (["a", "b", "x"], []))

    def test_w5_row_renamed_meanwhile_is_refused(self):
        res, renamed = self._edit_with_race(
            lambda: web._replace_tsv_line(web.ROSTER_TSV, "b", ["c", self.d, "m", "claude"]) and None)
        self.assertEqual(res.get("code"), "not_registered")
        self.assertEqual((self._names(), renamed), (["a", "c"], []))

    def test_w5_plain_rename_still_works(self):
        res, renamed = self._edit_with_race(lambda: None)
        self.assertTrue(res["ok"], res)
        self.assertEqual((self._names(), renamed), (["a", "x"], [("b", "x")]))


if __name__ == "__main__":
    unittest.main()
