"""rs/prov G10: biten `run_key` yeniden kullanılınca eski onay dosyaları kalmaz; `-` ile başlayan prompt çalıştırılmaz."""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import ucli_approval as ua  # noqa: E402
from claudeops.providers import base  # noqa: E402
from claudeops.providers.claude_provider import ClaudeProvider  # noqa: E402
from test_rsprov_g10_approval import _Base  # noqa: E402


class Reuse(_Base):
    def old_run(self, state="done"):
        d = ua.register("kosu", self.d, "s", ["a"])
        for rel in ("consumed", "pending/eski.json", "answers/eski.json", "suspended/eski.json"):
            with open(os.path.join(d, rel), "w") as f:
                f.write('{"id": "eski", "status": "pending"}')
        os.makedirs(os.path.join(d, "answers", "alt"))
        self.assertTrue(ua.set_state("kosu", state))
        return d

    def left(self, d):
        return sorted(os.path.relpath(os.path.join(r, n), d) for r, ds, fs in os.walk(d) for n in ds + fs)

    def test_finished_key_reuse_starts_clean(self):
        for state in ("done", "expired"):
            d = self.old_run(state)
            self.assertEqual(ua.register("kosu", self.d, "s", ["b"]), d)
            self.assertEqual(self.left(d), ["answers", "pending", "suspended"], state)
            self.assertEqual(ua.pending("kosu"), [])
            self.assertTrue(ua.set_state("kosu", "done"))

    def test_symlink_inside_is_removed_not_followed(self):
        d = self.old_run()
        outside = os.path.join(self.d, "disarida")
        os.makedirs(outside)
        open(os.path.join(outside, "kalir"), "w").close()
        os.symlink(outside, os.path.join(d, "pending", "bag"))
        ua.register("kosu", self.d, "s", ["b"])
        self.assertTrue(os.path.exists(os.path.join(outside, "kalir")))
        self.assertEqual(os.listdir(os.path.join(d, "pending")), [])

    def test_live_run_files_are_kept(self):
        d = self.old_run("suspended")
        with self.assertRaises(FileExistsError):
            ua.register("kosu", self.d, "s", ["b"])
        self.assertIn("pending/eski.json", self.left(d))
        self.assertIn("consumed", self.left(d))

    def test_unremovable_artifact_refuses_registration(self):
        self.old_run()
        with mock.patch.object(ua.os, "unlink", side_effect=PermissionError(13, "yok")):
            with self.assertRaises(PermissionError):
                ua.register("kosu", self.d, "s", ["b"])
        self.assertEqual(ua.get("kosu")["argv_resume"], ["a"])


class HyphenPrompt(unittest.TestCase):
    def test_hyphen_prompt_is_refused_before_spawn(self):
        p = ClaudeProvider()
        with mock.patch.object(p, "oneshot_argv", return_value=["claude", "-p", "x"]), \
                mock.patch.object(base, "_run_grouped") as run:
            for prompt in ("--dangerously-skip-permissions", "-x"):
                with self.assertRaises(base.OneshotError):
                    p.oneshot(prompt, None, "/nonexistent")
        run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
