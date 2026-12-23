"""guard: adı rakam/_N ile biten roster kaydı çalışıyorsa her geçişte yeniden AÇILMAZ (review cliops 17 Kas)."""
import os
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from claudeops import guard  # noqa: E402
from claudeops.roster import RosterEntry  # noqa: E402


class GuardDigitNames(unittest.TestCase):
    def _run(self, running_names):
        roster = [RosterEntry("ysf2", "/x", "m"), RosterEntry("hc", "/y", "m"), RosterEntry("gone", "/z", "m")]
        models = {"ysf2": "m", "hc": "m", "gone": "m"}
        import re
        sess = [SimpleNamespace(name=n, base=re.sub(r"\d+$", "", n)) for n in running_names]   # Session.base gibi sondaki rakamlar atılır
        with mock.patch.object(guard, "find_sessions", return_value=sess), mock.patch.object(guard, "read_roster", return_value=roster), \
                mock.patch.object(guard, "read_models", return_value=models), mock.patch.object(guard, "duplicates", return_value=[]), \
                mock.patch.object(guard, "spawn_session", return_value="spawned") as sp, mock.patch.object(guard, "detect_display", return_value=":0"):
            res = guard.guard_once(dry_run=True, spawn_delay=0)
        return res, sp

    def test_running_digit_named_entry_not_missing(self):
        res, _ = self._run(["ysf2", "hc"])
        self.assertEqual([e.name for e in res.missing], ["gone"])        # ysf2 çalışıyor: eksik DEĞİL

    def test_really_missing_still_reported(self):
        res, _ = self._run(["hc"])
        self.assertEqual(sorted(e.name for e in res.missing), ["gone", "ysf2"])

    def test_running_hc2_does_not_hide_missing_hc(self):
        roster = [RosterEntry("hc", "/y", "m"), RosterEntry("hc2", "/y2", "m")]
        models = {"hc": "m", "hc2": "m"}
        sess = [SimpleNamespace(name="hc2", base="hc")]          # yalnız hc2 çalışıyor
        with mock.patch.object(guard, "find_sessions", return_value=sess), mock.patch.object(guard, "read_roster", return_value=roster), \
                mock.patch.object(guard, "read_models", return_value=models), mock.patch.object(guard, "duplicates", return_value=[]), \
                mock.patch.object(guard, "detect_display", return_value=":0"):
            res = guard.guard_once(dry_run=True, spawn_delay=0)
        self.assertEqual([e.name for e in res.missing], ["hc"])

    def test_legacy_suffix_name_still_counts_as_base(self):
        roster = [RosterEntry("hc", "/y", "m")]
        sess = [SimpleNamespace(name="hc58", base="hc")]         # roster'da olmayan geçiş adı: base ile eşlenir
        with mock.patch.object(guard, "find_sessions", return_value=sess), mock.patch.object(guard, "read_roster", return_value=roster), \
                mock.patch.object(guard, "read_models", return_value={"hc": "m"}), mock.patch.object(guard, "duplicates", return_value=[]), \
                mock.patch.object(guard, "detect_display", return_value=":0"):
            res = guard.guard_once(dry_run=True, spawn_delay=0)
        self.assertEqual(res.missing, [])


class GuardVerifiesOpen(unittest.TestCase):
    """Açılış süreçten doğrulanır: görünmeyen ya da hemen ölen oturum `error:` olur. Tarama, açma ve saat taklit."""

    def run_guard(self, alive, **kw):
        """`alive(ad, açılıştan geçen sn)` -> süreç görünür mü. `bad`ın açılışı reddedilir."""
        clock, born = [0.0], {}
        names = ("aa", "bad", "bb")

        def spawn(**k):
            if k["name"] == "bad":
                raise ValueError("ret")
            born[k["name"]] = clock[0]
            return "new"

        def scan(measure_cpu):
            return [SimpleNamespace(name=n, base=n) for n, t in born.items() if alive(n, clock[0] - t)]

        def sleep(sec):
            clock[0] += sec
        with mock.patch.object(guard, "find_sessions", side_effect=scan), \
                mock.patch.object(guard, "read_roster", return_value=[RosterEntry(n, "/x", "m") for n in names]), \
                mock.patch.object(guard, "read_models", return_value={n: "m" for n in names}), \
                mock.patch.object(guard, "duplicates", return_value=[]), \
                mock.patch.object(guard, "time", SimpleNamespace(monotonic=lambda: clock[0], sleep=sleep)), \
                mock.patch.object(guard, "spawn_session", side_effect=spawn):
            res = guard.guard_once(display=":0", spawn_delay=0, **kw)
        self.elapsed = clock[0]
        return {n: str(k).split(":")[0] for n, k in res.spawned}

    def test_missing_process_is_an_error(self):
        self.assertEqual(self.run_guard(lambda n, t: n == "bb"), {"aa": "error", "bad": "error", "bb": "new"})
        self.assertLessEqual(self.elapsed, 26)

    def test_process_that_dies_at_once_is_an_error(self):
        self.assertEqual(self.run_guard(lambda n, t: n == "bb" or t < 3)["aa"], "error")

    def test_opened_sessions_end_the_wait_early(self):
        self.assertEqual(self.run_guard(lambda n, t: True), {"aa": "new", "bad": "error", "bb": "new"})
        self.assertLess(self.elapsed, 10)

    def test_dry_run_does_not_wait(self):
        self.assertEqual(self.run_guard(lambda n, t: False, dry_run=True)["aa"], "new")
        self.assertEqual(self.elapsed, 0)


if __name__ == "__main__":
    unittest.main()
