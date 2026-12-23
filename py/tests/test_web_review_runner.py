"""web_review çalıştırıcı testleri: sahte Popen / sahte ikili; gerçek süreç, ağ, agy, Evren YOK. Yollar geçici dizinde."""
import dataclasses
import json
import os
import subprocess
import sys
import shutil
import tempfile
import time
import unittest
from types import SimpleNamespace as NS
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from _no_real_review import NoRealReviewMixin  # noqa: E402
from claudeops import review as rv  # noqa: E402
from claudeops import steward as sw  # noqa: E402
from claudeops.commands import web_review as wr  # noqa: E402

EV = rv.ReviewTarget("evren", "glm/4.6", "glm-4.6")
AGY = rv.ReviewTarget("agy", "gemini-3-flash-high", "gemini-3-flash-high")
AGY2 = rv.ReviewTarget("agy", "claude-sonnet-4", "claude-sonnet-4")
SECRET = "sk-" + "A" * 40


class FakeProc:
    instances = []

    def __init__(self, argv, out="", err="", rc=0, hang=False, **kw):
        self.argv, self.kw, self.out, self.err, self.returncode_final, self.hang = argv, kw, out, err, rc, hang
        self.pid = 424242
        self.returncode = None
        self.calls = 0
        self.release = False
        FakeProc.instances.append(self)

    def communicate(self, timeout=None):
        self.calls += 1
        if self.hang and not self.release:
            if timeout is not None and self.calls == 1 and not hasattr(self, "_wait_cancel"):
                # cancel testi için: bekle, iptal gelirse bırak
                end = time.time() + 0.3
                while not self.release and time.time() < end:
                    time.sleep(0.01)
                if not self.release:
                    raise subprocess.TimeoutExpired(self.argv, timeout, output=self.out)
        self.returncode = self.returncode_final
        return self.out, self.err

    def wait(self, timeout=None):
        self.returncode = self.returncode_final
        return self.returncode

    def poll(self):
        return self.returncode


class Base(NoRealReviewMixin, unittest.TestCase):
    def setUp(self):
        super().setUp()      # NoRealReviewMixin.setUp: önceden hiç çağrılmıyordu (Base.setUp onu eziyordu)
        FakeProc.instances = []
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp, True)      # sızıntı: her koşuda ~45 /tmp dizini kalıyordu
        base = sw.paths_for("rev")
        r = os.path.join(self.tmp, "rev")
        os.makedirs(r)
        self.paths = dataclasses.replace(
            base, root=r, lock=os.path.join(r, ".lock"), reviews=os.path.join(r, "reviews"),
            review_pool=os.path.join(r, "review_pool.json"), review_history=os.path.join(r, "review_history.json"),
            findings=os.path.join(r, "findings.json"))
        self.cfg = NS(review_timeout_minutes=45)
        self.logdir = os.path.join(self.tmp, "log")
        os.makedirs(self.logdir)
        self.cwd = os.path.join(self.tmp, "proj")
        os.makedirs(self.cwd)
        # Başka test dosyasının joinlenmemiş iş thread'i `_REVIEW_LOCK`u (run_job :1197) hâlâ tutuyor olabilir (tam paket, yük):
        # anında assert 28 ERROR üretiyordu; thread bitince kilit kendiliğinden bırakılır, kısa süre bekle.
        deadline = time.time() + 15
        while wr._REVIEW_LOCK.locked() and time.time() < deadline:
            time.sleep(0.05)
        self.assertFalse(wr._REVIEW_LOCK.locked(), "başka testten sızan iş 15 sn sonra da kilidi bırakmadı")
        # Genel durum başka test dosyalarından sızmasın (tam takımda FakeProc.instances[0] IndexError'ı: run_job
        # `busy` dönüp Popen'a hiç varmıyordu): yuva/iş tabloları boş başlar, test sonunda geri konur.
        for name in ("_ACTIVE", "_JOBS", "_RUN_KW"):
            saved = dict(getattr(wr, name))
            getattr(wr, name).clear()
            self.addCleanup(lambda n=name, s=saved: (getattr(wr, n).clear(), getattr(wr, n).update(s)))
        from claudeops.providers import ucli_provider as up
        pe = mock.patch.object(up, "reasoning_effort_for", lambda model, level: None if model == "gemma-4-31b" else level)
        pe.start()
        self.addCleanup(pe.stop)
        # Bu testler dayanıklılığı (fsync) değil koşucunun mantığını sınar. Gerçek fsync, ağır disk yazımı altında (cargo
        # derlemesi, paralel test) saniyelerce takılır; bir koşu ~15 fsync yapar, `ev` iş thread'ini 10 sn bekleyip sessizce
        # dönünce kayıt `running` kalıyordu (test_no_findings_report_recovered_from_stream). fsync'in kendisi
        # test_atomic_json_fd_dirsync.py'de sınanır.
        pf = mock.patch("os.fsync", lambda fd: None)
        pf.start()
        self.addCleanup(pf.stop)

    def tearDown(self):
        if wr._REVIEW_LOCK.locked():
            wr._REVIEW_LOCK.release()

    def popen(self, **kw):
        def f(argv, **k):
            return FakeProc(argv, **kw, **k)
        return f

    def ev(self, target=EV, popen=None, **kw):
        args = dict(popen=popen or self.popen(out=json.dumps({"answer": "## R-1 | P2 | t | a.py:1\nbody"})),
                    ucli_bin="/fake/ucli", api_key="KEY123", endpoint_fn=lambda: "https://ev.example/v1",
                    supports_flag=lambda b, f: True)
        args.update(kw)
        res = wr.run_job(self.paths, self.cfg, "proj", self.cwd, target, **args)
        self.assertFalse(res.get("busy"), f"run_job meşgul döndü (sızan genel durum?): {res}")
        if res.get("thread"):
            res["thread"].join(10)
            self.assertFalse(res["thread"].is_alive(), "iş thread'i 10 sn içinde bitmedi (kayıt `running` kalır)")
        return res

    def pair(self, t):
        return rv.load_history(self.paths)["pairs"][rv.pair_key("proj", t)]


class TestEvren(Base):
    def test_argv_safe_and_key_in_env_only(self):
        res = self.ev()
        self.assertTrue(res["ok"])
        argv = FakeProc.instances[0].argv
        self.assertNotIn("--allow-edit", argv)
        self.assertNotIn("--allow-create", argv)
        self.assertNotIn("KEY123", " ".join(argv))
        self.assertIn("--max-io-mib", argv)
        self.assertEqual(argv[argv.index("--model") + 1], "glm/4.6")
        self.assertEqual(argv[argv.index("--api-key-env") + 1], "UCLI_API_KEY")
        self.assertEqual(argv[argv.index("--max-steps") + 1], "200")
        self.assertEqual(FakeProc.instances[0].kw["env"]["UCLI_API_KEY"], "KEY123")
        self.assertTrue(FakeProc.instances[0].kw["start_new_session"])
        self.assertEqual(self.pair(EV)["status"], "done")

    def test_no_io_flag_when_unsupported(self):
        self.ev(supports_flag=lambda b, f: False)
        self.assertNotIn("--max-io-mib", FakeProc.instances[0].argv)

    def test_claude_env_filtered(self):
        with mock.patch.dict(os.environ, {"CLAUDE_CODE_SESSION_ID": "x", "CLAUDECODE": "1", "KEEPME": "y"}):
            self.ev()
        env = FakeProc.instances[0].kw["env"]
        self.assertNotIn("CLAUDE_CODE_SESSION_ID", env)
        self.assertNotIn("CLAUDECODE", env)
        self.assertEqual(env["KEEPME"], "y")

    def test_redact_applied_and_answer_extracted(self):
        self.ev(popen=self.popen(out=json.dumps({"answer": f"token {SECRET} bitti"})))
        rec = self.pair(EV)
        text = open(rec["file"]).read()
        self.assertNotIn(SECRET, text)
        self.assertIn("bitti", text)
        self.assertNotIn('"answer"', text)

    def test_timeout_writes_partial(self):
        self.cfg.review_timeout_minutes = 1
        with mock.patch.object(wr, "KILL_GRACE_SECONDS", 0.01), mock.patch.object(wr.os, "killpg") as kp:
            self.ev(popen=self.popen(out="yarim cikti", hang=True))
        rec = self.pair(EV)
        self.assertEqual(rec["status"], "partial")
        self.assertIn("timeout", rec["error"])
        self.assertIn("yarim cikti", open(rec["file"]).read())
        self.assertTrue(kp.called)

    def _killed_popen(self, partial):
        """ucli taklidi: `--partial-file` verilmişse tur sınırında dosyayı yazar, sonra asılır (zaman aşımı + kill)."""
        def f(argv, **k):
            if "--partial-file" in argv and partial is not None:
                with open(argv[argv.index("--partial-file") + 1], "w") as fh:
                    json.dump(partial, fh)
            return FakeProc(argv, out="", hang=True, **k)
        return f

    def test_effort_always_sent_unless_model_rejects_it(self):
        self.ev()
        argv = FakeProc.instances[0].argv
        self.assertEqual(argv[argv.index("--effort") + 1], "medium")          # ayar varsayılanı
        FakeProc.instances.clear()
        self.ev(target=rv.ReviewTarget("evren", "glm-5.3", "glm-5-3", "high"))
        argv = FakeProc.instances[0].argv
        self.assertEqual(argv[argv.index("--effort") + 1], "high")            # model@effort hedefi
        FakeProc.instances.clear()
        self.ev(target=rv.ReviewTarget("evren", "gemma-4-31b", "gemma-4-31b"))
        self.assertNotIn("--effort", FakeProc.instances[0].argv)              # alanı reddeden model
        FakeProc.instances.clear()
        self.ev(supports_flag=lambda b, f: f != "--effort")
        self.assertNotIn("--effort", FakeProc.instances[0].argv)              # eski ikili

    def test_partial_file_flag_added_only_when_supported(self):
        self.ev()
        argv = FakeProc.instances[0].argv
        i = argv.index("--partial-file")
        self.assertTrue(argv[i + 1].endswith(".partial.json"))
        FakeProc.instances.clear()
        self.ev(supports_flag=lambda b, f: f != "--partial-file")
        self.assertNotIn("--partial-file", FakeProc.instances[0].argv)

    def test_partial_file_path_is_symlink_free(self):
        real = os.path.join(self.tmp, "real")
        os.makedirs(real)
        link = os.path.join(self.tmp, "alias")
        os.symlink(real, link)
        self.paths = dataclasses.replace(self.paths, reviews=os.path.join(link, "reviews"))   # kök takma adı
        self.ev()
        argv = FakeProc.instances[0].argv
        pf = argv[argv.index("--partial-file") + 1]
        self.assertEqual(pf, os.path.realpath(pf))
        self.assertNotIn("alias", pf)

    def test_killed_run_is_recovered_from_partial_file_masked(self):
        self.cfg.review_timeout_minutes = 1
        part = {"partial": True, "tool_rounds": 7, "tool_calls": 12, "written": False,
                "assistant_text": f"## R-1 | P2 | a.py:3 | Başlık\ngövde {SECRET} sonu"}
        with mock.patch.object(wr, "KILL_GRACE_SECONDS", 0.01), mock.patch.object(wr.os, "killpg"):
            self.ev(popen=self._killed_popen(part))
        rec = self.pair(EV)
        self.assertEqual(rec["status"], "partial")
        self.assertIn("timeout", rec["error"])
        text = open(rec["file"]).read()
        self.assertIn("## R-1 | P2", text)
        self.assertNotIn(SECRET, text)
        pf = rv.partial_path(rec["file"])
        self.assertNotIn(SECRET, open(pf).read())                    # kurtarılan ham dosya da maskelenir

    def test_partial_without_report_heading_is_not_a_report(self):
        self.cfg.review_timeout_minutes = 1
        with mock.patch.object(wr, "KILL_GRACE_SECONDS", 0.01), mock.patch.object(wr.os, "killpg"):
            self.ev(popen=self._killed_popen({"partial": True, "assistant_text": "dosyalara bakıyorum..."}))
        rec = self.pair(EV)
        self.assertEqual(rec["status"], "error")
        self.assertFalse(rec.get("file"))

    def test_partial_turn_in_error_json_is_recovered(self):
        out = json.dumps({"error": "Model response exceeds 1 MiB",
                          "partial_turn": {"assistant_text": "## R-1 | P3 | b.py:9 | Küçük\ngövde"}})
        self.ev(popen=self.popen(out=out, rc=1))
        rec = self.pair(EV)
        self.assertEqual(rec["status"], "partial")                   # kurtarılan kısmi tur rapor sayılır, hata iletisi kalır
        self.assertIn("exceeds 1 MiB", rec["error"])
        self.assertIn("## R-1 | P3", open(rec["file"]).read())

    def test_failed_run_keeps_error_log_masked_0600(self):
        out = json.dumps({"error": f"Model response exceeds 1 MiB token {SECRET}"})
        self.ev(popen=self.popen(out=out, err=f"stderr kuyruğu {SECRET}", rc=1))
        rec = self.pair(EV)
        self.assertEqual(rec["status"], "error")
        ef = rec["error_file"]
        self.assertEqual(ef, rv.error_path(os.path.splitext(ef[:-len(".error.txt")] + ".md")[0] + ".md"))
        body = open(ef).read()
        self.assertIn("exceeds 1 MiB", body)
        self.assertIn("stderr kuyruğu", body)
        self.assertNotIn(SECRET, body)
        self.assertEqual(os.stat(ef).st_mode & 0o777, 0o600)

    def test_successful_run_has_no_error_log(self):
        self.ev()
        self.assertFalse(self.pair(EV).get("error_file"))

    def test_nonzero_no_output_is_error(self):
        self.ev(popen=self.popen(out="", err="boom", rc=2))
        self.assertEqual(self.pair(EV)["status"], "error")

    def test_busy_lock(self):
        wr._REVIEW_LOCK.acquire()
        res = wr.run_job(self.paths, self.cfg, "proj", self.cwd, EV, popen=self.popen(), api_key="k")
        self.assertFalse(res["ok"])
        self.assertTrue(res["busy"])

    def test_missing_key_errors_and_releases_lock(self):
        with mock.patch.object(wr, "_api_key", return_value=""):
            res = self.ev(api_key=None)
        self.assertFalse(res["ok"])
        self.assertFalse(wr._REVIEW_LOCK.locked())
        self.assertEqual(self.pair(EV)["status"], "error")


class TestCancel(Base):
    def test_cancel_kills_own_group_and_marks_partial(self):
        started = {}

        def popen(argv, **k):
            p = FakeProc(argv, out="kismi", hang=True, **k)
            started["p"] = p
            return p
        with mock.patch.object(wr.os, "killpg") as kp, mock.patch.object(wr, "KILL_GRACE_SECONDS", 0.01):
            res = wr.run_job(self.paths, self.cfg, "proj", self.cwd, EV, popen=popen, ucli_bin="/f/ucli", api_key="k",
                             endpoint_fn=lambda: "e", supports_flag=lambda b, f: False)
            for _ in range(200):
                if "p" in started and wr._JOBS:
                    break
                time.sleep(0.01)
            time.sleep(0.05)
            self.assertTrue(wr.cancel_job("proj", EV))
            started["p"].release = True
            res["thread"].join(10)
        self.assertEqual(kp.call_args_list[0].args, (424242, wr.signal.SIGTERM))
        rec = self.pair(EV)
        self.assertEqual(rec["status"], "partial")
        self.assertEqual(rec["error"], "cancelled")
        self.assertFalse(wr.cancel_job("proj", EV))

    def test_cancel_before_process_exists_is_not_swallowed(self):
        job = wr._Job("proj|evren/x")
        with wr._JOBS_LOCK:
            wr._JOBS[job.key] = job
        try:
            self.assertTrue(wr.cancel_key(job.key))          # süreç yok ama iş kayıtlı: iptal işaretlenir
            self.assertTrue(job.cancelled)
        finally:
            with wr._JOBS_LOCK:
                wr._JOBS.pop(job.key, None)
        self.assertFalse(wr.cancel_key(job.key))

    def test_cancelled_before_spawn_kills_new_process(self):
        popen_calls = []

        def popen(argv, **k):
            p = FakeProc(argv, out="", **k)
            popen_calls.append(p)
            with wr._JOBS_LOCK:                              # iptal, Popen döndükten hemen ÖNCE gelmiş gibi
                for j in wr._JOBS.values():
                    j.cancelled = True
            return p
        with mock.patch.object(wr.os, "killpg") as kp:
            res = wr.run_job(self.paths, self.cfg, "proj", self.cwd, EV, popen=popen, ucli_bin="/f/ucli", api_key="k",
                             endpoint_fn=lambda: "e", supports_flag=lambda b, f: False)
            res["thread"].join(10)
        self.assertTrue(any(c.args[1] == wr.signal.SIGTERM for c in kp.call_args_list))
        self.assertEqual(self.pair(EV)["error"], "cancelled")


class TestForbiddenMasks(unittest.TestCase):
    def setUp(self):
        self.top = os.path.realpath(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.top, True)
        self.cwd = os.path.join(self.top, "proj")
        self.home = os.path.join(self.cwd, "tokens", "agy_home")                               # kafes HOME'u eşleşen dizinde
        os.makedirs(self.home)
        for rel in ("ok.py", ".env.local", "sub/CLAUDE.md", "sub/settings.local.json", "sub/Settings.json", "my-credentials/a/x.pem",
                    "my-credentials/plain", ".git/refs/heads/token-x", "tokens/api_token", "../out/secret", "../out/.env",
                    "../out/plain", "tokens/agy_home/oauth-token"):
            self.put(rel)
        os.symlink("../out/secret", os.path.join(self.cwd, "key.pem"))                         # bağ adı uyuyor
        os.symlink("../out/.env", os.path.join(self.cwd, "conf"))                              # hedef adı uyuyor
        os.symlink("../out/plain", os.path.join(self.cwd, "zararsiz"))
        os.symlink("yok", os.path.join(self.cwd, "kopuk.pem"))
        os.symlink(self.cwd, os.path.join(self.cwd, "self-token"))                             # cwd'nin kendisi maskelenmez

    def put(self, rel):
        fp = os.path.normpath(os.path.join(self.cwd, rel))
        os.makedirs(os.path.dirname(fp), exist_ok=True)
        with open(fp, "w") as f:
            f.write("GIZLI " + rel + "\n")

    def test_same_names_as_forbidden_paths(self):
        for n in ("CLAUDE.md", ".env", ".envrc", "a_token_b", "x.pem", "settings.json", "aws-credentials"):
            self.assertTrue(rv.is_forbidden_name(n), n)
        for n in ("claude.md", "x.env", "x.pem.txt", "my_settings.json", "main.py"):
            self.assertFalse(rv.is_forbidden_name(n), n)

    def test_mounts(self):
        files, dirs = wr.forbidden_mounts(self.cwd, (self.home,))
        j = lambda *r: os.path.join(self.top, *r)                                              # noqa: E731
        self.assertEqual(files, sorted([j("proj", ".env.local"), j("proj", "sub", "CLAUDE.md"), j("proj", "sub", "settings.local.json"),
                                        j("proj", "tokens", "api_token"), j("out", "secret"), j("out", ".env")]))
        self.assertEqual(dirs, [j("proj", "my-credentials")])

    def test_real_bwrap_hides_contents(self):
        bw = shutil.which("bwrap")
        if not bw or subprocess.run([bw, "--ro-bind", "/", "/", "--unshare-pid", "--", "true"], capture_output=True).returncode:
            self.skipTest("bwrap yok ya da ad alanı kapalı")
        # sahte agy: ilk argümanı (--dangerously-skip-permissions) yok sayan betik
        fake = os.path.join(self.top, "agy")
        with open(fake, "w") as f:
            f.write("#!/bin/sh\ngrep -rhs GIZLI . ; head key.pem conf zararsiz sub/CLAUDE.md; ls my-credentials\n"
                    "touch my-credentials/n && echo YAZILDI\n")
        os.chmod(fake, 0o755)
        argv = wr.mask_jail(wr.bwrap_jail([fake], self.home, bw), self.home, self.cwd)
        r = subprocess.run(argv, cwd=self.cwd, capture_output=True, text=True)
        self.assertEqual(sorted(set(x for x in r.stdout.splitlines() if x.startswith("GIZLI") or x == "YAZILDI")),
                         sorted("GIZLI " + x for x in ("ok.py", "sub/Settings.json", ".git/refs/heads/token-x", "../out/plain",
                                                       "tokens/agy_home/oauth-token")), r.stderr)


class TestAgy(Base):
    def setUp(self):
        super().setUp()
        self.fake_home = tempfile.mkdtemp()                                  # gerçek ~/.gemini'ye dokunulmaz
        self.addCleanup(shutil.rmtree, self.fake_home, True)
        real = os.path.join(self.fake_home, ".gemini", "antigravity-cli")
        os.makedirs(real)
        open(os.path.join(real, "antigravity-oauth-token"), "w").write("TOKEN-X")
        p = mock.patch.dict(os.environ, {"HOME": self.fake_home})
        p.start()
        self.addCleanup(p.stop)
        w = mock.patch.object(wr.shutil, "which", return_value=None)        # ana makinenin bwrap'ine bağımlı olma
        w.start()
        self.addCleanup(w.stop)

    def test_isolated_home_with_readonly_allow_list(self):
        self.agy()
        env = FakeProc.instances[0].kw["env"]
        home = env["HOME"]
        self.assertTrue(home.endswith("agy_home"))
        self.assertNotEqual(home, self.fake_home)
        cfgdir = os.path.join(home, ".gemini", "antigravity-cli")
        st = json.load(open(os.path.join(cfgdir, "settings.json")))
        self.assertEqual(st["permissions"]["allow"], ["command(ls)", "command(grep)", "command(head)", "command(tail)", "command(wc)"])
        self.assertFalse(st["allowNonWorkspaceAccess"])
        self.assertEqual(st["trustedWorkspaces"], [self.cwd])
        self.assertEqual(open(os.path.join(cfgdir, "antigravity-oauth-token")).read(), "TOKEN-X")
        self.assertEqual(os.stat(os.path.join(cfgdir, "antigravity-oauth-token")).st_mode & 0o777, 0o600)
        for banned in ("rg", "git", "find", "cat", "sed", "sh", "rm"):
            self.assertNotIn(f"command({banned})", st["permissions"]["allow"])

    def test_bwrap_jail_wraps_argv_when_available(self):
        with mock.patch.object(wr.shutil, "which", return_value="/usr/bin/bwrap"):
            self.agy()
        a = FakeProc.instances[0].argv
        home = FakeProc.instances[0].kw["env"]["HOME"]
        self.assertEqual(a[0], "/usr/bin/bwrap")
        self.assertEqual(a[1:4], ["--ro-bind", "/", "/"])
        self.assertEqual(a[a.index("--bind") + 1:a.index("--bind") + 3], [home, home])        # yalnız izole HOME yazılabilir
        for f in ("--unshare-pid", "--new-session", "--die-with-parent"):
            self.assertIn(f, a)
        i = a.index("--")
        self.assertEqual(a[i + 1:i + 3], ["/fake/agy", "--dangerously-skip-permissions"])
        self.assertEqual(a.count("--bind"), 1)                                                 # proje/ev dizini bağlanmaz
        self.assertEqual(a[-2:], ["--mode", "plan"])

    def test_no_bwrap_or_jail_off_falls_back_to_allow_list(self):
        with mock.patch.object(wr.shutil, "which", return_value=None):
            self.agy()
        a = FakeProc.instances[0].argv
        self.assertEqual(a[0], "/fake/agy")
        self.assertNotIn("--dangerously-skip-permissions", a)
        FakeProc.instances = []
        self.cfg.review_agy_jail = False
        with mock.patch.object(wr.shutil, "which", return_value="/usr/bin/bwrap"):
            self.agy()
        self.assertNotIn("--dangerously-skip-permissions", FakeProc.instances[0].argv)
        FakeProc.instances = []
        self.cfg.review_agy_jail = True
        self.cfg.review_agy_allow = "off"                                                       # izolasyon kapalı = kafes de yok
        with mock.patch.object(wr.shutil, "which", return_value="/usr/bin/bwrap"):
            self.agy()
        self.assertNotIn("--dangerously-skip-permissions", FakeProc.instances[0].argv)

    def test_jail_masks_forbidden_paths_and_missing_jail_is_visible(self):
        env = os.path.join(os.path.realpath(self.cwd), ".env")
        open(env, "w").write("x")
        with mock.patch.object(wr.shutil, "which", return_value="/usr/bin/bwrap"), mock.patch.object(wr.sw, "log_event") as le:
            self.agy()
        a = FakeProc.instances[0].argv
        i = a.index(env)
        self.assertEqual(a[i - 2:i], ["--ro-bind", "/dev/null"])
        self.assertTrue(a.index("--bind") < i < a.index("--"))
        self.assertNotIn("review_agy_unmasked", [c.args[0] for c in le.call_args_list])
        FakeProc.instances = []
        with mock.patch.object(wr.sw, "log_event") as le:                                       # bwrap yok
            self.agy()
        self.assertNotIn(env, FakeProc.instances[0].argv)
        self.assertIn("review_agy_unmasked", [c.args[0] for c in le.call_args_list])

    def test_too_many_forbidden_paths_fails_closed(self):
        for n in ("a.pem", "b.pem"):
            open(os.path.join(self.cwd, n), "w").close()
        with mock.patch.object(wr.shutil, "which", return_value="/usr/bin/bwrap"), mock.patch.object(wr, "MASK_MAX", 1):
            self.agy()
        self.assertEqual(FakeProc.instances, [])
        self.assertEqual(self.pair(AGY)["status"], "error")

    def test_agy_model_quota_blocks_only_that_model_until_reset(self):
        err = ('AGY_ERROR: {"short_error":"RESOURCE_EXHAUSTED (code 429): Individual quota reached. Resets in 107h30m1s."}')
        log = os.path.join(self.logdir, "cli-1.log")
        base = self.popen(out="", err=err, rc=3)

        def popen(argv, **k):
            with open(log, "w") as f:
                f.write("x Propagating selected model override foo label=gemini-3-flash-high\n")
            return base(argv, **k)
        t0 = time.time()
        self.ev(target=AGY, popen=popen, agy_bin="/fake/agy", agy_log_dir=self.logdir, agy_models=[AGY.model],
                provider=self.prov(), now=lambda: t0)
        rec = self.pair(AGY)
        self.assertEqual(rec["status"], "limit")
        blocks = rv.load_history(self.paths)["blocks"]
        self.assertEqual(list(blocks), [AGY.key])
        self.assertAlmostEqual(blocks[AGY.key]["until"], t0 + 107 * 3600 + 30 * 60 + 1, delta=1)
        self.assertEqual(rv.blocked_modes(rv.load_history(self.paths), t0 + 60), [AGY.key])

    def test_tmpdir_is_writable_home_tmp_and_stale_entries_pruned(self):
        self.agy()
        env = FakeProc.instances[0].kw["env"]
        self.assertEqual(env["TMPDIR"], os.path.join(env["HOME"], "tmp"))
        self.assertTrue(os.path.isdir(env["TMPDIR"]))
        old, new = os.path.join(env["TMPDIR"], "tmpold"), os.path.join(env["TMPDIR"], "tmpnew")
        for d in (old, new):
            os.makedirs(os.path.join(d, "x"))
        t = time.time() - 3 * 86400
        os.utime(old, (t, t))
        wr._prune_agy_tmp(env["TMPDIR"])
        self.assertFalse(os.path.exists(old))
        self.assertTrue(os.path.isdir(new))

    def test_allow_override_and_off(self):
        self.cfg.review_agy_allow = "ls, grep ,bad name;rm"
        self.agy()
        st = json.load(open(os.path.join(FakeProc.instances[0].kw["env"]["HOME"], ".gemini", "antigravity-cli", "settings.json")))
        self.assertEqual(st["permissions"]["allow"], ["command(ls)", "command(grep)"])
        FakeProc.instances = []
        self.cfg.review_agy_allow = "off"
        self.agy()
        self.assertNotEqual(FakeProc.instances[0].kw["env"].get("HOME"), os.path.join(self.fake_home, "agy_home"))
        self.assertNotIn("agy_home", FakeProc.instances[0].kw["env"].get("HOME", ""))

    def prov(self, levels=("high",)):
        p = mock.Mock()
        p.model_effort_levels.side_effect = lambda m: list(levels) if m.endswith("-high") else None
        p.resolve_effort.side_effect = lambda m, r: "high"
        return p

    def agy(self, target=AGY, label="gemini-3-flash-high", models=None, **kw):
        log = os.path.join(self.logdir, "cli-1.log")
        t0 = time.time()
        base = self.popen(out="## R-1 | P3 | t | a:1\nok")

        def popen(argv, **k):          # gerçek agy günlüğünü süreç başladıktan sonra yazar
            if label is not None:
                with open(log, "w") as f:
                    f.write(f"x Propagating selected model override foo label={label}\n")
                os.utime(log, (t0 + 5, t0 + 5))
            return base(argv, **k)
        return self.ev(target=target, popen=popen, agy_bin="/fake/agy",
                       agy_log_dir=self.logdir, agy_models=models or [target.model], provider=self.prov(), **kw)

    def test_ok_done_and_argv(self):
        self.agy()
        argv = FakeProc.instances[0].argv
        self.assertEqual(argv[0], "/fake/agy")
        self.assertTrue(argv[1].startswith("--print="))
        self.assertEqual(argv[-2:], ["--mode", "plan"])
        self.assertEqual(argv[argv.index("--effort") + 1], "high")
        self.assertEqual(FakeProc.instances[0].kw["cwd"], self.cwd)
        rec = self.pair(AGY)
        self.assertEqual(rec["status"], "done")
        self.assertEqual(rec["label_seen"], "gemini-3-flash-high")

    def test_label_mismatch_is_model_fallback_but_file_kept(self):
        self.agy(label="gemini-3-flash-low")
        rec = self.pair(AGY)
        self.assertEqual(rec["status"], "model_fallback")
        self.assertTrue(os.path.isfile(rec["file"]))

    def test_no_log_is_model_fallback(self):
        self.agy(label=None)
        self.assertEqual(self.pair(AGY)["status"], "model_fallback")

    def test_old_log_not_taken_for_new_run(self):
        # R-3: koşu öncesi var olan (hâlâ yazılan) eski günlük yeni koşunun etiketi sayılmaz
        old = os.path.join(self.logdir, "cli-old.log")
        with open(old, "w") as f:
            f.write("model: gemini-OLD-wrong")
        self.assertEqual(wr._first_new_agy_log(self.logdir, 0.0, exclude=frozenset(["cli-old.log"])), "")
        self.assertIn("OLD", wr._first_new_agy_log(self.logdir, 0.0))
        self.assertEqual(wr._agy_log_names(self.logdir), frozenset(["cli-old.log"]))

    def test_no_effort_for_non_gemini(self):
        self.agy(target=AGY2, label="claude-sonnet-4")
        self.assertNotIn("--effort", FakeProc.instances[0].argv)

    def test_model_not_in_agy_list(self):
        res = self.ev(target=AGY, popen=self.popen(), agy_bin="/f/agy", agy_log_dir=self.logdir,
                      agy_models=["other"], provider=self.prov())
        self.assertFalse(res["ok"])
        self.assertEqual(FakeProc.instances, [])
        self.assertEqual(self.pair(AGY)["status"], "error")


class TestBannerLimit(Base):
    """copilot kota mesajını ÇIKIŞ KODU 0 ile stdout'a basar: rapor sanılıp `done` olmamalı, ay sonuna dek engel."""
    COP = rv.ReviewTarget("copilot", "auto", "auto")

    def run_cop(self, out, rc=0, err=""):
        return self.ev(target=self.COP, popen=self.popen(out=out, err=err, rc=rc), now=lambda: 1_792_800_000.0)  # 2026-10-24

    def test_monthly_quota_banner_with_rc0_is_limit_not_done(self):
        self.run_cop("You have exceeded your monthly quota (Request ID: E0EA:1)\n")
        rec = self.pair(self.COP)
        self.assertEqual(rec["status"], "limit")
        blocks = rv.load_history(self.paths)["blocks"]
        self.assertEqual(list(blocks), ["copilot"])                                     # tüm mod
        self.assertEqual(blocks["copilot"]["until"], rv.next_utc_month_start(1_792_800_000.0))

    def test_real_report_mentioning_quota_stays_done(self):
        report = "## R-1 | P2 | a.py:1 | RESOURCE_EXHAUSTED işlenmiyor\nexceeded your monthly quota hatası yutuluyor.\n"
        self.run_cop(report)
        self.assertEqual(self.pair(self.COP)["status"], "done")
        self.assertEqual(rv.load_history(self.paths).get("blocks") or {}, {})
        long_report = "Genel değerlendirme. " * 80 + "RESOURCE_EXHAUSTED ve quota reached kavramları anlatıldı."
        FakeProc.instances = []
        self.run_cop(long_report)
        self.assertEqual(self.pair(self.COP)["status"], "done")

    def test_month_start_helper(self):
        import calendar
        self.assertEqual(rv.next_utc_month_start(calendar.timegm((2026, 10, 24, 5, 0, 0))), calendar.timegm((2026, 11, 1, 0, 0, 0)))
        self.assertEqual(rv.next_utc_month_start(calendar.timegm((2026, 12, 31, 23, 0, 0))), calendar.timegm((2027, 1, 1, 0, 0, 0)))


class TestBodyless(Base):
    """Gövdesiz rapor (bulgu başlığı var, gövde yok/tek harf tekrarı) rapor değil: `error` + ders, bulgu kaydedilmez."""
    JUNK = "## R-1 | P3 | py/a.py:41 | bir başlık\n\naaa\n"

    def _lessons(self):
        try:
            with open(os.path.join(self.paths.root, wr.sl.LESSONS_FILE), encoding="utf-8") as f:
                return f.read()
        except OSError:
            return ""

    def _check_error(self):
        rec = self.pair(EV)
        self.assertEqual(rec["status"], "error")
        self.assertIn("gövdesiz", rec["error"])
        self.assertEqual(open(rec["file"], encoding="utf-8").read().strip(), self.JUNK.strip())   # kanıt saklanır
        self.assertEqual(rv.load_findings(self.paths), {})
        self.assertIn("model=" + EV.model, self._lessons())

    def test_failed_run_with_junk_body_is_error(self):
        self.ev(popen=self.popen(out=json.dumps({"error": "wall clock", "partial_turn": {"assistant_text": self.JUNK}}), rc=1))
        self._check_error()

    def test_successful_exit_with_junk_body_is_error(self):
        self.ev(popen=self.popen(out=json.dumps({"answer": self.JUNK})))
        self._check_error()

    def test_report_bodyless_rule(self):
        self.assertTrue(rv.report_bodyless("## R-1 | P3 | a.py:1 | x"))
        self.assertTrue(rv.report_bodyless(self.JUNK + "## R-2 | P2 | b.py:2 | y\n...\n"))
        self.assertFalse(rv.report_bodyless(self.JUNK + "## R-2 | P2 | b.py:2 | y\ngerçek açıklama\n"))
        self.assertFalse(rv.report_bodyless("## R-1 | P2 | a.py:1 | x\nok"))
        self.assertFalse(rv.report_bodyless("## R-1 | P2 | a.py:1 | x\nb"))
        self.assertFalse(rv.report_bodyless("BULGU YOK"))
        self.assertFalse(rv.report_bodyless(""))


class TestProviderErrorNoLesson(Base):
    """Sağlayıcı/ağ hatası ucli dersi DEĞİL (canlı ders dosyası 19-22 Kas: bağlantı ve 5xx satırları cli oturumuna "düzelt" diye gitti)."""
    PROVIDER = (
        "could not connect (DNS/TCP/TLS failure before any request reached the server), ~99451 byte request: error sending request",
        "Cannot reach model endpoint after 10 attempts (could not connect (timed out opening the connection, before any request reached the server))",
        'Model endpoint returned HTTP 502 Bad Gateway 10 times in a row: {"error":{"type":"api_error"}}',
        '500 Internal Server Error 10 times in a row: {"error":{"type":"api_error"}}',
    )
    OURS = ("Model returned neither text nor tool calls",
            "The model gave no answer within 120 s after the wall-clock budget (2100 s, --max-wall-secs) ran out",
            "connection failed after the request reached the server (reset, closed, or blocked mid-request -- not necessarily unreachable)")

    def _lesson_count(self):
        try:
            with open(os.path.join(self.paths.root, wr.sl.LESSONS_FILE), encoding="utf-8") as f:
                return f.read().count(wr.sl.AUTO_TAG)
        except OSError:
            return 0

    def _fail(self, error="", err=""):
        FakeProc.instances = []
        self.ev(popen=self.popen(out=json.dumps({"error": error}) if error else "", err=err, rc=1))
        self.assertEqual(self.pair(EV)["status"], "error")

    def test_provider_errors_write_no_lesson(self):
        for msg in self.PROVIDER:
            with self.subTest(msg=msg[:60]):
                self._fail(msg)
                self.assertEqual(self._lesson_count(), 0)
        with self.subTest("yalnız stderr, kısa sağlayıcı mesajı"):
            self._fail(err="UnifiedCLI: " + self.PROVIDER[0])
            self.assertEqual(self._lesson_count(), 0)

    def test_other_failures_still_write_lesson(self):
        for n, msg in enumerate(self.OURS, 1):
            with self.subTest(msg=msg[:60]):
                self._fail(msg)
                self.assertEqual(self._lesson_count(), n)

    def test_model_quoting_provider_error_in_long_stderr_still_writes_lesson(self):
        self._fail(err="incelenen yorum: before any request reached the server\n" * 40 + "panic: beklenmeyen durum")
        self.assertEqual(self._lesson_count(), 1)

    # Uzun stderr modelin canlı akışıdır; içindeki "503/429" ALINTISI kapasite sayılmaz (27 Kas gerçek günlükleri: 330 koşuda kod
    # yalnız stderr'deydi, yapılı hata başkaydı).
    QUOTE = "UnifiedCLI reasoning: a transient error (429, 503 Service Unavailable) puts the job back\n" * 40 + "panic: x"
    NOTICE = "UnifiedCLI: model endpoint rate-limited (HTTP 429), waiting 8s (1/10)...\n"

    def _scale_errors(self):
        return wr.evren_scale._ST["errors"]

    def test_quote_in_long_stderr_is_not_capacity(self):
        for error in ("", self.OURS[0]):
            with self.subTest(error=error):
                wr.evren_scale.reset_for_tests()
                self.addCleanup(wr.evren_scale.reset_for_tests)
                self._fail(error, err=self.QUOTE)
                rec = self.pair(EV)
                self.assertFalse(rec["error"].startswith(wr.rv.CAPACITY_ERROR_PREFIX), rec["error"])
                self.assertFalse(rec.get("retry_at"))
                self.assertEqual(self._scale_errors(), 0)

    def test_structured_error_with_long_stderr_is_capacity(self):
        wr.evren_scale.reset_for_tests()
        self.addCleanup(wr.evren_scale.reset_for_tests)
        self._fail("Model endpoint rate-limited this task 10 times in a row (HTTP 429): {}", err=self.QUOTE)
        self.assertTrue(self.pair(EV)["error"].startswith(wr.rv.CAPACITY_ERROR_PREFIX))
        self.assertEqual(self._scale_errors(), 1)

    def test_ucli_own_retry_notice_still_backs_off_scaler(self):
        wr.evren_scale.reset_for_tests()
        self.addCleanup(wr.evren_scale.reset_for_tests)
        self._fail(self.OURS[0], err=self.QUOTE + "\n" + self.NOTICE)
        self.assertEqual(self._scale_errors(), 1)
        self.assertFalse(self.pair(EV)["error"].startswith(wr.rv.CAPACITY_ERROR_PREFIX))


class TestRecover(Base):
    def test_recover_on_start(self):
        rv.update_pair(self.paths, "proj", EV, status="running", started_at=1.0)
        rv.update_pair(self.paths, "other", EV, status="done", started_at=1.0, finished_at=2.0)
        self.assertEqual(wr.recover_on_start(self.paths, now=lambda: 99.0), 1)
        self.assertEqual(self.pair(EV)["status"], "partial")
        self.assertEqual(rv.load_history(self.paths)["pairs"][rv.pair_key("other", EV)]["status"], "done")
        self.assertEqual(wr.recover_on_start(self.paths), 0)

    def test_recover_on_start_salvages_draft_report(self):
        md = os.path.join(self.paths.reviews, "proj", "evren", "m", "20261024100000", "20261024100000.md")
        os.makedirs(os.path.dirname(md))
        with open(rv.draft_path(md), "w") as f:
            f.write("## R-1 | P1 | a.py:1 | başlık\ngövde\n")
        rv.update_pair(self.paths, "proj", EV, status="running", started_at=1.0, io_file=wr.io_path_for(md))
        self.assertEqual(wr.recover_on_start(self.paths, now=lambda: 99.0), 1)
        rec = self.pair(EV)
        self.assertEqual((rec["status"], rec["file"]), ("partial", md))
        self.assertTrue(os.path.exists(md))
        self.assertEqual([f["ref"] for f in rv.load_findings(self.paths).values()], ["R-1"])

    def test_recover_on_start_salvages_report_from_io_log(self):
        # taslak/partial yok, ama servis cevabı sohbet kaydına parça parça yazmıştı (agy `result`, ucli `delta`)
        md = os.path.join(self.paths.reviews, "proj", "agy", "m", "20261108165237", "20261108165237.md")
        os.makedirs(os.path.dirname(md))
        io = wr.io_path_for(md)
        evs = [{"role": "user", "kind": "prompt", "text": "## R-1 | P1 | istem.py:1 | istemdeki örnek"},
               {"role": "assistant", "kind": "result", "text": "Tarama bitti.\n## R-1 | P2 | a.py:7 | bir"},
               {"role": "system", "kind": "stderr", "text": "gürültü"},
               {"role": "assistant", "kind": "result", "text": "\ngövde\n## R-2 | P3 | b.py:9 | iki\nyarım gövd"}]
        with open(io, "w", encoding="utf-8") as f:
            f.write("bozuk satır\n" + "".join(json.dumps(e, ensure_ascii=False) + "\n" for e in evs))
        rv.update_pair(self.paths, "proj", EV, status="running", started_at=1.0, io_file=io)
        self.assertEqual(wr.recover_on_start(self.paths, now=lambda: 99.0), 1)
        rec = self.pair(EV)
        self.assertEqual((rec["status"], rec["file"]), ("partial", md))
        self.assertTrue(open(md).read().startswith("## R-1 | P2 | a.py:7 | bir"))
        self.assertEqual(sorted(f["ref"] for f in rv.load_findings(self.paths).values()), ["R-1", "R-2"])

    def test_recover_on_start_no_report_head_keeps_file_empty(self):
        md = os.path.join(self.paths.reviews, "proj", "evren", "m", "20261024100001", "20261024100001.md")
        os.makedirs(os.path.dirname(md))
        with open(rv.draft_path(md), "w") as f:
            f.write("çöp")
        rv.update_pair(self.paths, "proj", EV, status="running", started_at=1.0, io_file=wr.io_path_for(md))
        wr.recover_on_start(self.paths)
        self.assertFalse(os.path.exists(md))
        self.assertFalse(self.pair(EV).get("file"))



class TestDetached(Base):
    """Sunucudan bağımsız koşu: CLI dosyalara yazar, restart sonrası sahiplenilir. Gerçek süreç yalnız zararsız `python3 -c`
    (review CLI'si DEĞİL); `_default_popen` bu testte bilerek gerçek Popen'a bağlanır."""

    REPORT = "## R-1 | P2 | a.py:3 | bağımsız bulgu\ngövde\n"

    def md(self, ts):
        m = os.path.join(self.paths.reviews, "proj", "evren", "glm-4.6", "default", ts, ts + ".md")
        os.makedirs(os.path.dirname(m))
        return m

    def script(self, delay=0.0, gate=None):
        """`gate` verilirse çocuk o dosya OLUŞANA dek (en çok 120 sn) bekler: zamana dayalı `delay` yük altında test iş parçacığından
        önce bitip "canlı sahiplenme" iddialarını kırıyordu (paralel koşuda test_restart_adopts_live_run_and_finishes_it)."""
        body = json.dumps({"answer": self.REPORT})
        wait = (f"import os; g={gate!r}\nfor _ in range(2400):\n    if os.path.exists(g): break\n    time.sleep(0.05)\n" if gate else "")
        return [sys.executable, "-c", f"import time,sys; time.sleep({delay})\n{wait}sys.stdout.write({body!r})"]

    def wait_done(self, key, secs=20):
        end = time.time() + secs
        while time.time() < end:
            rec = rv.load_history(self.paths)["pairs"].get(key) or {}
            if rec.get("status") not in (None, "running") and key not in wr.busy_keys():     # iş kaydı en son (finally) bırakılır
                return rec
            time.sleep(0.1)
        self.fail("koşu bitmedi")

    def test_findings_are_saved_before_pair_turns_done(self):
        md = self.md("20261108180007")
        key = rv.pair_key("proj", EV)
        rv.update_pair(self.paths, "proj", EV, status="running", started_at=time.time())
        seen = []
        real = rv.update_pair

        def spy(*args, **fields):
            if fields.get("status") == "done":
                seen.append([f["ref"] for f in rv.load_findings(self.paths).values()])
            return real(*args, **fields)

        with mock.patch.object(rv, "update_pair", spy), mock.patch.object(wr, "_default_popen", subprocess.Popen):
            wr._execute(wr._Job(key), self.paths, self.cfg, "proj", EV, self.script(), dict(os.environ), self.cwd, md,
                        time.time(), wr._default_popen, self.logdir, time.time)
        self.assertEqual(seen, [["R-1"]])

    def test_detached_run_writes_files_and_finishes(self):
        md = self.md("20261108180001")
        key = rv.pair_key("proj", EV)
        rv.update_pair(self.paths, "proj", EV, status="running", started_at=time.time())
        with mock.patch.object(wr, "_default_popen", subprocess.Popen):
            wr._execute(wr._Job(key), self.paths, self.cfg, "proj", EV, self.script(), dict(os.environ), self.cwd, md,
                        time.time(), wr._default_popen, self.logdir, time.time)
        rec = rv.load_history(self.paths)["pairs"][key]
        self.assertEqual(rec["status"], "done")
        self.assertTrue(rec["detached"]); self.assertEqual(rec["report"], md); self.assertEqual(rec["target"]["model"], "glm/4.6")
        self.assertIn("bağımsız bulgu", open(md, encoding="utf-8").read())
        self.assertFalse(any(os.path.exists(fp) for fp in wr.stream_paths(md)))     # ham çıktı silindi

    def _launch_like_service(self, md, delay, gate=None):
        """Restart öncesi servisin başlattığı bağımsız koşuyu taklit et (sarmalayıcı + dosyalar), kaydı yaz."""
        outp, errp, rcp = wr.stream_paths(md)
        with open(outp, "wb") as fo, open(errp, "wb") as fe:
            proc = subprocess.Popen(["/bin/sh", "-c", wr._DETACH_SH, "sh", rcp] + self.script(delay, gate), stdout=fo, stderr=fe,
                                    stdin=subprocess.DEVNULL, start_new_session=True)
        self.addCleanup(lambda: proc.poll() is None and proc.kill())
        rv.update_pair(self.paths, "proj", EV, status="running", started_at=time.time(), pid=proc.pid, detached=True,
                       proc_start=wr.proc_start(proc.pid), report=md, io_file=wr.io_path_for(md), agy_log_dir=self.logdir,
                       target={"mode": "evren", "model": "glm/4.6", "slug": "glm-4.6", "effort": "", "lens": ""})
        return proc

    def test_restart_adopts_live_run_and_finishes_it(self):
        md = self.md("20261108180002")
        gate = os.path.join(self.tmp, "gate")
        proc = self._launch_like_service(md, delay=0.0, gate=gate)
        self.assertEqual(wr.recover_on_start(self.paths, cfg=self.cfg), 0)          # partial YOK: sahiplenildi
        key = rv.pair_key("proj", EV)
        self.assertIn(key, wr.busy_keys())                                          # planlayıcı çift koşu açmaz
        self.assertIn(key, wr.active_slots().get("evren", []))                      # yuvaya sayılır
        open(gate, "w").close()                                                     # iddialar bitti: çocuk raporu yazabilir
        rec = self.wait_done(key)
        proc.wait()
        self.assertEqual(rec["status"], "done")
        self.assertEqual([f["ref"] for f in rv.load_findings(self.paths).values()], ["R-1"])
        self.assertNotIn(key, wr.busy_keys())

    def test_run_finished_while_service_down_is_processed(self):
        md = self.md("20261108180003")
        proc = self._launch_like_service(md, delay=0.0)
        proc.wait()                                       # servis kapalıyken bitti: .rc yazıldı
        self.assertEqual(wr._read_rc(wr.stream_paths(md)[2]), 0)
        wr.recover_on_start(self.paths, cfg=self.cfg)
        self.assertEqual(self.wait_done(rv.pair_key("proj", EV))["status"], "done")

    def test_pid_reuse_is_not_adopted_as_alive(self):
        ap = wr.AdoptedProc(os.getpid(), "1", "/yok/rc")       # aynı pid, farklı başlangıç zamanı = başka süreç
        self.assertFalse(ap.alive())
        self.assertEqual(ap.poll(), -15)                        # .rc yok: sinyalle ölmüş sayılır

    def test_cancel_does_not_signal_reused_pid(self):
        """R4-9: sahiplenilen süreç çıkmış, pid başka sürece geçmişse iptal o gruba sinyal göndermez."""
        for start, calls in (("1", 0), (wr.proc_start(os.getpid()), 1)):
            job = wr._Job("k-reuse")
            job.proc = wr.AdoptedProc(os.getpid(), start, "/yok/rc")
            with mock.patch.dict(wr._JOBS, {"k-reuse": job}), mock.patch.object(wr.os, "killpg") as kp, \
                    mock.patch.object(wr.threading, "Timer"):
                self.assertTrue(wr.cancel_key("k-reuse"))
            self.assertEqual(kp.call_count, calls)

    def test_copilot_argv_denies_forbidden_reads(self):
        argv = wr.copilot_argv("copilot", "m", "", "p")
        denied = [argv[i + 1] for i, a in enumerate(argv) if a == "--deny-tool"]
        for p in rv.FORBIDDEN_PATHS:
            self.assertIn(f"read({p})", denied)
        self.assertIn("write", denied)

    def test_adopt_keeps_pre_restart_io_log(self):
        md = self.md("20261108180005")
        proc = self._launch_like_service(md, delay=0.0)
        proc.wait()
        io = wr.io_path_for(md)
        with open(io, "w", encoding="utf-8") as f:
            f.write(json.dumps({"ts": 1.0, "role": "user", "text": "restart oncesi"}) + "\n")
        wr.recover_on_start(self.paths, cfg=self.cfg)
        self.wait_done(rv.pair_key("proj", EV))
        self.assertIn("restart oncesi", open(io, encoding="utf-8").read())     # sahiplenme kaydı SİLMEZ

    def test_adopt_failure_marks_partial_not_stuck_running(self):
        md = self.md("20261108180006")
        proc = self._launch_like_service(md, delay=5.0)
        key = rv.pair_key("proj", EV)
        with mock.patch.object(wr, "_adopt", side_effect=RuntimeError("boom")):
            wr.recover_on_start(self.paths, cfg=self.cfg)
        rec = rv.load_history(self.paths)["pairs"][key]
        self.assertEqual(rec["status"], "partial")
        self.assertNotIn(key, wr.busy_keys())
        proc.kill(); proc.wait()

    def test_without_cfg_old_behavior_partial(self):
        md = self.md("20261108180004")
        proc = self._launch_like_service(md, delay=5.0)
        self.assertEqual(wr.recover_on_start(self.paths), 1)       # cfg yok: eski yol
        proc.kill(); proc.wait()


if __name__ == "__main__":
    unittest.main()
