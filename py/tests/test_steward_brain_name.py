"""Geçersiz `brain_name` ayarı varsayılan `degnekci`ye DÜŞMEZ (yanlış, canlı beyni kapatırdı): ayar YOKSA varsayılan ad kalır;
VARSA ama geçersizse beyin açma/kapama/yeniden açma açık hatayla reddedilir, yazım (CLI config) reddedilir. Canlı ad kullanılmaz:
oturum/süreç işlevleri patlayan sahtelerle değiştirilir, ayar geçici dosyada (`_Tmp`)."""
import argparse
import io
import json
import os
import sys
import unittest
from contextlib import redirect_stdout
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from steward_testlib import _Tmp  # noqa: E402
from claudeops import settings, steward as sw  # noqa: E402
from claudeops.commands import steward as cs, web_steward as ws  # noqa: E402


def _write(obj):
    with open(settings.SETTINGS_JSON, "w", encoding="utf-8") as f:
        json.dump(obj, f)


def _boom(*a, **k):
    raise AssertionError("oturum işlevine dokunuldu")


class TestBrainName(_Tmp):
    def test_absent_or_empty_keeps_default_name(self):
        self.assertEqual(settings.steward_config().brain_name, "degnekci")
        _write({"steward": {"brain_name": ""}})
        self.assertEqual(settings.steward_config().brain_name, "degnekci")
        _write({"steward": {"brain_name": "benim_beyin2"}})
        self.assertEqual(settings.steward_config().brain_name, "benim_beyin2")

    def test_invalid_does_not_fall_back(self):
        _write({"steward": {"brain_name": "deg-nekci"}})
        cfg = settings.steward_config()
        self.assertEqual(cfg.brain_name, "deg-nekci")        # varsayılana DÜŞMEZ
        self.assertFalse(sw.brain_name_valid(cfg.brain_name))
        self.assertIn("invalid brain_name 'deg-nekci'", sw.brain_name_error(cfg))

    def test_start_stop_restart_refused_without_touching_sessions(self):
        _write({"steward": {"brain_name": "deg-nekci", "enabled": "on"}})
        cfg = settings.steward_config()
        with mock.patch.object(ws, "_running", _boom), mock.patch.object(ws, "_act", _boom), \
                mock.patch.object(ws, "ensure_workspace", _boom), mock.patch.object(ws, "spawn_session", _boom, create=True):
            for res in (ws.brain_start(cfg), ws.brain_stop(cfg), ws.brain_restart_for_stuck_input(cfg)):
                self.assertFalse(res["ok"])
                self.assertIn("invalid brain_name", res["error"])

    def test_valid_name_still_reaches_sessions(self):
        _write({"steward": {"brain_name": "benim_beyin2"}})
        cfg = settings.steward_config()
        with mock.patch.object(ws, "_running", return_value=None) as r:
            self.assertEqual(ws.brain_stop(cfg), {"ok": True, "stopped": False})
        r.assert_called_once_with("benim_beyin2")

    def test_cli_config_rejects_invalid_write(self):
        args = argparse.Namespace(key="brain_name", value="deg-nekci", sid="default")
        out = io.StringIO()
        with redirect_stdout(out):
            rc = cs.cmd_config(args)
        self.assertEqual(rc, 1)
        self.assertIn("geçersiz", out.getvalue())
        self.assertEqual(settings.steward_config().brain_name, "degnekci")        # yazılmadı
        args.value = "benim_beyin2"
        with redirect_stdout(io.StringIO()):
            self.assertEqual(cs.cmd_config(args), 0)
        self.assertEqual(settings.steward_config().brain_name, "benim_beyin2")


if __name__ == "__main__":
    unittest.main()
