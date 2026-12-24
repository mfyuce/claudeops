import datetime
import json
import os
import shutil
import sys
import tempfile
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
from claudeops import periodic as P  # noqa: E402

D = datetime.datetime


class CronTest(unittest.TestCase):
    def test_parse(self):
        self.assertIsNone(P.parse_cron("x"))
        self.assertIsNone(P.parse_cron("61 * * * *"))
        self.assertIsNone(P.parse_cron("* * * *"))
        self.assertIsNotNone(P.parse_cron("*/15 0-6 * * 1-5"))
        self.assertIn(0, P.parse_cron("0 0 * * 7")[4])

    def test_due(self):
        now = D(2026, 11, 5, 3, 30, 5)
        self.assertTrue(P.cron_due("30 3 * * *", None, now))
        self.assertFalse(P.cron_due("30 3 * * *", D(2026, 11, 5, 3, 30), now))   # aynı dakika zaten çalıştı
        self.assertTrue(P.cron_due("30 3 * * *", D(2026, 11, 4, 3, 30), now))
        self.assertFalse(P.cron_due("0 4 * * *", D(2026, 11, 5, 3, 0), now))
        self.assertTrue(P.cron_due("0 3 * * *", D(2026, 11, 4, 3, 0), D(2026, 11, 5, 3, 31)))  # kaçan dakika yakalanır

    def test_is_due_defaults(self):
        cfg = dict(P.DEFAULT_CHAT_BACKUP)
        self.assertFalse(P.is_due(cfg, {}, D(2026, 11, 5, 9, 0)))       # varsayılan KAPALI
        cfg["enabled"] = "on"
        self.assertFalse(P.is_due(cfg, {}, D(2026, 11, 5, 3, 0)))       # start öncesi
        self.assertTrue(P.is_due(cfg, {}, D(2026, 11, 5, 3, 31)))
        last = D(2026, 11, 5, 3, 31).timestamp()
        self.assertFalse(P.is_due(cfg, {"last_start": last}, D(2026, 11, 5, 20, 0)))
        self.assertTrue(P.is_due(cfg, {"last_start": last}, D(2026, 11, 6, 3, 31)))
        cfg.update(interval_hours=2)
        self.assertFalse(P.is_due(cfg, {"last_start": last}, D(2026, 11, 5, 5, 0)))
        self.assertTrue(P.is_due(cfg, {"last_start": last}, D(2026, 11, 5, 5, 32)))


class RedactTest(unittest.TestCase):
    def test_redact_json_password(self):
        t, n = P.redact('{"password": "hunter2xx", "parola":"gizli123"}')
        self.assertEqual(n, 2)
        self.assertNotIn("hunter2xx", t)
        self.assertNotIn("gizli123", t)

    def test_redact_escaped_json_and_spaces(self):
        t, n = P.redact('{"a":"password\\": \\"hunter2xyz\\""} password: "p@ss w0rd"')
        self.assertNotIn("hunter2xyz", t)
        self.assertNotIn("w0rd", t)
        self.assertEqual(n, 2)

    def test_gh_cred(self):
        self.assertEqual(P._gh_cred("https://github.com/x/y.git")[0], "-c")
        self.assertEqual(P._gh_cred("https://gitlab.com/x/y.git"), ())

    def test_redact(self):
        t, n = P.redact('x sk-ant-api03-ABCDEFGHIJ y ghp_' + "a" * 24 + ' password: hunter2xx ok')
        self.assertEqual(n, 3)
        self.assertNotIn("hunter2xx", t)
        self.assertNotIn("sk-ant", t)
        self.assertIn("password: " + P._REDACT, t)
        self.assertEqual(P.redact("düz metin")[1], 0)



class _Tmp(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.d, ignore_errors=True)   # 21 Kas: temizlenmeyen tmp dizinleri 2 günde 5,8 GB sızdırdı
        self.p = [mock.patch.object(P, "CONFIG_JSON", os.path.join(self.d, "periodic.json")),
                  mock.patch.object(P, "STATE_JSON", os.path.join(self.d, "state.json")),
                  mock.patch.object(P, "RUNS_DIR", os.path.join(self.d, "runs")),
                  mock.patch.object(P, "CLAUDEOPS_DIR", self.d),
                  mock.patch.object(P, "diag_log", lambda *a, **k: None)]
        for x in self.p:
            x.start()
            self.addCleanup(x.stop)
        P.set_config("usage_refresh", {"enabled": "off"})      # öntanımlı AÇIK iş testlerde gerçek okuma yapmasın (kendi testi aşağıda)
        P.set_config("model_watch", {"enabled": "off"})        # öntanımlı AÇIK iş testlerde gerçek model taraması yapmasın
        P.set_config("host_probe", {"enabled": "off"})         # öntanımlı AÇIK iş testlerde gerçek host yoklaması yapmasın
        P.set_config("orphan_watch", {"enabled": "off"})       # öntanımlı AÇIK iş testlerde gerçek süreç/soket taraması yapmasın (kendi testi test_orphan_watch.py)
        P.set_config("disk_clean", {"enabled": "off"})         # öntanımlı AÇIK iş testlerde gerçek dizinleri silmesin (kendi testi test_disk_clean.py)


class CustomJobTest(_Tmp):
    def test_add_validate_and_run(self):
        with self.assertRaises(ValueError):
            P.add_custom("Bad-Id", {"command": "echo"})
        with self.assertRaises(ValueError):
            P.add_custom("chat_backup", {"command": "echo"})
        with self.assertRaises(ValueError):
            P.add_custom("a1", {"kind": "command", "command": "echo", "schedule": "nope"})
        with self.assertRaises(ValueError):
            P.add_custom("a2", {"kind": "prompt"})
        with self.assertRaises(KeyError):
            P.add_custom("a3", {"command": "echo", "zzz": 1})
        c = P.add_custom("hello", {"kind": "command", "command": "echo merhaba", "schedule": "*/5 * * * *"})
        self.assertEqual(c["enabled"], "off")
        self.assertEqual(P.tick(D(2026, 11, 5, 3, 5)), [])               # kapalı = çalışmaz
        P.set_config("hello", {"enabled": "on"})
        self.assertEqual(P.tick(D(2026, 11, 5, 3, 5)), ["hello"])
        st = P.load_state()["hello"]
        self.assertTrue(st["last_ok"])
        self.assertIn("merhaba", st["last_msg"])
        self.assertEqual(len(os.listdir(os.path.join(P.RUNS_DIR, "hello"))), 1)

    def test_set_unknown_and_remove(self):
        with self.assertRaises(KeyError):
            P.set_config("yok", {"enabled": "on"})
        with self.assertRaises(KeyError):
            P.set_config("chat_backup", {"zzz": 1})
        P.add_custom("x1", {"command": "true"})
        self.assertTrue(P.remove_custom("x1"))
        self.assertFalse(P.remove_custom("x1"))
        self.assertEqual(P.api_action({"action": "remove", "id": "chat_backup"})["ok"], False)

    def test_failing_command_recorded(self):
        P.add_custom("bad", {"command": "false"})
        r = P.run_job("bad")
        self.assertFalse(r["ok"])
        self.assertFalse(P.load_state()["bad"]["last_ok"])

    def test_prompt_skipped_when_quota_blocked(self):
        P.add_custom("pr", {"kind": "prompt", "prompt": "merhaba"})
        with mock.patch.object(P, "_quota_blocked", return_value=True), mock.patch.object(P.subprocess, "run") as run:
            r = P.run_job("pr")
        self.assertTrue(r.get("skipped"))
        run.assert_not_called()

    def test_set_config_cannot_blank_custom_command_or_prompt(self):
        P.add_custom("c1", {"kind": "command", "command": "echo hi"})
        with self.assertRaises(ValueError):
            P.set_config("c1", {"command": ""})          # varsayılana dönüş = boş komut: reddedilir
        P.add_custom("p1", {"kind": "prompt", "prompt": "merhaba"})
        with self.assertRaises(ValueError):
            P.set_config("p1", {"prompt": ""})
        self.assertEqual(P.load_config()["c1"]["command"], "echo hi")

    def test_prompt_starting_with_dash_is_not_passed_as_flag(self):
        P.add_custom("pd", {"kind": "prompt", "prompt": "--dangerously-x"})
        with mock.patch.object(P, "_quota_blocked", return_value=False), mock.patch.object(P.shutil, "which", return_value="/bin/claude"), \
                mock.patch.object(P.subprocess, "run") as run:
            r = P.run_job("pd")
        run.assert_not_called()
        self.assertFalse(r.get("ok"))


class ChatBackupTest(_Tmp):
    def _setup_repo(self):
        repo = os.path.join(self.d, "repo")
        os.makedirs(os.path.join(repo, ".git"))
        src = os.path.join(self.d, "claude", "projects", "-p1")
        os.makedirs(src)
        with open(os.path.join(src, "a.jsonl"), "w") as f:
            f.write('{"t":"token sk-ant-api03-ABCDEFGHIJKL"}\n')
        hist = os.path.join(self.d, "claude", "history.jsonl")
        with open(hist, "w") as f:
            f.write("{}\n")
        self.cfg = dict(P.DEFAULT_CHAT_BACKUP, repo_dir=repo, enabled="on", dump_db=False, raw_remote="")
        self.srcs = [(os.path.join(self.d, "claude", "projects"), os.path.join("local", "claude-projects")),
                     (hist, os.path.join("local", "claude-history"))]
        return repo

    def test_plan_then_apply(self):
        repo = self._setup_repo()
        calls = []

        def fake_git(r, *a, **k):
            calls.append(a)
            if a[0] == "rev-parse":
                return 0, "abcdef1234567890\n"
            if a[0] == "ls-remote":
                return 0, "abcdef1234567890\tHEAD\n"
            return 0, ""
        pm = mock.patch.object(P, "_local_sources", return_value=self.srcs)
        pr = mock.patch.object(P, "_private_remotes", return_value=({"origin": "git@gitlab.com:x/y.git"}, []))
        pg = mock.patch.object(P, "_git", side_effect=fake_git)
        with pm, pr, pg:
            st = {}
            r = P.run_chat_backup(self.cfg, False, st)
            self.assertTrue(r["ok"] and not r["applied"] and r["changed"] == 2)
            self.assertFalse(os.path.exists(os.path.join(repo, "local")))      # plan yazmaz
            r = P.run_chat_backup(self.cfg, True, st)
            self.assertTrue(r["ok"], r)
            self.assertEqual(r["written"], 2)
            self.assertEqual(r["redacted"], 1)
            gz = os.path.join(repo, "local", "claude-projects", "-p1", "a.jsonl")
            with open(gz) as fh:
                txt = fh.read()
            self.assertNotIn("sk-ant", txt)
            self.assertEqual(oct(os.stat(gz).st_mode & 0o777), "0o600")
            adds = [c for c in calls if c[0] == "add" and "INDEX.jsonl" not in c]
            self.assertTrue(any(c[0] == "add" and c[-2:] == ("INDEX.jsonl", "INDEX.md") for c in calls))   # INDEX açık yolla
            self.assertEqual(len(adds), 1)
            self.assertNotIn("-A", adds[0])
            self.assertNotIn(".", adds[0][2:])                                  # açık yollar, nokta/-A yok
            self.assertTrue(any("push" in c for c in calls))
            self.assertTrue(any(c[0] == "ls-remote" for c in calls))
            r2 = P.run_chat_backup(self.cfg, True, st)                         # değişmeyen = iş yok
            self.assertEqual(r2["changed"], 0)

    def _run_index(self, add_rc=0, diff_rc=0, commit_rc=0):
        self._setup_repo()
        calls = []

        def fake_git(r, *a, **k):
            calls.append(a)
            if a[0] == "rev-parse":
                return 0, "abcdef1234567890\n"
            if a[0] == "ls-remote":
                return 0, "abcdef1234567890\tHEAD\n"
            if a[0] == "add" and a[-2:] == ("INDEX.jsonl", "INDEX.md"):
                return add_rc, "add hata"
            if a[0] == "diff":
                return diff_rc, ""
            return 0, ""

        def fake_dated(r, day, *a):
            calls.append(a)
            return (commit_rc, "commit hata") if a[0] == "commit" and "INDEX guncellendi" in a else (0, "")
        with mock.patch.object(P, "_local_sources", return_value=self.srcs), \
                mock.patch.object(P, "_private_remotes", return_value=({"origin": "u"}, [])), \
                mock.patch.object(P, "_git", side_effect=fake_git), \
                mock.patch.object(P, "_git_dated", side_effect=fake_dated):
            r = P.run_chat_backup(self.cfg, True, {})
        return r, calls

    def test_index_add_failure_is_warning(self):
        r, calls = self._run_index(add_rc=1)
        self.assertIn("INDEX git add", r["msg"])
        self.assertFalse(any(c[0] == "commit" and "INDEX guncellendi" in c for c in calls))

    def test_index_no_change_no_commit(self):
        r, calls = self._run_index(diff_rc=0)
        self.assertNotIn("UYARI", r["msg"])
        self.assertFalse(any(c[0] == "commit" and "INDEX guncellendi" in c for c in calls))

    def test_index_commit_failure_is_warning(self):
        r, _ = self._run_index(diff_rc=1, commit_rc=1)
        self.assertIn("INDEX git commit", r["msg"])

    def test_failed_push_does_not_stop_other_remote(self):
        """Bir remote reddederse (GitLab Free 10 GiB'de salt okunur) diğerine yine itilir; koşu hatalı kalır, manifest yazılmaz."""
        self._setup_repo()
        pushed = []

        def fake_git(r, *a, **k):
            if "push" in a:
                name = a[a.index("push") + 2]
                pushed.append(name)
                return (1, "pre-receive hook declined") if name == "gitlab" else (0, "")
            if a[0] == "rev-parse":
                return 0, "abcdef1234567890\n"
            if "ls-remote" in a:
                return 0, "abcdef1234567890\tHEAD\n"
            return 0, ""
        st = {}
        rems = {"gitlab": "git@gitlab.com:x/y.git", "origin": "u"}
        with mock.patch.object(P, "_local_sources", return_value=self.srcs), \
                mock.patch.object(P, "_private_remotes", return_value=(rems, [])), \
                mock.patch.object(P, "_git", side_effect=fake_git), \
                mock.patch.object(P, "_push_stepped", return_value=False):
            r = P.run_chat_backup(self.cfg, True, st)
        self.assertEqual(pushed, ["gitlab", "origin"])
        self.assertFalse(r["ok"])
        self.assertIn("push gitlab", r["msg"])
        self.assertNotIn("push origin", r["msg"])
        self.assertFalse((st.get("chat_backup") or {}).get("manifest"))

    def test_remote_pull_failure_visible_in_msg(self):
        repo = self._setup_repo()
        cfg = dict(self.cfg, remote_pull={"node_b": "shell_node_b"})
        def fake_git(r, *a, **k):
            return (0, "abcdef1234567890\n") if a[0] == "rev-parse" else (0, "abcdef1234567890\tHEAD\n" if a[0] == "ls-remote" else "")
        from claudeops import chat_remote
        with mock.patch.object(P, "_local_sources", return_value=self.srcs), \
                mock.patch.object(P, "_private_remotes", return_value=({"origin": "u"}, [])), \
                mock.patch.object(P, "_git", side_effect=fake_git), \
                mock.patch.object(chat_remote, "pull", return_value={"ok": False, "msg": "zaman aşımı", "bytes": 0}), \
                mock.patch.object(chat_remote, "PanelTransport", return_value=object()), \
                mock.patch("claudeops.chat_dump.ingest_remote_archives", return_value={}):
            r = P.run_chat_backup(cfg, True, {})
        self.assertTrue(r["ok"])                                               # yerel yedek başarılı
        self.assertIn("UYARI uzak çekme node_b", r["msg"])
        self.assertEqual(len(r["warnings"]), 1)

    def test_out_of_range_mtime_does_not_crash_plan(self):
        """R-2: aralık dışı st_mtime plan_chat_backup'ı düşürmemeli; gün bugüne düşer, dosya yine yedeklenir."""
        self._setup_repo()
        bad = os.path.join(self.d, "claude", "projects", "-p1", "a.jsonl")
        real_stat = os.stat

        def fake_stat(path, *a, **k):          # ext4 mtime'ı 2446'ya kısar; aralık dışı değeri stat sahtesiyle ver
            st = real_stat(path, *a, **k)
            if path == bad:
                t = list(st)[:10]
                t[8] = 10 ** 12                # yıl 33658: fromtimestamp ValueError
                return os.stat_result(t)
            return st
        with mock.patch.object(P, "_local_sources", return_value=self.srcs), \
                mock.patch.object(P.os, "stat", side_effect=fake_stat):
            plan = P.plan_chat_backup(self.cfg, {})
        ent = [e for e in plan["changed"] if e["src"] == bad]
        self.assertEqual(len(ent), 1)
        self.assertEqual(ent[0]["day"], datetime.date.today().isoformat())

    def test_binary_chunked_and_group_repo(self):
        repo = self._setup_repo()
        patch_chunk = mock.patch.object(P, "CHUNK_MB", 1)   # küçük fikstür: 45 MB yerine 1 MB eşik (2 parça yine çıkar)
        patch_chunk.start()
        self.addCleanup(patch_chunk.stop)
        codex = os.path.join(self.d, "codexrepo")
        os.makedirs(os.path.join(codex, ".git"))
        big = os.path.join(self.d, "g", "c.pb")
        os.makedirs(os.path.dirname(big))
        with open(big, "wb") as f:
            f.write(b"x" * (P.CHUNK_MB * 1024 * 1024 + 10))
        srcs = self.srcs + [(os.path.dirname(big), os.path.join("local", "codex-db"), "bin")]
        cfg = dict(self.cfg, repos={"codex": codex})
        plan_src = mock.patch.object(P, "_local_sources", return_value=srcs)
        with plan_src:
            plan = P.plan_chat_backup(cfg, {})
            ent = [e for e in plan["changed"] if e["src"] == big][0]
            self.assertEqual((ent["group"], ent["kind"]), ("codex", "bin"))
            written, _sigs, stats = P._write_changed(plan, cfg)
        parts = sorted(w for w in written if w.startswith("local/codex-db/c.pb.part"))
        self.assertEqual(len(parts), 2)
        self.assertIn(ent["day"], stats["days"]["codex"])
        with open(os.path.join(codex, parts[0]), "rb") as f:
            self.assertEqual(len(f.read()), P.CHUNK_MB * 1024 * 1024)

    def test_memory_group(self):
        repo = self._setup_repo()
        home = os.path.join(self.d, "home")
        md = os.path.join(home, ".claude", "projects", "-p9", "memory")
        os.makedirs(md)
        with open(os.path.join(md, "m.md"), "w") as f:
            f.write("key sk-ant-api03-ABCDEFGHIJKL\n")
        with open(os.path.join(md, "x.pb"), "wb") as f:
            f.write(b"SQLite\0\0\1")
        with open(os.path.join(md, "x.pb-shm"), "wb") as f:
            f.write(b"s")
        srcs = P._memory_sources(home, os.path.join(home, "mir"))
        with mock.patch.object(P, "_local_sources", return_value=srcs):
            plan = P.plan_chat_backup(self.cfg, {})
            dests = sorted(e["dest"] for e in plan["changed"])
            self.assertEqual(len(dests), 2)                                     # -shm dışlandı
            self.assertTrue(all(d.startswith("memory/") and "/claude/-p9/" in d for d in dests))
            self.assertEqual({e["group"] for e in plan["changed"]}, {"claude"})
            written, _s, stats = P._write_changed(plan, self.cfg)
        txt = open(os.path.join(repo, [w for w in written if w.endswith("m.md")][0])).read()
        self.assertNotIn("ABCDEFGHIJKL", txt)
        self.assertEqual(open(os.path.join(repo, [w for w in written if w.endswith("x.pb")][0]), "rb").read(), b"SQLite\0\0\1")

    def test_zst_and_unvalidated_claude(self):
        repo = self._setup_repo()
        z = os.path.join(self.d, "z", "s.jsonl.zst")
        os.makedirs(os.path.dirname(z))
        open(z, "wb").write(b"\x28\xb5\x2f\xfd\0zst")
        srcs = [(os.path.dirname(z), os.path.join("local", "codex-sessions"), "text")]
        codex = os.path.join(self.d, "codexrepo")
        os.makedirs(os.path.join(codex, ".git"))
        cfg = dict(self.cfg, repos={"codex": codex})
        with mock.patch.object(P, "_local_sources", return_value=srcs):
            plan = P.plan_chat_backup(cfg, {})
            self.assertEqual(len(plan["changed"]), 1)                          # .zst artık görülüyor
            written, _s, _st = P._write_changed(plan, cfg)
            self.assertEqual(open(os.path.join(codex, written[0]), "rb").read()[:4], b"\x28\xb5\x2f\xfd")   # ham, bozulmadan
            # claude doğrulanmadı => repo_dir'e yazma yok
            srcs2 = self.srcs
        with mock.patch.object(P, "_local_sources", return_value=srcs2), \
                mock.patch.object(P, "_check_repo", side_effect=lambda r, c: (None, "doğrulanamadı") if r == repo else ({"origin": "u"}, "")):
            res = P.run_chat_backup(dict(cfg, repos={}), True, {})
            self.assertFalse(res["ok"])
            self.assertFalse(os.path.exists(os.path.join(repo, "local")))

    def test_stale_parts_removed(self):
        self._setup_repo()
        codex = os.path.join(self.d, "codexrepo2")
        os.makedirs(os.path.join(codex, ".git"))
        src = os.path.join(self.d, "g2", "c.pb")
        os.makedirs(os.path.dirname(src))
        old = os.path.join(codex, "local", "codex-db", "c.pb.part001")
        os.makedirs(os.path.dirname(old))
        open(old, "wb").write(b"eski")
        open(src, "wb").write(b"kucuk")
        cfg = dict(self.cfg, repos={"codex": codex})
        srcs = [(os.path.dirname(src), os.path.join("local", "codex-db"), "bin")]
        with mock.patch.object(P, "_local_sources", return_value=srcs):
            plan = P.plan_chat_backup(cfg, {})
            written, _s, st = P._write_changed(plan, cfg)
        self.assertFalse(os.path.exists(old))
        self.assertIn("local/codex-db/c.pb.part001", written)
        self.assertEqual(open(os.path.join(codex, "local/codex-db/c.pb"), "rb").read(), b"kucuk")

    def test_notify_failure_cooldown(self):
        sent = []
        T0 = 10_000_000.0
        # yalnız bu işin bildirimi sayılır: yama süreç genelidir, başka testten kalan iş parçacığı da (disk-notify vb.) buraya düşer
        def notify(t, **k):
            if t.startswith("periodic j:"):
                sent.append(t)
            return True

        # metin yoluyla yama, başka test sys.modules'ü geri yükleyince düşer (üst pakette öznitelik kalmaz): modülü içe aktarıp nesneyi yamala
        from claudeops.commands import web_steward
        with mock.patch.object(web_steward, "notify_phone", side_effect=notify):
            web_steward.notify_phone("yabancı bildirim", title="claudeops disk")
            st = {}
            self.assertTrue(P._notify_failure("j", {"ok": False, "msg": "x"}, st, now=T0))
            self.assertFalse(P._notify_failure("j", {"ok": False, "msg": "x"}, st, now=T0 + 60))        # soğuma
            self.assertTrue(P._notify_failure("j", {"ok": False, "msg": "x"}, st, now=T0 + P.NOTIFY_COOLDOWN_S + 1))
            self.assertFalse(P._notify_failure("j", {"ok": True}, st, now=1.0))
            self.assertNotIn("last_notify", st)
        self.assertEqual(len(sent), 2)

    def test_blocks(self):
        repo = self._setup_repo()
        with mock.patch.object(P, "_local_sources", return_value=self.srcs):
            with mock.patch.object(P, "_private_remotes", return_value=({"origin": "u"}, ["origin"])):
                self.assertFalse(P.run_chat_backup(self.cfg, True, {})["ok"])   # private değil = durur
            with mock.patch.object(P, "_private_remotes", return_value=({}, [])):
                self.assertFalse(P.run_chat_backup(self.cfg, True, {})["ok"])   # remote yok
        with mock.patch.object(P, "_local_sources", return_value=self.srcs):   # gerçek home taranmasın (40 sn + gerçek repolar)
            self.assertFalse(P.run_chat_backup(dict(self.cfg, repo_dir=os.path.join(self.d, "yok"), repos={}), True, {})["ok"])


class StaleUntrackedTest(_Tmp):
    def test_vanished_untracked_path_is_not_added(self):
        """R-4: boyut sinifi degisince silinen, hic commit'lenmemis (untracked) eski parca git add'i dusurmemeli."""
        import subprocess
        repo = os.path.join(self.d, "r")
        os.makedirs(os.path.join(repo, "local"))
        git = lambda *a: subprocess.run(["git", "-C", repo, *a], capture_output=True, text=True)  # noqa: E731
        git("init", "-q")
        git("config", "user.email", "t@t")
        git("config", "user.name", "t")
        keep = "local/new.jsonl"
        tracked_gone = "local/old.jsonl"
        for rel in (keep, tracked_gone):
            with open(os.path.join(repo, rel), "w") as f:
                f.write("x\n")
        git("add", "--", tracked_gone)
        git("commit", "-q", "-m", "i")
        os.remove(os.path.join(repo, tracked_gone))              # izlenen + silindi: silme commit'lenmeli, listede KALMALI
        files = [keep, tracked_gone, "local/ghost.jsonl.part001"]  # sonuncu: untracked ve diskte yok
        ok = P._addable_paths(repo, files)
        self.assertEqual(sorted(ok), sorted([keep, tracked_gone]))
        self.assertEqual(git("add", "--", *ok).returncode, 0)


class StateRaceTest(_Tmp):
    def test_save_job_state_waits_for_cross_process_state_lock(self):
        """R-3: _STATE_LOCK yalniz thread kilidi; baska surec (servis+CLI) oku-degistir-yaz yaparken flock beklenmeli."""
        import fcntl
        import threading
        lockp = P.STATE_JSON + ".lock"
        fd = os.open(lockp, os.O_CREAT | os.O_RDWR, 0o600)
        fcntl.flock(fd, fcntl.LOCK_EX)                # "baska surec" tutuyor
        done = threading.Event()
        t = threading.Thread(target=lambda: (P._save_job_state("x", {"ok": True}), done.set()))
        t.start()
        try:
            self.assertFalse(done.wait(0.4), "kilit tutulurken yazim ilerlememeli")
            self.assertNotIn("x", P.load_state())
        finally:
            fcntl.flock(fd, fcntl.LOCK_UN)
            os.close(fd)
        t.join(5)
        self.assertTrue(done.is_set())
        self.assertEqual(P.load_state()["x"], {"ok": True})


class ProcLockTest(_Tmp):
    def test_second_process_lock_refused(self):
        fd = P._acquire_proc_lock()
        self.assertIsNotNone(fd)
        try:
            self.assertIsNone(P._acquire_proc_lock())     # ayrı fd = ayrı açık dosya tanımı: flock çakışır
            P.add_custom("lk1", {"kind": "command", "command": "true", "schedule": "30 3 * * *"})
            r = P.run_job("lk1", apply=False)
            self.assertIn("flock", r["msg"])
        finally:
            os.close(fd)
        fd2 = P._acquire_proc_lock()
        self.assertIsNotNone(fd2)
        os.close(fd2)


class MirrorRegressionTest(_Tmp):
    def test_old_mirror_copy_does_not_regress_after_live_deletion(self):
        live, mir = os.path.join(self.d, "live"), os.path.join(self.d, "mir")
        for r in (live, mir):
            os.makedirs(r)
        lf, mf = os.path.join(live, "s.jsonl"), os.path.join(mir, "s.jsonl")
        open(lf, "w").write("v1\nv2\n"); open(mf, "w").write("v1\n")
        os.utime(lf, (2_000_000_000, 2_000_000_000)); os.utime(mf, (1_900_000_000, 1_900_000_000))
        srcs = [(mir, os.path.join("local", "claude-projects")), (live, os.path.join("local", "claude-projects"))]
        manifest = {}
        with mock.patch.object(P, "_local_sources", return_value=srcs):
            plan = P.plan_chat_backup({}, manifest)
            self.assertEqual([e["src"] for e in plan["changed"]], [lf])           # canlı (yeni) kazanır
            sigs = {e["src"]: e["sig"] for e in plan["changed"]}
            sigs.update(P._dest_marks(plan["changed"]))
            manifest.update(sigs)
            os.remove(lf)                                                         # canlıdan silindi, ayna eski kopyayı taşıyor
            plan2 = P.plan_chat_backup({}, manifest)
            self.assertEqual(plan2["changed"], [])                                # eski ayna kopyası repodaki yeni sürümü EZMEMELİ


class LightHeavySplitTest(_Tmp):
    """20 Kas: uyanış sonrası uzun chat_backup tek kilit/tek döngü yüzünden hafif işleri (host_probe, usage_refresh) saatlerce durdurdu."""

    def test_light_job_runs_while_heavy_lock_held(self):
        P.set_config("host_probe", {"enabled": "on"})
        calls = []
        with mock.patch.dict(P.JOBS, {"host_probe": P.Job("host_probe", {}, lambda c, a, s: calls.append(1) or {"ok": True, "msg": "x"})}):
            self.assertTrue(P._LOCK.acquire(blocking=False))       # ağır iş (chat_backup) koşuyor
            fd = P._acquire_proc_lock()                            # ... ve süreç kilidi onda
            try:
                r = P.run_job("host_probe", apply=True)
            finally:
                os.close(fd)
                P._LOCK.release()
        self.assertTrue(r["ok"], r)
        self.assertEqual(calls, [1])

    def test_heavy_still_refused_while_heavy_lock_held(self):
        P.add_custom("hv1", {"kind": "command", "command": "true", "schedule": "30 3 * * *"})
        self.assertTrue(P._LOCK.acquire(blocking=False))
        try:
            self.assertIn("çalışıyor", P.run_job("hv1", apply=False)["msg"])
        finally:
            P._LOCK.release()

    def test_tick_kind_filters(self):
        P.set_config("host_probe", {"enabled": "on"})
        P.add_custom("hv2", {"kind": "command", "command": "true", "schedule": "* * * * *"})
        P.set_config("hv2", {"enabled": "on"})
        ran = []
        with mock.patch.object(P, "run_job", lambda n, apply=True: ran.append(n) or {"ok": True}):
            P.tick(kind="light")
            light = list(ran)
            ran.clear()
            P.tick(kind="heavy")
        self.assertEqual(light, ["host_probe"])
        self.assertEqual(ran, ["hv2"])

    def test_concurrent_state_saves_do_not_clobber(self):
        P._save_job_state("a", {"last_ok": True})
        P._save_job_state("b", {"last_ok": False})
        self.assertEqual(P.load_state(), {"a": {"last_ok": True}, "b": {"last_ok": False}})

    def test_loop_does_not_count_own_job_time_as_sleep(self):
        """26 Kas: 18 dk'lık chat_backup turu "uyanış/duraklama (1148 sn)" sanıldı (son tur damgası tick'ten ÖNCE alınıyordu)."""
        def run(job_s, suspend_s):
            clock, logs, turns = [1000.0], [], []

            class Stop(BaseException):
                pass

            def sleep(s):
                if turns:                                  # döngü içi uyku
                    clock[0] += s + suspend_s
                    if len(turns) >= 2:
                        raise Stop()
                else:
                    clock[0] += s

            def tick(kind="heavy"):
                turns.append(1)
                clock[0] += job_s if len(turns) == 1 else 0
            fake = types.SimpleNamespace(time=lambda: clock[0], sleep=sleep)
            with mock.patch.object(P, "time", fake), mock.patch.object(P, "tick", tick), \
                    mock.patch.object(P, "stuck_jobs", lambda: {}), mock.patch.object(P, "diag_log", logs.append):
                with self.assertRaises(Stop):
                    P._loop("heavy")
            return [m for m in logs if "uyanış" in m]
        self.assertEqual(run(job_s=1088, suspend_s=0), [])
        self.assertEqual(len(run(job_s=0, suspend_s=9 * 3600)), 1)     # gerçek uyku hâlâ görülür

    def test_daily_run_spanning_todays_start_is_not_due_again(self):
        """25 Kas: 02:04'te elle başlayan koşu 04:21'de bitti, 03:30 penceresi yüzünden 1 dk sonra yeniden koştu."""
        cfg = {"enabled": "on", "interval_hours": 24, "start": "03:30"}
        ts = lambda d, h, m: datetime.datetime(2026, 11, d, h, m).timestamp()
        now = datetime.datetime(2026, 11, 25, 4, 23)
        spanned = {"last_start": ts(25, 2, 4), "last_end": ts(25, 4, 21), "last_ok": True}
        self.assertFalse(P.is_due(cfg, spanned, now))
        self.assertTrue(P.is_due(cfg, spanned, datetime.datetime(2026, 11, 26, 3, 30)))      # ertesi gün yine due
        before = {"last_start": ts(25, 2, 0), "last_end": ts(25, 2, 30), "last_ok": True}    # pencereden önce bitti: due
        self.assertTrue(P.is_due(cfg, before, now))
        stale = {"last_start": ts(25, 4, 0) - 86400 * 2, "last_end": ts(25, 4, 21), "last_ok": False}
        self.assertTrue(P.is_due(cfg, stale, now))                                          # başarısız koşu pencereyi karşılamaz

    def test_wake_gap_detects_suspend_only(self):
        self.assertEqual(P.wake_gap(1000, 1060), 0.0)           # normal tur
        self.assertEqual(P.wake_gap(1000, 1000 + 3 * 60), 0.0)  # sınırda: uyanış değil
        self.assertEqual(P.wake_gap(1000, 1000 + 9 * 3600), 9 * 3600)

    def test_stuck_jobs_reported(self):
        with mock.patch.dict(P._RUNNING, {"chat_backup": 1000.0, "host_probe": 9990.0}, clear=True):
            self.assertEqual(P.stuck_jobs(now=10000.0, after_s=3600), {"chat_backup": 9000.0})


if __name__ == "__main__":
    unittest.main()


def test_local_sources_review_io_jsonl_dahil():
    from claudeops import periodic as P
    src = [s for s in P._local_sources() if s[1] == os.path.join("local", "claude-reviews")]
    assert src and src[0][0].endswith(os.sep + "reviews") and src[0][2] == "text"
    assert P._group_of(src[0][1]) == "claude"


class UsageRefreshJobTest(_Tmp):
    def test_default_on_5_minutes_and_runs_shared_refresh(self):
        P.set_config("usage_refresh", {"enabled": "on"})
        cfg = P.load_config()["usage_refresh"]
        self.assertTrue(P._is_on(cfg["enabled"]))
        self.assertAlmostEqual(float(cfg["interval_hours"]) * 60, 5.0, places=2)
        calls = []
        fake = types.SimpleNamespace(usage_refresh=lambda source="": calls.append(source) or
                                     {"providers": {"agy": {"supported": True, "available": True}, "copilot": {"supported": True, "available": False}}})
        with mock.patch.dict("sys.modules", {"claudeops.commands.web": fake}), mock.patch("claudeops.commands.web", fake, create=True):
            r = P.run_usage_refresh({}, True, {})
            self.assertEqual(P.run_usage_refresh({}, False, {})["applied"], False)
        self.assertEqual(calls, ["periodic"])
        self.assertTrue(r["ok"])
        self.assertIn("1 okundu", r["msg"])
        self.assertIn("copilot", r["msg"])

    def test_builtin_default_without_stored_config_is_on(self):
        os.remove(P.CONFIG_JSON) if os.path.exists(P.CONFIG_JSON) else None
        self.assertTrue(P._is_on(P.load_config()["usage_refresh"]["enabled"]))


def test_redact_cli_anahtar_siniflari():
    g = "AIza" + "A" * 35
    for tok in ("github_pat_" + "a1B2" * 8, "sk-proj-" + "x" * 30, g, "xoxb-1234567890-abc", "hf_" + "a" * 34, "npm_" + "a" * 36):
        out, n = P.redact("anahtar " + tok + " son")
        assert tok not in out and n >= 1, tok


class RedactPrivateKeyTest(unittest.TestCase):
    """END'i olmayan `BEGIN PRIVATE KEY` dosyanın sonuna kadar her şeyi siliyordu: kesik anahtar gövdesi maskelenir, sonrası korunur."""

    BEGIN = "-----BEGIN RSA PRIVATE KEY-----"
    END = "-----END RSA PRIVATE KEY-----"
    B = ["MIIEowIBAAKCAQEA" + c * 48 for c in "QRST"]          # 64 karakterlik gövde satırları

    def check(self, text, keep=(), body=None):
        out, n = P.redact(text)
        self.assertGreaterEqual(n, 1, text[:200])
        self.assertNotIn(self.BEGIN, out)
        for b in self.B if body is None else body:
            self.assertNotIn(b[:20], out)
            self.assertNotIn(b[-20:], out)
        for k in keep:
            self.assertIn(k, out)
        return out

    def test_mention_keeps_rest_of_file(self):
        rest = "\nkural: anahtar yazma\n" + "".join(f'{{"n": {i}, "text": "normal satir"}}\n' for i in range(500))
        out = self.check("grep '" + self.BEGIN + "' bulursa dur" + rest, keep=["bulursa dur", rest], body=[])
        self.assertLess(len(out), len(rest) + 200)

    def test_truncated_key_body_masked_and_text_kept(self):
        self.check(self.BEGIN + "\n" + "\n".join(self.B) + "\nMIIkisa9\nsonraki paragraf duruyor\n", keep=["\nsonraki paragraf duruyor\n"], body=self.B + ["MIIkisa9"])
        self.check(self.BEGIN + "\r\n" + "\r\n".join(self.B) + "\r\n\r\nsonraki paragraf", keep=["sonraki paragraf"])
        self.check(self.BEGIN + "\n" + self.B[0] + "\n" + self.B[1][:30], body=[self.B[0], self.B[1][:30]])
        self.check(self.BEGIN + "\n" + self.B[0] + "...", body=self.B[:1])

    def test_truncated_encrypted_key_headers(self):
        self.check(self.BEGIN + "\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,ABCDEF0123456789\n\n" + "\n".join(self.B) + "\nson not", keep=["son not"])

    def test_truncated_key_in_jsonl_records(self):
        for level in (1, 2):                                   # tek ve iç içe JSON kaçışı
            body = self.BEGIN + "\n" + "\n".join(self.B)
            for _ in range(level - 1):
                body = json.dumps({"stdout": body})
            rec = json.dumps({"content": body, "sourceToolAssistantUUID": "x1", "timestamp": "2026-12-22"})
            nxt = json.dumps({"type": "user", "text": "sonraki kayit"})
            out = self.check(rec + "\n" + nxt + "\n", keep=["\n" + nxt + "\n", '"sourceToolAssistantUUID": "x1", "timestamp": "2026-12-22"}'])
            json.loads(out.splitlines()[0])                    # kayıt hâlâ geçerli JSON

    def test_truncated_key_with_line_prefixes_and_escapes(self):
        lines = [self.BEGIN] + self.B
        for text in ("\n".join(f"{i:6d}\t{x}" for i, x in enumerate(lines, 1)),
                     "\n".join(f"{i:6d}→{x}" for i, x in enumerate(lines, 1)),
                     "\n".join("> " + x for x in lines), "\n".join("-" + x for x in lines),
                     "\n".join("    " + x for x in lines), "\n".join("\x1b[0m# " + x for x in lines),
                     "\n".join(f'"{x}\\n"' for x in lines), "\n".join(f'    "{x}",' for x in lines),
                     " ".join(lines)):
            for t in (text, json.dumps({"c": text}), json.dumps({"c": json.dumps({"d": text})})):
                self.check(t + "\nnormal metin", keep=["normal metin"])
        slashed = [x[:20] + "\\/ab\\u003d" + x[20:] for x in self.B]
        self.check("\\n".join([self.BEGIN] + slashed) + '", "k": 1}', keep=['"k": 1}'], body=slashed)

    def test_complete_key_masked_as_before(self):
        for sep in ("\n", "\\n", "\\\\n"):
            out, n = P.redact("a " + sep.join([self.BEGIN, *self.B, "garip satir!", self.END]) + " z")
            self.assertEqual((out, n), ("a " + P._REDACT + " z", 1))

    def test_end_in_another_record_does_not_swallow_records_between(self):
        mid = '{"text": "arada kalan kayit"}'
        self.check('{"t": "' + self.BEGIN + '"}\n' + mid + '\n{"t": "' + self.END + '"}\n', keep=[mid], body=[])

    def test_every_line_in_its_own_jsonl_record(self):
        """Ayrı kayıtlardaki gövde satırları (END'li, END'siz, uzun üst veriyle, kısa artık satırla): `\n{` sınırı maskeyi durdurmaz."""
        tail = "Zx9kisaArtik=="
        body = self.B + [tail]
        pad = {"uuid": "0f0e0d0c-1111-2222-3333-444455556666", "note": "olagan metin " * 60}
        for lines in ([self.BEGIN] + body + [self.END], [self.BEGIN] + body):
            for wrap in (lambda x: {"line": x}, lambda x: {"type": "log", "line": x, "ts": "2026-12-22T10:00:01Z"},
                         lambda x: {**pad, "line": x}, lambda x: {"o": json.dumps({"stdout": x + "\n"}), **pad}):
                recs = [json.dumps(wrap(x)) for x in lines]
                out = self.check("\n".join(recs) + '\n{"text": "sonraki kayit"}\n', keep=['{"text": "sonraki kayit"}\n'], body=body)
                got = [json.loads(x) for x in out.splitlines()]            # her kayıt geçerli JSON, üst veri yerinde
                self.assertEqual(len(got), len(recs) + 1)
                for g, x in zip(got, lines):
                    self.assertEqual({k: v for k, v in g.items() if k not in ("line", "o")},
                                     {k: v for k, v in wrap(x).items() if k not in ("line", "o")})

    def test_long_line_prefixes(self):
        pre = "2026-12-22T10:00:0{}.123456Z sunucu-adi-uzun-01 cok-uzun-servis-adi[12345]: INFO kaynak=yapilandirma "
        self.assertGreater(len(pre), 48)
        for with_end in (True, False):
            for p in (pre, "+" + pre, "- " + pre):
                lines = [self.BEGIN] + self.B + ["Zx9kisaArtik=="] + ([self.END] if with_end else [])
                text = "\n".join(p.format(i) + x for i, x in enumerate(lines)) + "\n" + p.format(9) + "islem bitti\n"
                for t in (text, json.dumps({"c": text}), json.dumps({"c": json.dumps({"d": text})})):
                    self.check(t, keep=["islem bitti"], body=self.B + ["Zx9kisaArtik=="])

    def test_blank_lines_lists_and_br(self):
        lines = [self.BEGIN] + self.B
        for text in ("\n\n".join(lines), "\n".join("- " + x for x in lines), "\n".join(f"{i}. {x}" for i, x in enumerate(lines, 1)),
                     "<br>".join(lines), "<br/>\n".join(lines), "\n".join("+" + x for x in lines),
                     "\n".join("* `" + x + "`" for x in lines), json.dumps(lines), json.dumps(lines, indent=2)):
            for t in (text, json.dumps({"c": text})):
                self.check(t + "\nnormal metin", keep=["normal metin"])

    def test_text_after_mention_or_truncated_key_is_kept(self):
        rest = ("\nyol /home/kullanici/work/projects/tmp/claudeops/py/claudeops/periodic\nsha256 " + "0a1b2c3d" * 8 +
                "\ntoolu_01AbCdEfGhIjKlMnOpQrStUv\nsourceToolAssistantUUID tamam\n") * 20
        self.check("metin " + self.BEGIN + " geciyor" + rest, keep=[rest], body=[])
        self.check(self.BEGIN + "\n" + "\n".join(self.B) + "\n\nnot: kesildi" + rest, keep=["not: kesildi" + rest])
        far = "normal satir burada\n" * 5000
        self.check(self.BEGIN + "\nx\n" + far + self.END, keep=[far], body=[])

    def test_key_longer_than_near_window(self):
        """Kayıt başına ~1 KB üst veri: 80 satırlık anahtar 32 KiB'yi aşar, pencere gövdeyle birlikte kayar."""
        import base64
        import random
        rnd = random.Random(7)
        body = [base64.b64encode(bytes(rnd.randrange(256) for _ in range(48))).decode() for _ in range(80)]
        recs = [json.dumps({"m": "olagan " * 150, "line": x}) for x in [self.BEGIN] + body + [self.END]]
        self.check("\n".join(recs), body=body)

    def test_pgp_private_key_block(self):
        b, e = "-----BEGIN PGP PRIVATE KEY BLOCK-----", "-----END PGP PRIVATE KEY BLOCK-----"
        head = "\nVersion: GnuPG v2\nComment: https://ornek.invalid/anahtar (test)\n\n"
        for body in (b + head + "\n".join(self.B) + "\n=aB3d\n" + e, b + head + "\n".join(self.B) + "\n"):
            for text in (body, json.dumps({"c": body})):
                out, n = P.redact(text + "\nnormal metin")
                self.assertGreaterEqual(n, 1)
                self.assertNotIn("PRIVATE KEY BLOCK-----\n", out)
                for line in self.B:
                    self.assertNotIn(line[:20], out)
                    self.assertNotIn(line[-20:], out)
                self.assertIn("normal metin", out)

    def test_short_body_pieces(self):
        """40 karakterden kısa parçalar: ayrı JSONL kayıtlarında ya da dar sarılmış (arada çok kısa satır), END yok."""
        import base64
        import random
        rnd = random.Random(11)
        whole = [base64.b64encode(bytes(rnd.randrange(256) for _ in range(48))).decode() for _ in range(4)]
        pieces = [x[i:i + 32] for x in whole for i in (0, 32)]
        recs = "\n".join(json.dumps({"line": x}) for x in [self.BEGIN] + pieces)
        self.check(recs + '\n{"text": "sonraki kayit"}\n', keep=['{"text": "sonraki kayit"}'], body=pieces)
        wrapped = [y for x in whole for y in (x[:30], x[30:60], x[60:])]
        self.check(self.BEGIN + "\n" + "\n".join(wrapped) + "\nson not", keep=["son not"],
                   body=[y for y in wrapped if len(y) >= 16])

    def test_long_signatures_do_not_chain_the_window(self):
        sig = "Ab3/" * 100
        recs = "".join(json.dumps({"t": "olagan metin " * 300, "signature": sig}) + "\n" for _ in range(100))
        out, _ = P.redact('{"t": "' + self.BEGIN + '"}\n' + recs)
        self.assertGreater(out.count(sig), 85)

    def test_large_input_is_linear(self):
        import time
        rec = json.dumps({"t": "olagan metin " * 100, "s": "Ab3/" * 100, "k": self.BEGIN + "\n" + "\n".join(self.B)}) + "\n"
        t0 = time.process_time()
        P.redact(rec * 2500 + "A" * 1_000_000 + self.BEGIN + "\\" * 1_000_000 + "aB1" * 300_000)
        self.assertLess(time.process_time() - t0, 20)

    def test_many_mentions_stay_fast(self):
        import time
        t0 = time.time()
        P.redact(("x" * 3000 + self.BEGIN + " y\n") * 300 + ("\\\\" * 50 + "n" + "A" * 16) * 500)
        self.assertLess(time.time() - t0, 10)


def test_maske_surumu_degisince_imzalar_duser():
    m = {"/x/a.jsonl": "1:2", P._DEST_PFX + "d/a": "5", P._MASKVER_KEY: "eski"}
    st = {"chat_backup": {"manifest": m}}
    cfg = dict(P.DEFAULT_CHAT_BACKUP, dump_db=False, raw_remote="", enabled="on")
    seen = {}
    def fake_plan(c, man):
        seen.update(man)
        return {"repo": "", "seen": 0, "changed": [], "marks": {}}
    with mock.patch.object(P, "plan_chat_backup", fake_plan), mock.patch.object(P, "_local_sources", lambda: []):
        try:
            P.run_chat_backup(cfg, False, st)
        except Exception:
            pass
    assert "/x/a.jsonl" not in seen and P._DEST_PFX + "d/a" in seen


class BrokenConfigTest(_Tmp):
    """Bozuk `periodic.json` varsayılana düşüyordu: `disk_clean` (öntanımlı AÇIK) koşuyor, ilk ayar yazımı dosyayı eziyordu."""

    def setUp(self):
        super().setUp()
        self.sent, self.ran = [], []
        fake = types.SimpleNamespace(notify_phone=lambda m, **k: self.sent.append(m) or True)
        for p in (mock.patch.dict("sys.modules", {"claudeops.commands.web_steward": fake}),
                  mock.patch("claudeops.commands.web_steward", fake, create=True),
                  mock.patch.dict(P.JOBS, {n: P.Job(n, j.defaults, self._runner(n)) for n, j in P.JOBS.items()}),
                  mock.patch.object(P._metrics_push, "push_job", lambda *a, **k: None)):
            p.start()
            self.addCleanup(p.stop)
        getattr(P, "_CONFIG_ALERT", {}).clear()

    def _runner(self, name):
        return lambda cfg, apply, state: self.ran.append(name) or {"ok": True, "msg": "x"}

    BAD = (b'{"jobs": {"disk_clean": {"enabled": "off"}', b"", b"[]", b"null", b'{"jobs": []}', b'{"jobs": null}', b'{"custom": 3}',
           b'{"jobs": {"disk_clean": "off"}}', b"\xff\xfe{}")

    def each(self):
        for raw in self.BAD:
            with open(P.CONFIG_JSON, "wb") as f:
                f.write(raw)
            with self.subTest(raw=raw):
                yield raw

    def test_no_job_runs(self):
        for _ in self.each():
            self.assertEqual(P.tick(D(2026, 12, 22, 12, 0)), [])
            r = P.run_job("disk_clean")
            self.assertFalse(r["ok"])
            self.assertEqual(self.ran, [])
        self.assertEqual(len(self.sent), 1)                                # bir uyarı, dakikada bir değil

    def test_writes_refused_file_untouched(self):
        for raw in self.each():
            for act in ({"action": "set", "id": "chat_backup", "fields": {"enabled": "on"}},
                        {"action": "add", "id": "yeni", "fields": {"command": "true"}}, {"action": "remove", "id": "yeni"}):
                r = P.api_action(act)
                self.assertFalse(r["ok"])
                self.assertIn("periodic.json", r["error"])
            with open(P.CONFIG_JSON, "rb") as f:
                self.assertEqual(f.read(), raw)

    def test_unreadable_is_not_missing(self):
        real = open

        def denied(path, *a, **k):
            if path == P.CONFIG_JSON:
                raise PermissionError(13, "izin yok")
            return real(path, *a, **k)
        with mock.patch("builtins.open", denied):
            self.assertEqual(P.tick(D(2026, 12, 22, 12, 0)), [])
            self.assertFalse(P.api_action({"action": "set", "id": "chat_backup", "fields": {"enabled": "on"}})["ok"])
        self.assertEqual(self.ran, [])

    def test_status_views_survive_and_cli_reports(self):
        from claudeops.commands import periodic_cmd
        for _ in self.each():
            ov = P.overview()
            self.assertEqual((ov["ok"], ov["jobs"]), (False, {}))
            self.assertFalse(P.disk_summary()["enabled"])
            with mock.patch("builtins.print") as pr:
                self.assertEqual(periodic_cmd.run(types.SimpleNamespace(pcmd="list")), 1)
            self.assertIn("periodic.json", pr.call_args[0][0])

    def test_missing_file_still_means_defaults(self):
        os.remove(P.CONFIG_JSON)
        self.assertTrue(P._is_on(P.load_config()["disk_clean"]["enabled"]))
        self.assertTrue(P.api_action({"action": "set", "id": "disk_clean", "fields": {"enabled": "off"}})["ok"])


class TmpCleanupRegressionTest(unittest.TestCase):
    """21 Kas: _Tmp.setUp mkdtemp dizinini silmiyordu (2 günde 23.466 dizin, 5,8 GB /tmp). Temizlik tamamlanınca dizin kalmamalı."""

    def test_tmp_dir_removed_after_cleanup(self):
        class _Probe(_Tmp):
            def runTest(self):
                pass

        probe = _Probe()
        res = unittest.TestResult()
        probe.run(res)
        self.assertTrue(res.wasSuccessful())
        self.assertFalse(os.path.exists(probe.d), probe.d)


def test_local_sources_guncel_reviewer_koku_icerir():
    from claudeops import periodic, steward
    roots = [t[0] for t in periodic._local_sources()]
    assert steward.paths_for("reviewer").reviews in roots
