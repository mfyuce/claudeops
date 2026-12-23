"""disk_clean silme sınırları: korunmuş zaman damgalı yeni dosya (B7), korunan yollar ve çalışan ikili (B8), kapalı/bilinmeyen ayar (B9).
Tüm kökler geçici dizinde; süreç taraması sahte `/proc` ile."""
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


def _put(path, age_days=100.0):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(b"x" * 100)
    t = time.time() - age_days * DAY
    os.utime(path, (t, t))
    return path


class Base(unittest.TestCase):
    AGE_BY_MTIME = True          # ctime elle eskitilemez: yaş bu testlerin konusu değilse mtime'a indirgenir

    def setUp(self):
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        self.d = os.path.realpath(td.name)
        self.home = os.path.join(self.d, "home")
        self.tmp = os.path.join(self.d, "tmp")
        self.proc = os.path.join(self.d, "proc")
        for d in (self.home, self.tmp, self.proc):
            os.makedirs(d)
        real_paths = dc._held_paths
        ps = [mock.patch.dict(os.environ, HOME=self.home), mock.patch.object(dc, "LOG", os.path.join(self.d, "log.jsonl")),
              mock.patch.object(dc, "_held_paths", lambda proc=None: real_paths(self.proc)),
              mock.patch.object(dc, "live_session_ids", lambda *a, **k: set())]
        if self.AGE_BY_MTIME:
            ps.append(mock.patch.object(dc, "_stamp", lambda st: st.st_mtime))
        for name in ("_remove", "_remove_file"):
            ps.append(mock.patch.object(dc, name, self._inside(getattr(dc, name))))
        for p in ps:
            p.start()
            self.addCleanup(p.stop)

    def _inside(self, fn):
        def f(path):
            assert os.path.realpath(path).startswith(self.d + os.sep), path
            return fn(path)
        return f

    def process(self, pid, **links):
        p = os.path.join(self.proc, str(pid))
        os.makedirs(os.path.join(p, "fd"))
        for name, target in links.items():
            os.symlink(target, os.path.join(p, name))

    def run_dc(self, **kw):
        cfg = dict(periodic.DEFAULT_DISK_CLEAN, cargo_roots=["~/.cargo-target*", "~/work"], docker="off")
        cfg.update(kw)
        return dc.run(cfg, True, tmp_root=self.tmp, compilers=lambda: False)

    def scratch(self, sess="s"):
        return os.path.join(self.tmp, f"claude-{os.getuid()}", "p", sess)

    def target(self, rel="work/a", age=100.0):
        _put(os.path.join(self.home, rel, "Cargo.toml"))
        return _put(os.path.join(self.home, rel, "target", "release", "app"), age)

    def sweepable(self):
        """Eski iki birimi olan, kendisi taze bir hedef dizini."""
        t = os.path.join(self.home, ".cargo-target")
        _put(os.path.join(t, "release", "taze"), 0)
        out = []
        for u in ("app-111", "lib-222"):
            _put(os.path.join(t, "release", ".fingerprint", u, "invoked.timestamp"))
            out.append(_put(os.path.join(t, "release", "deps", u)))
        return out


class PreservedTimestampTest(Base):
    AGE_BY_MTIME = False

    def test_new_file_with_old_mtime_is_not_old(self):
        """`cp -p`, `tar x`, `rsync -a`, `git clone --local` eski mtime'ı korur; dosya bugün geldi."""
        a = _put(os.path.join(self.scratch(), "scratchpad", "arsivden.txt"))
        b = self.target()
        r = self.run_dc()
        self.assertTrue(os.path.exists(a))
        self.assertTrue(os.path.exists(b))
        self.assertEqual((r["candidates"], r["removed"]), (0, 0))

    def test_really_old_files_are_still_removed(self):
        a = _put(os.path.join(self.scratch(), "scratchpad", "eski.txt"), 0)
        cfg = dict(periodic.DEFAULT_DISK_CLEAN, cargo="off", cargo_sweep="off")
        r = dc.run(cfg, True, now=time.time() + 4 * DAY, tmp_root=self.tmp, compilers=lambda: False)
        self.assertEqual(r["removed"], 1)
        self.assertFalse(os.path.exists(a))


class ProtectedTest(Base):
    def test_protected_names_and_cache_are_kept(self):
        kept = [self.target("work/ulaksec/x"), self.target("work/huggingface"), self.target(".cache/huggingface/hub"), self.target(".cache/z")]
        gone = self.target("work/baska")
        self.run_dc(cargo_roots=["~/work", "~/.cache/huggingface", "~/.cache"])
        self.assertEqual([os.path.exists(p) for p in kept], [True] * 4)
        self.assertFalse(os.path.exists(gone))

    def test_protected_through_symlinked_parent(self):
        f = self.target("work/ulaksec/x")
        os.symlink(os.path.join(self.home, "work", "ulaksec"), os.path.join(self.home, "kisa"))
        self.run_dc(cargo_roots=["~/kisa/x"])
        self.assertTrue(os.path.exists(f))

    def test_protected_scratch_and_sweep(self):
        a = _put(os.path.join(self.tmp, f"claude-{os.getuid()}", "p", "huggingface", "a"))
        t = os.path.join(self.home, "work", "ulaksec", "target", "release")
        _put(os.path.join(self.home, "work", "ulaksec", "Cargo.toml"))
        _put(os.path.join(t, "taze"), 0)
        _put(os.path.join(t, ".fingerprint", "app-111", "invoked.timestamp"))
        b = _put(os.path.join(t, "deps", "app-111"))
        self.run_dc(cargo_sweep="on")
        self.assertTrue(os.path.exists(a))
        self.assertTrue(os.path.exists(b))

    def test_remove_itself_refuses_protected(self):
        f = _put(os.path.join(self.home, "ulaksec", "a"))
        self.assertFalse(dc._remove(os.path.dirname(f))[0])
        self.assertFalse(dc._remove_file(f)[0])
        self.assertTrue(os.path.exists(f))


class BadThresholdTest(Base):
    BAD = (-1, "-3", 0, "0", float("nan"), "nan", float("inf"), "-inf", "uc", True, [3])

    def test_non_positive_or_non_finite_threshold_deletes_nothing_of_that_kind(self):
        a = _put(os.path.join(self.scratch(), "scratchpad", "taze.txt"), 0.01)
        c = os.path.join(self.scratch(), "scratchpad", "tgt")
        _put(os.path.join(c, "CACHEDIR.TAG"), 0.01)
        old = _put(os.path.join(self.scratch("eski"), "scratchpad", "x"))
        b = self.target(age=0.01)
        sweep = self.sweepable()
        for bad in self.BAD:
            r = self.run_dc(cargo_sweep="on", cargo_idle_days=bad, scratch_idle_days=bad, scratch_cargo_idle_days=bad)
            self.assertEqual([os.path.exists(p) for p in (a, c, old, b, *sweep)], [True] * 6, bad)
            self.assertEqual((r["removed"], r["candidates"]), (0, 0), bad)
            for key in ("cargo_idle_days", "scratch_idle_days", "scratch_cargo_idle_days"):
                self.assertTrue(any(key in n for n in r["notes"]), (bad, key))

    def test_other_kinds_still_run_and_empty_means_default(self):
        old = _put(os.path.join(self.scratch(), "scratchpad", "eski.txt"))
        b = self.target()
        r = self.run_dc(cargo_idle_days=-1, scratch_idle_days="")
        self.assertEqual((os.path.exists(old), os.path.exists(b), r["removed"]), (False, True, 1))


class RunningBinaryTest(Base):
    def test_target_holding_running_binary_is_kept(self):
        """Canlı servis ikilisi `~/.cargo-target/release` altından çalışır; 14 gün derleme yapılmazsa dizin siliniyordu."""
        live = _put(os.path.join(self.home, ".cargo-target", "release", "copsd"))
        idle = self.target()
        self.process(11, exe=live)
        r = self.run_dc()
        self.assertTrue(os.path.exists(live))
        self.assertFalse(os.path.exists(idle))
        self.assertEqual(r["removed"], 1)

    def test_replaced_binary_and_cwd_count_too(self):
        a, b = self.target("work/a"), self.target("work/b")
        self.process(11, exe=a + " (deleted)")
        self.process(12, cwd=os.path.dirname(b))
        self.run_dc()
        self.assertTrue(os.path.exists(a))
        self.assertTrue(os.path.exists(b))

    def test_scratch_with_running_binary_is_kept(self):
        f = _put(os.path.join(self.scratch(), "scratchpad", "bin", "sunucu"))
        self.process(11, exe=f, cwd="/")
        self.run_dc()
        self.assertTrue(os.path.exists(f))

    def test_sweep_skips_only_the_unit_in_use(self):
        used, idle = self.sweepable()
        self.process(11, exe=used)
        r = self.run_dc(cargo_sweep="on")
        self.assertTrue(os.path.exists(used))
        self.assertTrue(os.path.exists(os.path.join(self.home, ".cargo-target/release/.fingerprint/app-111")))
        self.assertFalse(os.path.exists(idle))
        self.assertEqual(r["removed"], 1)

    def test_sweep_keeps_unit_whose_binary_was_rebuilt(self):
        """Yeniden derlenen ikili exe/maps'te ` (deleted)` ekiyle görünür: birim yine kullanımda."""
        used, mapped = self.sweepable()
        self.process(11, exe=used + " (deleted)")
        with open(os.path.join(self.proc, "11", "maps"), "w") as f:
            f.write(f"7f01-7f02 r-xp 00000000 08:01 42                 {mapped} (deleted)\n")
        self.assertEqual(self.run_dc(cargo_sweep="on")["removed"], 0)
        self.assertTrue(os.path.exists(used))
        self.assertTrue(os.path.exists(mapped))

    def test_unreadable_proc_keeps_everything(self):
        kept = [self.target(), *self.sweepable(), _put(os.path.join(self.scratch(), "a"))]
        self.proc = os.path.join(self.d, "yok")
        self.run_dc(cargo_sweep="on")
        self.assertEqual([os.path.exists(p) for p in kept], [True] * 4)


class SwitchTest(Base):
    OFF = ("no", "hayir", "HAYIR", "hayır", "kapali", "kapalı", " off ", "none", "", None, False, 0, "yok", "of", ["on"])

    def world(self):
        return {"cargo": [self.target()], "scratch": [_put(os.path.join(self.scratch(), "a"))], "cargo_sweep": self.sweepable()}

    def test_off_words_and_unknown_values_delete_nothing(self):
        w = self.world()
        for key, files in w.items():
            for v in self.OFF:
                with self.subTest(key=key, v=v):
                    self.run_dc(**{**{"cargo": "off", "scratch": "off", "cargo_sweep": "off"}, key: v})
                    self.assertEqual([os.path.exists(p) for p in files], [True] * len(files))

    def test_on_words_still_delete(self):
        for v in ("on", " On ", "1", True, "evet"):
            for key, files in self.world().items():
                with self.subTest(key=key, v=v):
                    self.run_dc(**{**{"cargo": "off", "scratch": "off", "cargo_sweep": "off"}, key: v})
                    self.assertEqual([os.path.exists(p) for p in files], [False] * len(files))

    def test_mode_deletes_only_when_on(self):
        files = [p for v in self.world().values() for p in v]
        for m in ("dry ", "DRY", " dry", "kuru", "off", "hayir", "", None, False):
            with self.subTest(m=m):
                r = self.run_dc(mode=m, cargo_sweep="on")
                self.assertEqual([os.path.exists(p) for p in files], [True] * len(files))
                self.assertEqual((r["applied"], r["mode"], r["removed"]), (False, "dry", 0))

    def test_dry_per_kind_measures_without_deleting(self):
        for key, files in self.world().items():
            with self.subTest(key=key):
                r = self.run_dc(**{**{"cargo": "off", "scratch": "off", "cargo_sweep": "off"}, key: " Dry"})
                self.assertEqual([os.path.exists(p) for p in files], [True] * len(files))
                self.assertGreater(r["candidates"], 0)

    def test_unknown_value_is_reported(self):
        r = self.run_dc(scratch="hayr", mode="onn")
        self.assertTrue(any("scratch" in n and "hayr" in n for n in r["notes"]), r["notes"])
        self.assertTrue(any("mode" in n and "onn" in n for n in r["notes"]), r["notes"])
        self.assertEqual(self.run_dc()["notes"], [])

    def test_docker_runs_only_for_on(self):
        seen = []
        with mock.patch.object(dc, "docker_prune", side_effect=lambda do: seen.append(do) or {"kind": "docker", "ran": do, "why": "", "bytes": 0}):
            for v in ("off", "no", "belki", None, ""):
                self.run_dc(docker=v)
            self.assertEqual(seen, [])
            self.run_dc(docker="dry")
            self.run_dc(docker=" ON")
            self.run_dc(docker="on", mode="dry ")
        self.assertEqual(seen, [False, True, False])

    def test_unknown_enabled_does_not_delete(self):
        """`enabled` tanınmazsa zamanlayıcı işi açık sayar; silen iş bu durumda kuru koşar."""
        f = _put(os.path.join(self.scratch(), "a"))
        real = dc.run
        with mock.patch.object(dc, "run", lambda cfg, apply: real(cfg, apply, tmp_root=self.tmp, compilers=lambda: False)):
            cfg = dict(periodic.DEFAULT_DISK_CLEAN, cargo="off", cargo_sweep="off", enabled="kapat")
            r = periodic.run_disk_clean(cfg, True, {})
            self.assertTrue(os.path.exists(f))
            self.assertFalse(r["applied"])
            self.assertIn("enabled", r["msg"])
            for v in ("off", "on"):                             # elle koşu: kapalı iş de panelden çalıştırılabilir (değişmedi)
                f = _put(f)
                self.assertTrue(periodic.run_disk_clean(dict(cfg, enabled=v), True, {})["applied"])
                self.assertFalse(os.path.exists(f))


if __name__ == "__main__":
    unittest.main()
