"""disk_clean: yalnız eski + kendi uid'imizin + süreç tutmayan; kuru çalıştırma silmez; derleyici çalışırken cargo atlanır."""
import os
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from claudeops import disk_clean as dc  # noqa: E402
from claudeops import periodic  # noqa: E402

DAY = 86400


def _touch(path, age_days, data=b"x" * 100):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)
    t = time.time() - age_days * DAY
    os.utime(path, (t, t))


class Base(unittest.TestCase):
    def setUp(self):
        self.td = tempfile.TemporaryDirectory()
        self.addCleanup(self.td.cleanup)
        self.d = self.td.name
        self.real_held_paths, self.real_live = dc._held_paths, dc.live_session_ids
        self.refs, self.live = set(), set()                      # sahte: gerçek süreç/oturumlara bakılmaz
        for name, v in (("LOG", os.path.join(self.d, "disk_cleanup.jsonl")), ("_stamp", lambda st: st.st_mtime),    # ctime elle eskitilemez
                        ("_held_paths", lambda proc="/proc": self.refs), ("live_session_ids", lambda *a, **k: self.live)):
            p = mock.patch.object(dc, name, v)
            p.start(); self.addCleanup(p.stop)

    def cfg(self, **kw):
        c = dict(periodic.DEFAULT_DISK_CLEAN)
        c.update({"cargo_roots": [os.path.join(self.d, "proj")], "docker": "off"}, **kw)
        return c

    def run_dc(self, apply=True, running=False, **kw):
        return dc.run(self.cfg(**kw), apply, tmp_root=os.path.join(self.d, "tmp"), compilers=lambda: running)


class Cargo(Base):
    def test_old_target_removed_recent_kept(self):
        _touch(f"{self.d}/proj/old/Cargo.toml", 100)
        _touch(f"{self.d}/proj/old/target/debug/a.o", 30)
        _touch(f"{self.d}/proj/new/Cargo.toml", 100)
        _touch(f"{self.d}/proj/new/target/debug/a.o", 30)
        _touch(f"{self.d}/proj/new/target/debug/b.o", 1)        # yakın zamanda derlenmiş
        r = self.run_dc()
        self.assertFalse(os.path.exists(f"{self.d}/proj/old/target"))
        self.assertTrue(os.path.exists(f"{self.d}/proj/new/target/debug/b.o"))
        self.assertTrue(os.path.exists(f"{self.d}/proj/old/Cargo.toml"))     # kaynak dokunulmaz
        self.assertEqual(r["removed"], 1)
        self.assertGreater(r["freed_bytes"], 0)

    def test_dry_run_deletes_nothing_but_logs(self):
        _touch(f"{self.d}/proj/o/Cargo.toml", 100)
        _touch(f"{self.d}/proj/o/target/a", 30)
        r = self.run_dc(apply=True, mode="dry")
        self.assertTrue(os.path.exists(f"{self.d}/proj/o/target/a"))
        self.assertEqual((r["applied"], r["candidates"], r["removed"]), (False, 1, 0))
        self.assertIn("o/target", open(dc.LOG).read())
        r2 = self.run_dc(apply=False)
        self.assertEqual(r2["removed"], 0)

    def test_compiler_running_skips_cargo(self):
        _touch(f"{self.d}/proj/o/Cargo.toml", 100)
        _touch(f"{self.d}/proj/o/target/a", 30)
        r = self.run_dc(running=True)
        self.assertTrue(os.path.exists(f"{self.d}/proj/o/target/a"))
        self.assertTrue(any("cargo/rustc" in n for n in r["notes"]))

    def test_non_cargo_target_dir_untouched(self):
        _touch(f"{self.d}/proj/web/target/a", 100)               # Cargo.toml/CACHEDIR.TAG yok
        self.run_dc()
        self.assertTrue(os.path.exists(f"{self.d}/proj/web/target/a"))

    def test_cargo_target_home_glob(self):
        _touch(f"{self.d}/.cargo-target-x/release/a", 40)
        _touch(f"{self.d}/.cargo-target-y/release/a", 2)
        r = self.run_dc(cargo_roots=[f"{self.d}/.cargo-target*"])
        self.assertFalse(os.path.exists(f"{self.d}/.cargo-target-x"))
        self.assertTrue(os.path.exists(f"{self.d}/.cargo-target-y"))
        self.assertEqual(r["removed"], 1)

    def test_symlink_not_followed(self):
        _touch(f"{self.d}/real/Cargo.toml", 100)
        _touch(f"{self.d}/real/target/a", 100)
        os.makedirs(f"{self.d}/proj")
        os.symlink(f"{self.d}/real", f"{self.d}/proj/link")
        self.run_dc()
        self.assertTrue(os.path.exists(f"{self.d}/real/target/a"))

    def test_foreign_uid_files_block(self):
        _touch(f"{self.d}/proj/o/Cargo.toml", 100)
        _touch(f"{self.d}/proj/o/target/a", 100)
        with mock.patch.object(dc, "uid", return_value=os.getuid() + 1):
            c = dc.cargo_candidates([f"{self.d}/proj"], 14, time.time())
        self.assertEqual([x["eligible"] for x in c], [False])


class Scratch(Base):
    def root(self):
        return f"{self.d}/tmp/claude-{os.getuid()}"

    def test_old_session_removed_new_and_held_kept(self):
        _touch(f"{self.root()}/p/old/scratchpad/a", 10)
        _touch(f"{self.root()}/p/new/scratchpad/a", 1)
        _touch(f"{self.root()}/p/held/scratchpad/a", 10)
        real = dc._held_by_process
        with mock.patch.object(dc, "_held_by_process", lambda p, proc="/proc": p.endswith("held")):
            r = self.run_dc(cargo="off")
        self.assertFalse(os.path.exists(f"{self.root()}/p/old"))
        self.assertTrue(os.path.exists(f"{self.root()}/p/new"))
        self.assertTrue(os.path.exists(f"{self.root()}/p/held"))
        self.assertEqual(r["removed"], 1)
        self.assertTrue(callable(real))

    def test_process_cwd_inside_is_held(self):
        _touch(f"{self.root()}/p/s/a", 10)
        proc = f"{self.d}/proc"                                   # sahte /proc: gerçek süreç taranmaz
        os.makedirs(f"{proc}/11/fd")
        os.symlink(f"{self.root()}/p/s", f"{proc}/11/cwd")
        with mock.patch.object(dc, "_held_paths", lambda proc_=None: self.real_held_paths(proc)):
            self.assertTrue(dc._held_by_process(f"{self.root()}/p/s"))
            os.unlink(f"{proc}/11/cwd")
            self.assertFalse(dc._held_by_process(f"{self.root()}/p/s"))

    SID = "0a1b2c3d-1111-2222-3333-444455556666"

    def test_live_session_dir_kept(self):
        dead = "ffffffff-1111-2222-3333-444455556666"
        for s in (self.SID, dead, "320543550427"):
            _touch(f"{self.root()}/p/{s}/scratchpad/a", 10)
        self.live = {self.SID}
        r = self.run_dc(cargo="off")
        self.assertTrue(os.path.exists(f"{self.root()}/p/{self.SID}"))
        self.assertTrue(os.path.exists(f"{self.root()}/p/320543550427"))     # sahibi bilinmiyor, canlı claude var
        self.assertFalse(os.path.exists(f"{self.root()}/p/{dead}"))
        self.assertEqual(r["removed"], 1)

    def test_scratch_tag_matches_claude_code(self):
        self.assertEqual(dc.scratch_tag("4d5b73d3-3e3f-41f4-87ad-31938dfeb17f"), "320543550427")      # gerçek transkriptten
        self.assertEqual(dc.scratch_tag("e30315c5-a525-49ba-967f-41e53ec8c200"), "203868028761")

    def _tags(self, *sids, age=10):
        """`s/<12 hane>` dizinleri + sahte HOME'da transkriptleri; dizin yollarını döndürür."""
        p = mock.patch.dict(os.environ, HOME=f"{self.d}/home")
        p.start(); self.addCleanup(p.stop)
        out = []
        for sid in sids:
            _touch(f"{self.d}/home/.claude/projects/-p/{sid}.jsonl", age)
            out.append(f"{self.root()}/s/{dc.scratch_tag(sid)}")
            _touch(f"{out[-1]}/scratchpad/a", age)
        return out

    DEAD = "ffffffff-1111-2222-3333-444455556666"

    def test_tag_dir_removed_only_for_known_dead_session(self):
        live, dead = self._tags(self.SID, self.DEAD)
        _touch(f"{self.root()}/s/000000000001/scratchpad/a", 10)      # transkripti yok
        other = f"{self.root()}/p/{os.path.basename(dead)}"           # `s/` dışında aynı ad
        _touch(f"{other}/a", 10)
        self.live = {self.SID}
        r = self.run_dc(cargo="off")
        self.assertEqual([os.path.exists(x) for x in (live, dead, f"{self.root()}/s/000000000001", other)], [True, False, True, True])
        self.assertEqual(r["removed"], 1)

    def test_tag_dir_recent_held_or_uncertain_kept(self):
        dead, = self._tags(self.DEAD, age=1)
        self.live = {self.SID}
        self.assertEqual(self.run_dc(cargo="off")["removed"], 0)       # yeni
        _touch(f"{dead}/scratchpad/a", 10)
        self.refs = {os.path.realpath(f"{dead}/scratchpad/a")}
        self.assertEqual(self.run_dc(cargo="off")["removed"], 0)       # süreç tutuyor
        self.refs, self.live = set(), None
        self.assertEqual(self.run_dc(cargo="off")["removed"], 0)       # oturumlar belirsiz
        self.assertTrue(os.path.exists(dead))

    def test_tag_dir_of_session_resumed_after_scan_kept(self):
        dead, = self._tags(self.DEAD)
        with mock.patch.object(dc, "live_session_ids", side_effect=[{self.SID}, {self.SID, self.DEAD}]):
            r = self.run_dc(cargo="off")
        self.assertEqual(r["removed"], 0)
        self.assertTrue(os.path.exists(dead))
        self.assertTrue(any("canlı claude" in n for n in r["notes"]))

    def test_unknown_sessions_delete_nothing(self):
        _touch(f"{self.root()}/p/{self.SID}/scratchpad/a", 10)
        self.live = None
        self.assertEqual(self.run_dc(cargo="off")["removed"], 0)
        self.assertTrue(os.path.exists(f"{self.root()}/p/{self.SID}"))

    def test_session_resumed_after_scan_kept(self):
        _touch(f"{self.root()}/p/{self.SID}/scratchpad/a", 10)
        with mock.patch.object(dc, "live_session_ids", side_effect=[set(), {self.SID}]):
            r = self.run_dc(cargo="off")
        self.assertEqual((r["removed"], r["candidates"]), (0, 0))
        self.assertTrue(os.path.exists(f"{self.root()}/p/{self.SID}"))
        self.assertTrue(any("canlı claude" in n for n in r["notes"]))


class LiveSessions(Base):
    def ids(self, sessions, files=()):
        d = f"{self.d}/sessions"
        os.makedirs(d, exist_ok=True)
        os.makedirs(f"{self.d}/proc/7", exist_ok=True)
        for n, text in files:
            with open(f"{d}/{n}", "w") as f:
                f.write(text)
        kw = {"side_effect": sessions} if isinstance(sessions, Exception) else {"return_value": sessions}
        with mock.patch("claudeops.discovery.find_sessions", **kw):
            return self.real_live(d, f"{self.d}/proc")

    def test_ids_from_scan_and_live_pid_files(self):
        s = [mock.Mock(cli="claude", sid="AA"), mock.Mock(cli="codex", sid=None)]
        got = self.ids(s, [("7.json", '{"pid": 7, "sessionId": "bb"}'), ("8.json", '{"pid": 8, "sessionId": "olu"}')])
        self.assertEqual(got, {"aa", "bb"})

    def test_uncertain_is_none(self):
        self.assertIsNone(self.ids(RuntimeError("x")))
        self.assertIsNone(self.ids([mock.Mock(cli="claude", sid=None)]))
        self.assertIsNone(self.ids([], [("7.json", '{"pid": 7')]))


class Held(Base):
    """Sahte /proc ağacı: yalnız tmp dizin."""

    def setUp(self):
        super().setUp()
        self.proc = f"{self.d}/proc"
        self.t = f"{self.d}/proj/o/target"
        _touch(f"{self.d}/proj/o/Cargo.toml", 100)
        _touch(f"{self.t}/release/x", 30)
        os.makedirs(f"{self.proc}/11/fd")
        self.put("maps", "")
        self.put("comm", "x\n")
        q = mock.patch.object(dc, "_held_paths", lambda proc=None: self.real_held_paths(self.proc))
        q.start(); self.addCleanup(q.stop)

    def put(self, name, text):
        with open(f"{self.proc}/11/{name}", "w") as f:
            f.write(text)

    def test_exe_only(self):
        self.assertFalse(dc._held_by_process(self.t))
        os.symlink(f"{self.t}/release/x", f"{self.proc}/11/exe")
        self.assertTrue(dc._held_by_process(self.t))
        self.assertFalse(dc._held_by_process(f"{self.d}/proj/o/targ"))
        self.assertEqual([c["eligible"] for c in dc.cargo_candidates([f"{self.d}/proj"], 14, time.time())], [False])
        self.assertEqual(self.run_dc()["removed"], 0)
        self.assertTrue(os.path.exists(f"{self.t}/release/x"))

    def test_mmap_only(self):
        self.put("maps", "7f00-7f01 rw-p 00000000 00:00 0 \n"
                         f"7f01-7f02 r-xp 00000000 08:01 42                 {self.t}/release/x\n")
        self.assertTrue(dc._held_by_process(self.t))

    def test_unreadable_process_is_held_except_known_agents(self):
        real = os.listdir

        def deny(p):
            if str(p).endswith("/11/fd"):
                raise PermissionError(13, "x")
            return real(p)
        with mock.patch.object(dc.os, "listdir", deny):
            self.assertTrue(dc._held_by_process(self.t))
            self.put("comm", "ssh-agent\n")
            self.assertFalse(dc._held_by_process(self.t))

    def test_process_or_compiler_started_after_scan(self):
        with mock.patch.object(dc, "_held_by_process", side_effect=[False, True]):
            self.assertEqual(self.run_dc()["removed"], 0)
        seq = iter([False])
        r = dc.run(self.cfg(cargo_sweep="off"), True, tmp_root=f"{self.d}/tmp", compilers=lambda: next(seq, True))
        self.assertEqual(r["removed"], 0)
        self.assertTrue(os.path.exists(f"{self.t}/release/x"))


class Docker(Base):
    def test_off_by_default_and_on_parses(self):
        self.assertEqual(periodic.DEFAULT_DISK_CLEAN["docker"], "off")
        out = mock.Mock(returncode=0, stdout="Deleted build cache objects:\nTotal reclaimed space: 14.8GB\n", stderr="")
        with mock.patch("shutil.which", return_value="/usr/bin/docker"):
            r = dc.docker_prune(True, runner=lambda *a, **k: out)
        self.assertTrue(r["ran"])
        self.assertAlmostEqual(r["bytes"], 14.8e9, delta=1e6)
        with mock.patch("shutil.which", return_value="/usr/bin/docker"):
            self.assertFalse(dc.docker_prune(False)["ran"])


class Periodic(unittest.TestCase):
    def test_registered_and_validated(self):
        self.assertIn("disk_clean", periodic.JOBS)
        with self.assertRaises(ValueError):
            periodic._validate({"mode": "bogus"})
        periodic._validate({"mode": "dry", "cargo_idle_days": 7})

    def test_hot_disk_raises_frequency(self):
        cfg = dict(periodic.DEFAULT_DISK_CLEAN)
        now = periodic.datetime.datetime.now()
        st = {"last_start": (now - periodic.datetime.timedelta(minutes=90)).timestamp()}
        full = mock.Mock(total=100, used=95, free=5)
        ok = mock.Mock(total=100, used=50, free=50)
        with mock.patch("shutil.disk_usage", return_value=full):
            self.assertTrue(periodic.is_due(cfg, st, now))
        with mock.patch("shutil.disk_usage", return_value=ok):
            self.assertFalse(periodic.is_due(cfg, st, now))

    def test_percent_counts_reserved_blocks_like_df(self):
        """ext4'te ayrılmış bloklar `free`ye girmez: used/total %88 derken kullanıcıya kalan yer `df`te %93 dolu görünür."""
        u = mock.Mock(total=1000, used=880, free=66)                # 54 ayrılmış; 880/946 = %93.02
        cfg = dict(periodic.DEFAULT_DISK_CLEAN, hot_pct=90)
        now = periodic.datetime.datetime.now()
        st = {"last_start": (now - periodic.datetime.timedelta(minutes=90)).timestamp()}
        with mock.patch("shutil.disk_usage", return_value=u):
            self.assertEqual(dc.disk_pct(), 93)
            self.assertEqual(periodic.disk_summary()["pct"], 93)
            self.assertTrue(periodic.is_due(cfg, st, now))
        with mock.patch("shutil.disk_usage", return_value=mock.Mock(total=0, used=0, free=0)):
            self.assertEqual(dc.disk_pct(), 0)
            self.assertIsNone(periodic.disk_summary()["pct"])
            self.assertFalse(periodic.is_due(cfg, st, now))

    def test_summary_shape(self):
        s = periodic.disk_summary()
        self.assertIn("pct", s)
        self.assertIn("enabled", s)


if __name__ == "__main__":
    unittest.main()
