"""scripts/session-ping.sh hedef seçimi: ön ekle eşleşen çalışanlar arasında EN YENİ oturum (19 Ara olayı: eski cops20261218_1'e düştü)."""
import json
import shutil
import subprocess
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
        got = pick("cops2026", [s("cops20261219_5", running=False), s("cops20261219_6", host="yuhem"), s("cops20261218_1")])
        self.assertEqual(got, "cops20261218_1")

    def test_no_digits_falls_back_to_pid_and_none(self):
        self.assertEqual(pick("buweb", [s("buweb", pid=5)]), "buweb")
        self.assertIsNone(pick("cops2026", [s("other")]))


if __name__ == "__main__":
    unittest.main()
