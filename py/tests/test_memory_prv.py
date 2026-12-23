"""memory-backup -prv kipi: hafıza ana repoya girmez, kişisel <ad>-prv'ye (yeni gitdir + iki remote) gider. Gerçek git, sahte gh/glab + yerel bare remote'lar."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from unittest import mock

from claudeops.commands import memory_backup as mb


def git(*a, cwd=None):
    return subprocess.run(["git", *a], cwd=cwd, capture_output=True, text=True, check=True).stdout


class Env(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.t, ignore_errors=True)
        self.home = os.path.join(self.t, "home")
        self.remotes = os.path.join(self.t, "remotes")
        os.makedirs(self.remotes)
        self.proj_root = os.path.join(self.home, ".claude", "projects")
        self.created = []
        self.existing = set()
        self.vis = {}                    # tür -> görünürlük; None = okunamaz
        p = mock.patch.object(mb, "_run", self.fake_run)
        p.start(); self.addCleanup(p.stop)
        p = mock.patch.object(mb, "CREATED_LOG", os.path.join(self.t, "created.log"))
        p.start(); self.addCleanup(p.stop)
        p = mock.patch.object(mb.os.path, "expanduser", lambda x: x.replace("~", self.home))
        p.start(); self.addCleanup(p.stop)

    def bare(self, kind, name):
        d = os.path.join(self.remotes, kind, name + ".git")
        if not os.path.isdir(d):
            subprocess.run(["git", "init", "-q", "--bare", "-b", "main", d], check=True)
        return d

    def fake_run(self, argv, cwd=None, timeout=60):
        if argv[0] in ("gh", "glab") and argv[1:3] == ["repo", "view"]:
            kind = "github" if argv[0] == "gh" else "gitlab"
            known = argv[3] in self.existing or os.path.isdir(os.path.join(self.remotes, kind, argv[3].split("/")[-1] + ".git"))
            vis = self.vis.get(kind, "PRIVATE" if kind == "github" else "private")
            return (0, json.dumps({"name": "x", **({"visibility": vis} if vis else {})})) if known else (1, "")
        if argv[0] in ("gh", "glab") and argv[1] == "api":
            return 0, "mfyuce"
        if argv[0] in ("gh", "glab") and argv[1:3] == ["repo", "create"]:
            kind = "github" if argv[0] == "gh" else "gitlab"
            name = argv[3].split("/")[-1]
            self.bare(kind, name)
            self.created.append((kind, name, "--private" in argv))
            return 0, ""
        argv = [a.replace("git@github.com:mfyuce/", "file://" + os.path.join(self.remotes, "github") + "/")
                 .replace("git@gitlab.com:mfyuce/", "file://" + os.path.join(self.remotes, "gitlab") + "/") for a in argv]
        try:
            p = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, timeout=timeout,
                               env={**os.environ, "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"})
            out = p.stdout or ""
            if "get-url" in argv:
                for kind, host in (("github", "github.com"), ("gitlab", "gitlab.com")):
                    out = out.replace("file://" + os.path.join(self.remotes, kind) + "/", f"git@{host}:mfyuce/")
            return p.returncode, out
        except (OSError, subprocess.SubprocessError):
            return 127, ""

    def project(self, name, files=None, remote=None, tracked_memory=False):
        cwd = os.path.join(self.t, "work", name)
        os.makedirs(cwd)
        git("init", "-q", "-b", "main", cwd=cwd)
        if remote:
            git("remote", "add", "origin", remote, cwd=cwd)
        if tracked_memory:
            os.makedirs(os.path.join(cwd, "memory"))
            for f, text in (tracked_memory if isinstance(tracked_memory, dict) else {"a.md": "old"}).items():
                os.makedirs(os.path.dirname(os.path.join(cwd, "memory", f)), exist_ok=True)
                open(os.path.join(cwd, "memory", f), "w").write(text)
            git("add", "memory", cwd=cwd)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "old"], cwd=cwd, check=True)
        enc = cwd.replace("/", "-")
        pd = os.path.join(self.proj_root, enc)
        os.makedirs(os.path.join(pd, "memory"))
        for f, text in (files or {"a.md": "fact a"}).items():
            open(os.path.join(pd, "memory", f), "w").write(text)
        open(os.path.join(pd, "s.jsonl"), "w").write(json.dumps({"cwd": cwd}) + "\n")
        return cwd, name

    def roster(self, *cwds):
        return {os.path.realpath(c): os.path.basename(c) for c in cwds}

    def marks(self, *cwds):
        return {os.path.basename(c): "on" for c in cwds}


class Plan(Env):
    def test_new_project_plans_creation_exclude_and_files(self):
        cwd, _ = self.project("alpha")
        ents, _ = mb.run_prv(self.proj_root, False, [], self.roster(cwd), self.marks(cwd))
        e = ents[0]
        self.assertEqual(e["status"], "ok")
        self.assertEqual(e["prv_state"], "yeni")
        self.assertIn("exclude /memory/", e["actions"])
        self.assertEqual([(k, n, ex) for k, n, ex in e["creates"]], [("github", "alpha-prv", False), ("gitlab", "alpha-prv", False)])
        self.assertEqual(self.created, [])                         # dry-run: hiçbir şey oluşturulmaz
        self.assertFalse(os.path.exists(mb.gitdir_of("alpha")))
        self.assertFalse(os.path.exists(os.path.join(cwd, "memory")))

    def test_not_in_roster_skipped(self):
        cwd, _ = self.project("beta")
        ents, _ = mb.run_prv(self.proj_root, False, [], {}, {})
        self.assertEqual(ents[0]["reason"], "roster dışı")

    def test_secret_skips_and_reports(self):
        cwd, _ = self.project("gamma", {"x.md": "password=hunter2xx"})
        ents, _ = mb.run_prv(self.proj_root, False, [], self.roster(cwd), self.marks(cwd))
        self.assertIn("sır taraması", ents[0]["reason"])

    def test_company_remote_marked_never_pushed_to(self):
        cwd, _ = self.project("corp", remote="git@git.corp.example:team/corp.git")
        ents, _ = mb.run_prv(self.proj_root, False, [], self.roster(cwd), self.marks(cwd))
        self.assertTrue(ents[0]["company"])
        self.assertEqual(ents[0]["status"], "ok")

    def test_name_collision_second_skipped(self):
        a, _ = self.project("dup")
        # ikinci repo aynı ada (farklı üst dizin)
        cwd2 = os.path.join(self.t, "other", "dup")
        os.makedirs(cwd2); git("init", "-q", "-b", "main", cwd=cwd2)
        pd = os.path.join(self.proj_root, cwd2.replace("/", "-"), "memory")
        os.makedirs(pd); open(os.path.join(pd, "b.md"), "w").write("b")
        open(os.path.join(os.path.dirname(pd), "s.jsonl"), "w").write(json.dumps({"cwd": cwd2}) + "\n")
        ents, _ = mb.run_prv(self.proj_root, False, [], self.roster(a, cwd2), self.marks(a, cwd2))
        st = sorted(e["status"] for e in ents)
        self.assertEqual(st, ["ok", "skip"])
        self.assertIn("ad çakışması", [e for e in ents if e["status"] == "skip"][0]["reason"])

    def test_slug_and_gitlab_only(self):
        self.assertEqual(mb.slug("MIS 233 Web"), "MIS-233-Web")
        self.assertEqual(mb.targets_for("iggy"), ("gitlab",))
        self.assertEqual(mb.targets_for("x"), ("origin", "gitlab"))


class Visibility(Env):
    """13 Kas sahip revizyonu: -prv YALNIZ public repo ya da 'public olacak' işaretli proje için; private repoda hafıza kalır, DOKUNULMAZ."""

    def vis_run(self, vis):
        base = self.fake_run

        def run(argv, cwd=None, timeout=60):
            if argv[0] == "gh" and argv[1:3] == ["repo", "view"] and "--json" in argv and "visibility" in argv \
                    and not argv[3].endswith("-prv"):
                return (0, json.dumps({"visibility": vis})) if vis else (1, "")
            return base(argv, cwd, timeout)
        return mock.patch.object(mb, "_run", run)

    def test_private_remote_untouched_not_flagged(self):
        cwd, _ = self.project("priv", remote="git@github.com:mfyuce/priv.git", tracked_memory=True)
        with self.vis_run("PRIVATE"):
            ents, _ = mb.run_prv(self.proj_root, True, [], self.roster(cwd), {})
        self.assertEqual(ents[0]["status"], "private")
        self.assertEqual(self.created, [])
        self.assertEqual(git("ls-files", "memory", cwd=cwd).strip(), "memory/a.md")        # git rm --cached YAPILMADI
        self.assertFalse(os.path.exists(mb.gitdir_of("priv")))

    def test_public_remote_gets_prv(self):
        cwd, _ = self.project("pub", remote="git@github.com:mfyuce/pub.git")
        with self.vis_run("PUBLIC"):
            ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), {})
        self.assertEqual(failed, 0, ents[0].get("result"))
        self.assertEqual(ents[0]["why"], "public repo")
        self.assertEqual(sorted(k for k, _, _ in self.created), ["github", "gitlab"])

    def test_unverifiable_visibility_skips(self):
        cwd, _ = self.project("unk", remote="git@github.com:mfyuce/unk.git")
        with self.vis_run(None):
            ents, _ = mb.run_prv(self.proj_root, False, [], self.roster(cwd), {})
        self.assertIn("doğrulanamadı", ents[0]["reason"])

    def test_no_remote_and_company_are_private_no_action(self):
        a, _ = self.project("local_only")
        b, _ = self.project("corp", remote="git@git.corp.example:t/corp.git")
        ents, _ = mb.run_prv(self.proj_root, False, [], self.roster(a, b), {})
        self.assertEqual([e["status"] for e in ents], ["private", "private"])

    def test_flagged_private_repo_gets_prv_with_custom_name(self):
        cwd, _ = self.project("v1", remote="git@github.com:mfyuce/v1.git")
        with self.vis_run("PRIVATE"):
            ents, failed = mb.run_prv(self.proj_root, True, [], {os.path.realpath(cwd): "mecdtfl"}, {"mecdtfl": "mecdtfl-prv"})
        self.assertEqual(failed, 0, ents[0].get("result"))
        self.assertEqual(ents[0]["name"], "mecdtfl")
        self.assertEqual(ents[0]["why"], "public olacak işareti")
        self.assertEqual(sorted(n for _, n, _ in self.created), ["mecdtfl-prv", "mecdtfl-prv"])

    def test_mark_cli_roundtrip(self):
        from claudeops import settings
        saved = {}
        with mock.patch.object(settings, "save_settings", side_effect=lambda p: saved.update(p)):
            mb.run(mock.Mock(mark_public="mecdtfl=mecdtfl-prv", unmark_public="", apply=False, dry_run=False, only="", legacy_repo=False))
            self.assertEqual(saved["memory_prv_public"], {"mecdtfl": "mecdtfl-prv"})
            mb.run(mock.Mock(mark_public="", unmark_public="mecdtfl", apply=False, dry_run=False, only="", legacy_repo=False))
            self.assertEqual(saved["memory_prv_public"], {"mecdtfl": ""})


class Apply(Env):
    def test_apply_creates_repos_untracks_and_pushes_both(self):
        cwd, _ = self.project("alpha", tracked_memory=True)
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        self.assertEqual(failed, 0, ents[0].get("result"))
        self.assertEqual(sorted(self.created), [("github", "alpha-prv", True), ("gitlab", "alpha-prv", True)])
        # ana repo: memory takip dışı + exclude'da; ana repo geçmişine yeni memory dosyası GİRMEDİ
        self.assertEqual(git("ls-files", "memory", cwd=cwd).strip(), "")
        self.assertIn("/memory/", open(os.path.join(cwd, ".git", "info", "exclude")).read())
        self.assertEqual(git("status", "--porcelain", cwd=cwd).strip(), "")
        # -prv: iki remote'ta a.md + README var
        for kind in ("github", "gitlab"):
            files = git("--git-dir", os.path.join(self.remotes, kind, "alpha-prv.git"), "ls-tree", "-r", "--name-only", "main").split()
            self.assertIn("memory/a.md", files)
            self.assertIn("memory/README.md", files)
        self.assertTrue(os.path.isfile(mb.CREATED_LOG))

    def test_second_apply_is_noop(self):
        cwd, _ = self.project("alpha")
        mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        before = len(self.created)
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        self.assertEqual(failed, 0)
        self.assertEqual(len(self.created), before)
        self.assertEqual(ents[0]["prv_state"], "var")
        self.assertEqual(ents[0].get("result"), "değişiklik yok")

    def test_existing_remote_repo_is_not_recreated_history_kept(self):
        cwd, _ = self.project("delta")
        for kind in ("github", "gitlab"):
            d = self.bare(kind, "delta-prv")
            seed = os.path.join(self.t, "seed_" + kind)
            subprocess.run(["git", "clone", "-q", d, seed], check=True, capture_output=True)
            open(os.path.join(seed, "keep.txt"), "w").write("k")
            git("add", "keep.txt", cwd=seed)
            # sabit tarih: iki remote AYNI commit'i taşır (saniye sınırında hash ayrışıp gitlab push'u reddettiriyordu)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "seed"], cwd=seed, check=True,
                           env={**os.environ, "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z", "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z"})
            git("push", "-q", "origin", "HEAD:main", cwd=seed)
        self.existing = {"mfyuce/delta-prv"}
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        self.assertEqual(failed, 0, ents[0].get("result"))
        self.assertEqual(self.created, [])
        files = git("--git-dir", os.path.join(self.remotes, "github", "delta-prv.git"), "ls-tree", "-r", "--name-only", "main").split()
        self.assertIn("keep.txt", files)                      # eski geçmiş korundu
        self.assertIn("memory/a.md", files)

    def test_existing_prv_not_private_is_never_pushed(self):
        cwd, _ = self.project("acik")
        for kind in ("github", "gitlab"):
            self.bare(kind, "acik-prv")
        self.existing = {"mfyuce/acik-prv"}
        head = lambda kind: subprocess.run(["git", "--git-dir", os.path.join(self.remotes, kind, "acik-prv.git"), "rev-parse", "-q", "--verify",
                                            "main"], capture_output=True, text=True).stdout.strip()
        for vis in ({"github": "PUBLIC", "gitlab": "public"}, {"github": "INTERNAL", "gitlab": "internal"}, {"github": None, "gitlab": None}):
            self.vis = vis                                    # ilk tur yeni gitdir, sonrakiler var olan gitdir
            ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
            self.assertEqual(failed, 1, ents[0])
            self.assertIn("private doğrulanamadı", ents[0]["result"])
            self.assertEqual((head("github"), head("gitlab")), ("", ""))
        self.vis = {"github": "PUBLIC"}                       # yalnız biri private: ona gider, sonuç yine HATA
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        self.assertEqual((failed, head("github"), bool(head("gitlab"))), (1, "", True))
        self.vis = {}
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        self.assertEqual((failed, bool(head("github"))), (0, True), ents[0])

    def test_company_repo_untrack_not_pushed(self):
        corp = os.path.join(self.t, "corp_remote.git")
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", corp], check=True)
        cwd, _ = self.project("corp", remote="git@git.corp.example:team/corp.git", tracked_memory=True)
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        self.assertEqual(failed, 0, ents[0].get("result"))
        self.assertIn("şirket repo", ents[0]["result"])
        self.assertEqual(git("remote", "get-url", "origin", cwd=cwd).strip(), "git@git.corp.example:team/corp.git")

    def test_iggy_gitlab_only(self):
        cwd, _ = self.project("iggy")
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        self.assertEqual(failed, 0, ents[0].get("result"))
        self.assertEqual([k for k, _, _ in self.created], ["gitlab"])
        self.assertNotIn("origin", git("--git-dir", mb.gitdir_of("iggy"), "remote").split())


class RealSourceDir(Env):
    """Projenin KENDİ `memory/` kaynak klasörü hafıza kopyası sanılıp ana repodan çıkarılıyor ve itiliyordu."""

    def untouched(self, tracked):
        cwd, _ = self.project("src", tracked_memory=tracked)
        head = git("rev-parse", "HEAD", cwd=cwd)
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        self.assertEqual((ents[0]["status"], failed), ("skip", 0))
        self.assertIn("sahibe bildir", ents[0]["reason"])
        self.assertEqual(git("rev-parse", "HEAD", cwd=cwd), head)
        self.assertEqual(git("status", "--porcelain", cwd=cwd), "")
        self.assertEqual(set(git("ls-files", "-z", "memory", cwd=cwd).split("\0")) - {""}, {"memory/" + f for f in tracked})
        self.assertNotIn("memory", open(os.path.join(cwd, ".git", "info", "exclude")).read())
        self.assertEqual(self.created, [])
        self.assertFalse(os.path.exists(mb.gitdir_of("src")))
        return ents[0]["reason"]

    def test_source_code_dir_untouched(self):
        self.assertIn("memory/pool.py", self.untouched({"pool.py": "x = 1", "a.md": "old"}))

    def test_unknown_md_subdir_or_foreign_readme_untouched(self):
        for t in ({"tasarım.md": "belge"}, {"a.md": "old", "sub/a.md": "x"}, {"README.md": "# Bellek modülü"}):
            with self.subTest(t=t):
                self.setUp()
                self.untouched(t)

    def test_copy_with_our_readme_is_still_moved(self):
        for text in (mb.README_TEXT.format(src="/x"), mb.PRV_README.format(name="copy", src="/x")):
            with self.subTest(text=text[:30]):
                self.setUp()
                cwd, _ = self.project("copy", tracked_memory={"a.md": "old", "README.md": text})
                ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
                self.assertEqual(failed, 0, ents[0].get("result") or ents[0]["reason"])
                self.assertEqual(git("ls-files", "memory", cwd=cwd), "")

    def test_deleted_memory_file_is_not_foreign(self):
        """Hafızadan silinen dosyanın eski yedek kopyası projeyi yabancı klasör yapmaz; elle dokunulmuşsa yapar."""
        def commit(cwd, msg):
            git("add", "memory", cwd=cwd)
            git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg, cwd=cwd)

        for hand_edited in (False, True):
            with self.subTest(hand_edited=hand_edited):
                self.setUp()
                cwd, _ = self.project("copy", tracked_memory={"a.md": "old"})
                open(os.path.join(cwd, "memory", "silinen.md"), "w").write("eski not")
                commit(cwd, mb.BACKUP_MSG)
                if hand_edited:
                    open(os.path.join(cwd, "memory", "silinen.md"), "w").write("elle")
                    commit(cwd, "elle düzenleme")
                ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
                if hand_edited:
                    self.assertEqual(ents[0].get("foreign"), ["memory/silinen.md"])
                else:
                    self.assertEqual(failed, 0, ents[0].get("result") or ents[0]["reason"])
                    self.assertEqual(git("ls-files", "memory", cwd=cwd), "")
                    self.assertTrue(os.path.isfile(os.path.join(cwd, "memory", "silinen.md")))   # diskte kalır

    def test_periodic_summary_names_the_project(self):
        from claudeops import periodic as P
        ents = [{"status": "skip", "proj": "-x", "roster_name": "src", "reason": "…, sahibe bildir", "foreign": ["memory/pool.py"]}]
        with mock.patch.object(mb, "run_prv", return_value=(ents, 0)):
            self.assertIn("(yedeklenmedi): src", P.run_memory_prv({}, True, {})["msg"])


class PrvRetry(Env):
    """-prv commit/push düşünce sonraki koşu, dosyalar kaynakla aynı diye "değişiklik yok, ok" diyordu."""

    def setUp(self):
        super().setUp()
        self.broken = lambda argv: False
        base = self.fake_run

        def run(argv, cwd=None, timeout=60):
            return (1, "") if self.broken(argv) else base(argv, cwd, timeout)
        p = mock.patch.object(mb, "_run", run)
        p.start(); self.addCleanup(p.stop)
        self.cwd, _ = self.project("alpha")

    def go(self, apply=True):
        ents, failed = mb.run_prv(self.proj_root, apply, [], self.roster(self.cwd), self.marks(self.cwd))
        return ents[0], failed

    def edit(self, text):
        open(os.path.join(self.proj_root, self.cwd.replace("/", "-"), "memory", "a.md"), "w").write(text)

    def remote_text(self, kind):
        return git("--git-dir", os.path.join(self.remotes, kind, "alpha-prv.git"), "show", "main:memory/a.md")

    def step_fails_then_recovers(self, step, first_run=False):
        if not first_run:
            self.go()
        self.edit("yeni bilgi")
        self.broken = lambda argv: argv[0] == "git" and argv[1].startswith("--git-dir") and step(argv)
        for _ in range(2):                                   # ikinci koşu da hatayı söyler
            ent, failed = self.go()
            self.assertEqual(failed, 1, ent["result"])
        self.broken = lambda argv: False
        ent, _ = self.go(apply=False)
        self.assertTrue(any("önceki koşudan" in a for a in ent["actions"]), ent["actions"])
        ent, failed = self.go()
        self.assertEqual(failed, 0, ent["result"])
        self.assertIn("yedeklendi", ent["result"])
        for kind in ("github", "gitlab"):
            self.assertEqual(self.remote_text(kind), "yeni bilgi")
        self.assertEqual(self.go()[0]["result"], "değişiklik yok")

    def test_push_failure_retried(self):
        self.step_fails_then_recovers(lambda a: a[2] == "push")

    def test_push_failure_on_one_remote_retried(self):
        self.step_fails_then_recovers(lambda a: a[2:4] == ["push", "gitlab"])

    def test_commit_and_add_failure_retried(self):
        self.step_fails_then_recovers(lambda a: a[2] == "commit")

    def test_add_failure_on_first_run_retried(self):
        self.step_fails_then_recovers(lambda a: a[2] == "add", first_run=True)

    def test_remote_ahead_is_not_an_error(self):
        self.go()
        seed = os.path.join(self.t, "other")
        for kind in ("github", "gitlab"):
            git("clone", "-q", os.path.join(self.remotes, kind, "alpha-prv.git"), seed + kind)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x"], cwd=seed + kind, check=True)
            git("push", "-q", "origin", "HEAD:main", cwd=seed + kind)
        ent, failed = self.go()
        self.assertEqual((failed, ent["result"]), (0, "değişiklik yok"))

    def test_other_files_in_shared_gitdir_are_not_committed(self):
        self.go()
        gd = mb.gitdir_of("alpha")
        open(os.path.join(self.cwd, "TODO.md"), "w").write("not")
        open(os.path.join(self.cwd, "memory", "arac.py"), "w").write("x")
        git("--git-dir", gd, "add", "TODO.md", cwd=self.cwd)
        self.assertEqual(self.go()[0]["result"], "değişiklik yok")
        self.assertEqual(git("--git-dir", gd, "ls-tree", "-r", "--name-only", "HEAD", cwd=self.cwd).split(), ["memory/README.md", "memory/a.md"])


class UntrackPush(Env):
    """Hafızayı public repodan kaldıran push'un sonucu yok sayılıyor, düşerse bir daha denenmiyordu."""

    def setUp(self):
        super().setUp()
        self.broken = lambda argv: False
        self.cwd, _ = self.project("pub", tracked_memory=True)
        for rn in ("origin", "gl"):
            d = self.bare("main", rn)
            git("remote", "add", rn, d, cwd=self.cwd)
            git("push", "-q", rn, "main", cwd=self.cwd)
        base = self.fake_run

        def run(argv, cwd=None, timeout=60):
            if self.broken(argv):
                return 1, ""
            if argv == ["git", "remote", "-v"]:              # yerel yol uzaklar şirket içi sayılmasın
                return 0, "".join(f"{n}\tgit@github.com:mfyuce/pub.git (push)\n" for n in ("origin", "gl"))
            return base(argv, cwd, timeout)
        p = mock.patch.object(mb, "_run", run)
        p.start(); self.addCleanup(p.stop)

    def go(self, apply=True):
        ents, failed = mb.run_prv(self.proj_root, apply, [], self.roster(self.cwd), self.marks(self.cwd))
        return ents[0], failed

    def public_files(self, rn):
        return git("--git-dir", os.path.join(self.remotes, "main", rn + ".git"), "ls-tree", "-r", "--name-only", "main").split()

    def commit(self, name):
        open(os.path.join(self.cwd, name), "w").write("x")
        git("add", name, cwd=self.cwd)
        git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", name, cwd=self.cwd)

    def test_failed_push_reported_every_run_then_retried(self):
        self.broken = lambda a: a[:3] == ["git", "push", "gl"]
        for _ in range(2):
            ent, failed = self.go()
            self.assertEqual(failed, 1, ent["result"])
            self.assertIn("gl: push", ent["result"])
        self.assertEqual(self.public_files("origin"), [])
        self.assertEqual(self.public_files("gl"), ["memory/a.md"])
        self.assertIn("a.md", git("--git-dir", mb.gitdir_of("pub"), "ls-tree", "-r", "--name-only", "HEAD"))    # yedek yine alındı
        self.commit("yerel.txt")                             # sahibin itmediği işi bu araç yayımlamaz
        self.broken = lambda a: False
        self.assertTrue(any("itilememiş untrack" in x for x in self.go(apply=False)[0]["actions"]))
        ent, failed = self.go()
        self.assertEqual(failed, 0, ent["result"])
        self.assertEqual(self.public_files("gl"), [])
        ent, failed = self.go()
        self.assertEqual((failed, ent["result"], ent["actions"]), (0, "değişiklik yok", []))

    def test_diverged_remote_stays_an_error(self):
        seed = os.path.join(self.t, "seed")
        git("clone", "-q", os.path.join(self.remotes, "main", "gl.git"), seed)
        git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "baska", cwd=seed)
        git("push", "-q", "origin", "main", cwd=seed)
        for _ in range(2):
            ent, failed = self.go()
            self.assertEqual(failed, 1, ent["result"])
            self.assertIn("uzakta hâlâ görünüyor (gl: push)", ent["result"])

    def test_failed_untrack_commit_is_retried(self):
        self.broken = lambda a: a[:2] == ["git", "commit"]
        for _ in range(2):
            self.assertEqual(self.go()[0]["result"], "HATA: untrack commit")
            self.assertEqual(git("status", "--porcelain", "--untracked-files=no", cwd=self.cwd), "")
        self.broken = lambda a: False
        ent, failed = self.go()
        self.assertEqual(failed, 0, ent["result"])
        self.assertEqual(self.public_files("origin") + self.public_files("gl"), [])

    def test_unpublished_branch_and_detached_head(self):
        git("checkout", "-q", "-b", "yerel-dal", cwd=self.cwd)
        self.assertEqual(self.go()[1], 0)
        self.assertEqual(git("--git-dir", os.path.join(self.remotes, "main", "gl.git"), "branch", "--format=%(refname:short)").split(), ["main"])
        git("checkout", "-q", "main", cwd=self.cwd)
        git("checkout", "-q", "--detach", cwd=self.cwd)
        ent, failed = self.go()
        self.assertEqual(failed, 1)
        self.assertIn("detached HEAD", ent["result"])
        self.assertEqual(git("ls-files", "memory", cwd=self.cwd).strip(), "memory/a.md")


class RemoteAhead(Env):
    """R4-5: başka makine aynı -prv'ye ittiyse yalnız memory/ değişikliği birleştirilir; force/ezme yok."""

    def go(self, cwd):
        ents, failed = mb.run_prv(self.proj_root, True, [], self.roster(cwd), self.marks(cwd))
        return ents[0].get("result", ""), failed

    def tip(self, kind, name):
        return git("--git-dir", os.path.join(self.remotes, kind, name + "-prv.git"), "rev-parse", "main").strip()

    def head(self, name):
        return git("--git-dir", mb.gitdir_of(name), "rev-parse", "HEAD").strip()

    def memfile(self, cwd, f, text):
        with open(os.path.join(self.proj_root, cwd.replace("/", "-"), "memory", f), "w") as fh:
            fh.write(text)

    def other_clone_commit(self, name, rel, text):
        """Başka makine: aynı -prv'ye iki uzakta da aynı commit'i iter."""
        d = tempfile.mkdtemp(dir=self.t)
        git("clone", "-q", os.path.join(self.remotes, "github", name + "-prv.git"), d)
        os.makedirs(os.path.dirname(os.path.join(d, rel)), exist_ok=True)
        with open(os.path.join(d, rel), "w") as fh:
            fh.write(text)
        git("add", rel, cwd=d)
        git("-c", "user.name=o", "-c", "user.email=o@o", "commit", "-qm", "other", cwd=d)
        git("push", "-q", "origin", "HEAD:main", cwd=d)
        git("push", "-q", os.path.join(self.remotes, "gitlab", name + "-prv.git"), "HEAD:main", cwd=d)
        return git("rev-parse", "HEAD", cwd=d).strip()

    def test_remote_ahead_in_memory_is_merged(self):
        cwd, _ = self.project("alpha")
        self.go(cwd)
        other = self.other_clone_commit("alpha", "memory/z.md", "baska makine")
        self.memfile(cwd, "b.md", "fact b")
        res, failed = self.go(cwd)
        self.assertEqual(failed, 0, res)
        for kind in ("github", "gitlab"):
            self.assertEqual(self.tip(kind, "alpha"), self.head("alpha"))
        git("--git-dir", mb.gitdir_of("alpha"), "merge-base", "--is-ancestor", other, "HEAD")
        self.assertTrue(os.path.isfile(os.path.join(cwd, "memory", "z.md")))
        self.assertTrue(os.path.isfile(os.path.join(cwd, "memory", "b.md")))

    def test_remote_ahead_outside_memory_is_left_to_owner(self):
        cwd, _ = self.project("alpha")
        self.go(cwd)
        other = self.other_clone_commit("alpha", "TODO.md", "uzak not")
        with open(os.path.join(cwd, "TODO.md"), "w") as fh:
            fh.write("canli not")
        self.memfile(cwd, "b.md", "fact b")
        res, failed = self.go(cwd)
        self.assertEqual(failed, 1)
        self.assertIn("memory/ dışında", res)
        self.assertEqual(self.tip("github", "alpha"), other)                    # uzak ezilmedi
        self.assertEqual(open(os.path.join(cwd, "TODO.md")).read(), "canli not")

    def test_conflicting_remote_aborts_cleanly(self):
        cwd, _ = self.project("alpha")
        self.go(cwd)
        other = self.other_clone_commit("alpha", "memory/a.md", "uzak surum")
        self.memfile(cwd, "a.md", "yerel surum")
        res, failed = self.go(cwd)
        self.assertEqual(failed, 1)
        self.assertIn("elle birleştir", res)
        self.assertEqual(self.tip("github", "alpha"), other)
        self.assertEqual(open(os.path.join(cwd, "memory", "a.md")).read(), "yerel surum")
        self.assertFalse(os.path.exists(os.path.join(mb.gitdir_of("alpha"), "MERGE_HEAD")))


class Cli(Env):
    def test_default_is_prv_dry_run(self):
        cwd, _ = self.project("alpha")
        with mock.patch.object(mb, "PROJECTS_ROOT", self.proj_root), mock.patch.object(mb, "roster_cwds", return_value=self.roster(cwd)), mock.patch.object(mb, "public_marks", return_value=self.marks(cwd)), \
             mock.patch("builtins.print") as pr:
            rc = mb.run(mock.Mock(apply=False, dry_run=False, only="", legacy_repo=False, mark_public="", unmark_public=""))
        self.assertEqual(rc, 0)
        self.assertIn("-prv kipi", pr.call_args[0][0])
        self.assertEqual(self.created, [])


if __name__ == "__main__":
    unittest.main()


class PeriodicJob(unittest.TestCase):
    def test_job_registered_default_off_and_summarizes(self):
        from claudeops import periodic as P
        self.assertEqual(P.load_config()["memory_prv"]["enabled"], "off")
        ents = [{"status": "ok", "name": "a", "result": "yedeklendi (1 dosya, 2 remote doğrulandı)", "creates": [("github", "a-prv", False)]},
                {"status": "skip", "proj": "hc", "roster_name": "hc", "reason": "sır taraması: x.md: password= (sahibe bildir)"}]
        with mock.patch.object(mb, "run_prv", return_value=(ents, 0)):
            res = P.run_memory_prv({}, True, {})
        self.assertTrue(res["ok"])
        self.assertIn("oluşturulan: a-prv", res["msg"])
        self.assertIn("SIR TARAMASINDA TAKILAN: hc", res["msg"])
