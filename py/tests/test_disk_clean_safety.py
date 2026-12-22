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
        real_paths = dc._process_paths if hasattr(dc, "_process_paths") else None
        ps = [mock.patch.dict(os.environ, HOME=self.home), mock.patch.object(dc, "LOG", os.path.join(self.d, "log.jsonl"))]
        if self.AGE_BY_MTIME and hasattr(dc, "_stamp"):
            ps.append(mock.patch.object(dc, "_stamp", lambda st: st.st_mtime))
        if real_paths:
            ps.append(mock.patch.object(dc, "_process_paths", lambda proc=self.proc: real_paths(self.proc)))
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


if __name__ == "__main__":
    unittest.main()
