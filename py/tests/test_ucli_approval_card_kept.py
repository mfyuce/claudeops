"""ucli 75 ile askıya alınırken onay kartını (`pending/<id>.json`) ve görev durumunu (`suspended/<id>.json`) yazar, SONRA
çıkar. Kayıt (`register`) bu çıkıştan sonra yapılır; önceki koşunun artıklarını silme adımı kayıtta olursa ucli'nin az önce
yazdığı kart da silinir: onay cevaplanamaz, sürdürülemez. Artıklar ucli BAŞLAMADAN silinmeli."""
import json
import os
import sys
import tempfile
import unittest
from types import SimpleNamespace as NS
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from claudeops import ucli_approval as ap  # noqa: E402
from claudeops import ucli_client as uc  # noqa: E402

ID = "a" * 32


class CardKeptTest(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.addCleanup(__import__("shutil").rmtree, self.d, True)
        for p in (mock.patch.object(ap, "ROOT", self.d),
                  mock.patch.object(uc, "resolve_binary", return_value="/bin/ucli"),
                  mock.patch.object(uc, "binary_supports_flag", lambda *a, **k: True)):
            p.start()
            self.addCleanup(p.stop)

    def suspend_writing_card(self):
        def fake_ucli(argv, **kw):
            d = argv[argv.index("--approval-dir") + 1]
            with open(os.path.join(d, "pending", ID + ".json"), "w") as f:
                json.dump({"id": ID, "status": "pending", "summary": "yaz"}, f)
            with open(os.path.join(d, "suspended", ID + ".json"), "w") as f:
                f.write("{}")
            return NS(returncode=75, stdout='{"suspended":{"id":"%s"}}\n' % ID, stderr="")
        with mock.patch.object(uc, "_run_grouped", side_effect=fake_ucli):
            return uc.ucli_chat_once("/w", "do", approval_run_key="r1", extra_args=["--allow-edit", "--ask-edit"])

    def test_card_written_by_the_suspending_run_survives_registration(self):
        out = self.suspend_writing_card()
        self.assertEqual(out["status"], "suspended")
        self.assertEqual([p["id"] for p in ap.pending("r1")], [ID])
        self.assertTrue(os.path.exists(os.path.join(self.d, "r1", "suspended", ID + ".json")))
        ok, _ = ap.answer("r1", ID, "approve")
        self.assertTrue(ok)

    def test_previous_runs_artifacts_are_still_cleared_before_the_new_run(self):
        d = ap.dir_for("r1", create=True)
        for rel in ("consumed", "pending/eski.json", "answers/eski.json"):
            with open(os.path.join(d, rel), "w") as f:
                f.write('{"id": "eski", "status": "pending"}')
        with open(ap._index_path(), "w") as f:
            json.dump({"r1": {"state": "done"}}, f)
        self.suspend_writing_card()
        self.assertFalse(os.path.exists(os.path.join(d, "consumed")))
        self.assertEqual(sorted(os.listdir(os.path.join(d, "pending"))), [ID + ".json"])
        self.assertEqual(os.listdir(os.path.join(d, "answers")), [])
        self.assertEqual(ap.get("r1")["state"], "suspended")


if __name__ == "__main__":
    unittest.main()
