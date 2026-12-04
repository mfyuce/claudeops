"""TBD#397 madde 4 (sahip, 4 Ara): başlatma payı süreçler arası ortak. Önce her süreç yalnız kendi payını görüyordu (panel,
CLI ve Rust aynı anda Claude oturumu açınca günlük tavan eşzamanlı başlatma sayısı kadar aşılabiliyordu). Pay deposu yazma
dizininde küçük bir SQLite dosyası (`.reservations.db`, WAL, 0600); ölü sürecin payı TTL ile düşer; tavan açıkken depo
kullanılamıyorsa başlatma reddedilir. Gerçek alt süreçler yalnız bu depoyu kullanır; her şey geçici dizinde.
Rust eşi: `tests/real_ledger.rs::shares_are_seen_across_processes_and_languages` ve depo ret vakaları."""
import os
import shutil
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

PY = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, PY)

from claudeops import ucli_cost  # noqa: E402

NOW = 1_790_000_000.0
CHILD = r"""
import sys
from unittest import mock
from claudeops import ucli_cost
base, name, cap, now = sys.argv[1], sys.argv[2], float(sys.argv[3]), float(sys.argv[4])
with mock.patch.object(ucli_cost, "ucli_cost_config",
                       lambda: {"daily_cap_usd": cap, "credit_total_usd": 0.0, "cache_ttl": "5m"}):
    try:
        ucli_cost.reserve(name, now=now, base=base)
        print("ok")
    except ucli_cost.DailyCapExceeded:
        print("cap")
    except ValueError as e:
        print("err", e)
"""


class _Store(unittest.TestCase):
    def setUp(self):
        self.base = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.base, True)
        p = mock.patch("claudeops.settings.SETTINGS_JSON", os.path.join(self.base, "yok", "settings.json"))
        p.start()
        self.addCleanup(p.stop)
        for fn in (ucli_cost.invalidate, ucli_cost._HELD_IN.clear):
            fn()
            self.addCleanup(fn)
        self.db = os.path.join(self.base, ".reservations.db")

    def cap(self, cap):
        return mock.patch.object(ucli_cost, "ucli_cost_config",
                                 lambda: {"daily_cap_usd": cap, "credit_total_usd": 0.0, "cache_ttl": "5m"})

    def child(self, name, cap, now=NOW):
        env = dict(os.environ, PYTHONPATH=PY)
        return subprocess.Popen([sys.executable, "-c", CHILD, self.base, name, repr(cap), repr(now)], env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, cwd=self.base)

    def outcome(self, proc):
        out, err = proc.communicate(timeout=60)
        self.assertEqual(proc.returncode, 0, err)
        return out.strip()

    def refused_store(self, cap=10.0):
        with self.cap(cap), self.assertRaises(ValueError) as cm:
            ucli_cost.reserve("s", now=NOW, base=self.base)
        self.assertNotIsInstance(cm.exception, ucli_cost.DailyCapExceeded)
        self.assertIn("başlatma payı deposu kullanılamıyor: .reservations.db", str(cm.exception))


class SharesAreSeenAcrossProcesses(_Store):
    def test_another_process_share_counts_after_it_exits(self):
        self.assertEqual(self.outcome(self.child("a", 2.0)), "ok")       # ayıran süreç çıktı, pay TTL boyunca durur
        with self.cap(2.0):
            ucli_cost.reserve("b", now=NOW + 1, base=self.base)          # 0 + 1 < 2
            with self.assertRaises(ucli_cost.DailyCapExceeded) as cm:
                ucli_cost.reserve("c", now=NOW + 2, base=self.base)      # 0 + 2 >= 2
        self.assertEqual(cm.exception.today_usd, 2.0)
        self.assertEqual(sorted(ucli_cost.reserved_shares(self.base, NOW + 2)), ["a", "b"])

    def test_concurrent_starts_cannot_oversubscribe_the_cap(self):
        procs = [self.child(f"s{i}", 3.0) for i in range(8)]
        got = sorted(self.outcome(p) for p in procs)
        self.assertEqual(got, ["cap"] * 5 + ["ok"] * 3)
        self.assertEqual(len(ucli_cost.reserved_shares(self.base, NOW)), 3)

    def test_a_dead_process_share_expires_with_the_ttl(self):
        self.assertEqual(self.outcome(self.child("a", 1.0)), "ok")
        with self.cap(1.0):
            with self.assertRaises(ucli_cost.DailyCapExceeded):
                ucli_cost.reserve("b", now=NOW + ucli_cost.RESERVE_TTL - 1, base=self.base)
            ucli_cost.reserve("b", now=NOW + ucli_cost.RESERVE_TTL, base=self.base)
        self.assertEqual(list(ucli_cost.reserved_shares(self.base, NOW + ucli_cost.RESERVE_TTL)), ["b"])

    def test_a_far_future_share_is_pulled_back_to_the_ttl(self):
        with self.cap(1.0):
            ucli_cost.reserve("a", now=NOW + 1e6, base=self.base)        # saat ileri gitmişken ayrıldı
            with self.assertRaises(ucli_cost.DailyCapExceeded):
                ucli_cost.reserve("b", now=NOW, base=self.base)
            self.assertEqual(ucli_cost.reserved_shares(self.base, NOW)["a"][1], NOW + ucli_cost.RESERVE_TTL)
            ucli_cost.reserve("b", now=NOW + ucli_cost.RESERVE_TTL, base=self.base)

    def test_release_and_cap_off_drop_the_share_in_the_store(self):
        with self.cap(5.0):
            ucli_cost.reserve("a", now=NOW, base=self.base)
        ucli_cost.release("a")
        self.assertEqual(ucli_cost.reserved_shares(self.base, NOW), {})
        with self.cap(5.0):
            ucli_cost.reserve("a", now=NOW, base=self.base)
        with self.cap(0.0):
            ucli_cost.reserve("a", now=NOW, base=self.base)
        self.assertEqual(ucli_cost.reserved_shares(self.base, NOW), {})

    def test_the_store_is_private_wal_and_holds_no_log_name(self):
        with self.cap(5.0):
            ucli_cost.reserve("a", now=NOW, base=self.base)
        self.assertEqual(stat.S_IMODE(os.stat(self.db).st_mode), 0o600)
        con = sqlite3.connect(self.db)
        try:
            self.assertEqual(con.execute("PRAGMA journal_mode").fetchone()[0], "wal")
            self.assertEqual(con.execute("PRAGMA user_version").fetchone()[0], 1)
        finally:
            con.close()
        self.assertFalse(self.db.endswith(".jsonl"))
        self.assertEqual(ucli_cost.per_session_usd(NOW, self.base), {})

    def test_cap_off_never_creates_the_store(self):
        with self.cap(0.0):
            ucli_cost.reserve("a", now=NOW, base=self.base)
        self.assertFalse(os.path.exists(self.db))


class AnUnusableStoreRefusesWhileTheCapIsOpen(_Store):
    def corrupt_row(self, usd):
        for suffix in ("", "-wal", "-shm"):
            if os.path.exists(self.db + suffix):
                os.remove(self.db + suffix)
        with self.cap(5.0):
            ucli_cost.reserve("x", now=NOW, base=self.base)
        con = sqlite3.connect(self.db)
        con.execute("UPDATE shares SET usd = ?", (usd,))
        con.commit()
        con.close()

    def test_a_directory_in_its_place(self):
        os.mkdir(self.db)
        self.refused_store()

    def test_a_symlink_in_its_place(self):
        target = os.path.join(self.base, "hedef.db")
        open(target, "w").close()
        os.symlink(target, self.db)
        self.refused_store()
        self.assertEqual(os.path.getsize(target), 0)

    def test_garbage_bytes(self):
        with open(self.db, "wb") as f:
            f.write(b"bu bir veritabani degil" * 100)
        self.refused_store()

    def test_unknown_schema_version(self):
        con = sqlite3.connect(self.db)
        con.execute("PRAGMA user_version = 7")
        con.close()
        self.refused_store()

    def test_bad_share_values(self):
        for usd in ("bir", -1.0, float("inf")):
            self.corrupt_row(usd)
            self.refused_store()

    def test_busy_beyond_the_wait(self):
        with self.cap(5.0):
            ucli_cost.reserve("a", now=NOW, base=self.base)
        holder = sqlite3.connect(self.db, isolation_level=None)
        holder.execute("BEGIN IMMEDIATE")
        try:
            with mock.patch.object(ucli_cost, "RESERVE_BUSY_S", 0.2):
                t0 = time.monotonic()
                self.refused_store()
                self.assertLess(time.monotonic() - t0, 10)
        finally:
            holder.execute("ROLLBACK")
            holder.close()

    def test_a_transient_lock_while_switching_to_wal_is_retried(self):
        # yeni depoyu aynı anda açan iki süreçten biri WAL'a geçerken bekleyicisiz "database is locked" alabilir
        real_connect = sqlite3.connect

        class Flaky:
            def __init__(self, con, fails):
                self.con, self.fails = con, fails

            def execute(self, sql, *a):
                if "journal_mode=WAL" in sql and self.fails:
                    self.fails -= 1
                    raise sqlite3.OperationalError("database is locked")
                return self.con.execute(sql, *a)

            def __getattr__(self, name):
                return getattr(self.con, name)

        def connect(fails):
            return lambda *a, **k: Flaky(real_connect(*a, **k), fails)

        with self.cap(5.0), mock.patch.object(ucli_cost.sqlite3, "connect", connect(3)):
            ucli_cost.reserve("s", now=NOW, base=self.base)
        self.assertIn("s", ucli_cost.reserved_shares(self.base, NOW))
        with mock.patch.object(ucli_cost, "RESERVE_BUSY_S", 0.2), \
                mock.patch.object(ucli_cost.sqlite3, "connect", connect(10 ** 6)):
            self.refused_store()        # kalıcı kilit: süre dolunca ret

    def test_a_finished_setup_is_not_rewritten(self):
        # yeni depoyu aynı anda açan süreçler sürümü 0 görüp kurulum kilidi için sıraya girer; kilidi alan sonraki kurucu
        # kurulmuş depoya yeniden yazarsa her biri fsync'li bir COMMIT yapar ve sondakiler bekleme süresini aşar
        # (Rust `a_finished_setup_is_not_rewritten`)
        observer = ucli_cost._connect_shares(self.db, create=True)
        late = ucli_cost._connect_shares(self.db, create=False)
        try:
            before = observer.execute("PRAGMA data_version").fetchone()[0]
            ucli_cost._install_schema(late)
            self.assertEqual(observer.execute("PRAGMA data_version").fetchone()[0], before)
            self.assertFalse(late.in_transaction)
            late.execute("PRAGMA user_version = 7")
            with self.assertRaisesRegex(ucli_cost._ShareStoreError, "bilinmeyen şema sürümü 7"):
                ucli_cost._install_schema(late)
            self.assertFalse(late.in_transaction)
        finally:
            observer.close()
            late.close()

    def test_cap_off_ignores_a_broken_store(self):
        os.mkdir(self.db)
        with self.cap(0.0):
            ucli_cost.reserve("a", now=NOW, base=self.base)
        ucli_cost.release("a")


if __name__ == "__main__":
    unittest.main()
