"""scripts/session-ping.sh hedef seçimi: ön ekle eşleşen çalışanlar arasında EN YENİ oturum (19 Ara olayı: eski cops20261218_1'e düştü)."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

JQ = Path(__file__).resolve().parents[2] / "scripts" / "session-ping-pick.jq"


def pick(prefix, sessions):
    out = subprocess.run(["jq", "-c", "--arg", "p", prefix, "-f", str(JQ)], input=json.dumps({"sessions": sessions}),
                         capture_output=True, text=True, check=True).stdout.strip()
    return json.loads(out)["name"] if out else None


def s(name, running=True, host="local", pid=1):
    return {"name": name, "running": running, "host": host, "pid": pid, "busy": False}


@unittest.skipUnless(shutil.which("jq"), "jq yok")
class SessionPingPick(unittest.TestCase):
    def test_newest_date_wins_over_first_match(self):
        self.assertEqual(pick("cops2026", [s("cops20261218_1", pid=10), s("cops20261219", pid=20)]), "cops20261219")

    def test_order_independent(self):
        self.assertEqual(pick("cops2026", [s("cops20261219", pid=20), s("cops20261218_1", pid=10)]), "cops20261219")

    def test_numeric_suffix_not_lexicographic(self):
        self.assertEqual(pick("cops2026", [s("cops20261219_10"), s("cops20261219_2"), s("cops20261219")]), "cops20261219_10")

    def test_ignores_stopped_and_remote(self):
        got = pick("cops2026", [s("cops20261219_5", running=False), s("cops20261219_6", host="node_b"), s("cops20261218_1")])
        self.assertEqual(got, "cops20261218_1")

    def test_no_digits_falls_back_to_pid_and_none(self):
        self.assertEqual(pick("buweb", [s("buweb", pid=5)]), "buweb")
        self.assertIsNone(pick("cops2026", [s("other")]))

    def _run(self, session_doc):
        """Betiği sahte HOME ve sahte curl ile koşar; (çıktı, yazılan istek sayısı)."""
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / ".claude" / "claudeops").mkdir(parents=True)
            (root / ".claude" / "sessions").mkdir()
            (root / ".claude" / "claudeops" / "web.token").write_text("x")
            if session_doc is not None:
                (root / ".claude" / "sessions" / "77.json").write_text(json.dumps(session_doc))
            (root / "status.json").write_text(json.dumps({"sessions": [s("cops20261222_9", pid=77)]}))
            (root / "msg.txt").write_text("tur")
            fake = root / "bin" / "curl"
            fake.parent.mkdir()
            fake.write_text('#!/bin/bash\ncat >/dev/null\ncase "$*" in */api/status*) cat "$HOME/status.json";; '
                            '*) echo x >> "$HOME/sent"; echo \'{"ok":true}\';; esac\n')
            fake.chmod(0o755)
            env = dict(os.environ, HOME=str(root), PATH=f"{fake.parent}:{os.environ['PATH']}")
            r = subprocess.run(["bash", str(JQ.with_name("session-ping.sh")), "cops2026", str(root / "msg.txt")],
                               env=env, capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            sent = root / "sent"
            return r.stdout, len(sent.read_text().split()) if sent.exists() else 0

    def test_open_dialog_is_not_answered_by_the_ping(self):
        out, n = self._run({"pid": 77, "waitingFor": "dialog open"})
        self.assertEqual(n, 0)
        self.assertIn("soru kutusunda", out)

    def test_idle_or_unknown_session_still_gets_the_ping(self):
        self.assertEqual(self._run({"pid": 77})[1], 1)
        self.assertEqual(self._run(None)[1], 1)


if __name__ == "__main__":
    unittest.main()
