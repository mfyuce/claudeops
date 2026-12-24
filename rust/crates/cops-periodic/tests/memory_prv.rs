//! `memory_prv` parite (Python `py/tests/test_memory_prv.py`): gerçek git YALNIZ geçici dizinde, gh/glab SAHTE, remote'lar yerel bare depolar.
//! Gerçek ağa, gerçek gh/glab'a, gerçek `~/.claude`a dokunulmaz (ev dizini geçici, git ortamı yalıtık).
use cops_periodic::memory_prv::*;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

struct Fake {
    remotes: PathBuf,
    created: Mutex<Vec<(String, String, bool)>>,
    existing: Mutex<HashSet<String>>,
    /// None = sorgu işlemez; Some("") = görünürlük sorgusu başarısız; Some(v) = o görünürlük
    vis: Mutex<Option<String>>,
    glab_vis: std::sync::atomic::AtomicBool,
    home: PathBuf,
    calls: Mutex<Vec<Vec<String>>>,
    /// Doğru dönen komut `(1, "")` ile düşer.
    broken: Mutex<fn(&[&str]) -> bool>,
    /// Doluysa `git remote -v` çıktısı (yerel yol uzaklar şirket içi sayılmasın).
    remote_v: Mutex<Option<String>>,
}

fn never(_: &[&str]) -> bool {
    false
}

fn git_env(c: &mut Command, home: &Path) {
    c.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("HOME", home)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("GIT_TERMINAL_PROMPT", "0");
}

fn git(args: &[&str], cwd: &Path, home: &Path) -> String {
    let mut c = Command::new("git");
    c.args(args).current_dir(cwd);
    git_env(&mut c, home);
    let o = c.output().unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

impl Fake {
    fn bare(&self, kind: &str, name: &str) -> PathBuf {
        let d = self.remotes.join(kind).join(format!("{name}.git"));
        if !d.is_dir() {
            std::fs::create_dir_all(&d).unwrap();
            let mut c = Command::new("git");
            c.args(["init", "-q", "--bare", "-b", "main"]).arg(&d);
            git_env(&mut c, &self.home);
            assert!(c.status().unwrap().success());
        }
        d
    }
}

impl Sys for Fake {
    fn run(&self, argv: &[String], cwd: Option<&Path>, _t: u64) -> (i32, String) {
        self.calls.lock().unwrap().push(argv.to_vec());
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        let broken = *self.broken.lock().unwrap();
        if broken(&a) {
            return (1, String::new());
        }
        if a == ["git", "remote", "-v"] {
            if let Some(t) = self.remote_v.lock().unwrap().clone() {
                return (0, t);
            }
        }
        if a[0] == "gh" || a[0] == "glab" {
            if a[1..3] == ["repo", "view"] {
                // itme öncesi private denetimi: aracın -prv reposu (Python sahtesi gibi) private
                let kind = if a[0] == "gh" { "github" } else { "gitlab" };
                let name = a[3].rsplit('/').next().unwrap();
                let is_view = a.contains(&"visibility") || a[0] == "glab";
                let known = self.existing.lock().unwrap().contains(a[3])
                    || self
                        .created
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|(k, n, _)| k == kind && n == name);
                if is_view && name.ends_with("-prv") && known {
                    return (0, "{\"visibility\": \"private\"}".into());
                }
                if a.contains(&"visibility")
                    || (a[0] == "glab" && self.glab_vis.load(std::sync::atomic::Ordering::SeqCst))
                {
                    return match self.vis.lock().unwrap().as_deref() {
                        Some("") | None => (1, String::new()),
                        Some(v) => (0, format!("{{\"visibility\": \"{v}\"}}")),
                    };
                }
                return if self.existing.lock().unwrap().contains(a[3]) {
                    (0, "{}".into())
                } else {
                    (1, String::new())
                };
            }
            if a[1] == "api" {
                return (0, "mfyuce".into());
            }
            if a[1..3] == ["repo", "create"] {
                let kind = if a[0] == "gh" { "github" } else { "gitlab" };
                let name = a[3].rsplit('/').next().unwrap().to_string();
                self.bare(kind, &name);
                self.created
                    .lock()
                    .unwrap()
                    .push((kind.into(), name, a.contains(&"--private")));
                return (0, String::new());
            }
            return (1, String::new());
        }
        assert_eq!(a[0], "git", "beklenmeyen komut: {a:?}");
        let gh = format!("file://{}/", self.remotes.join("github").display());
        let gl = format!("file://{}/", self.remotes.join("gitlab").display());
        let args: Vec<String> = argv
            .iter()
            .map(|s| {
                s.replace("git@github.com:mfyuce/", &gh)
                    .replace("git@gitlab.com:mfyuce/", &gl)
            })
            .collect();
        let mut c = Command::new(&args[0]);
        c.args(&args[1..]);
        if let Some(d) = cwd {
            c.current_dir(d);
        }
        git_env(&mut c, &self.home);
        match c.output() {
            Ok(o) => {
                let mut out = String::from_utf8_lossy(&o.stdout).into_owned();
                // saklanan adres file:// olur; `get-url` gerçek adresi göstersin
                if a.contains(&"get-url") {
                    out = out
                        .replace(&gh, "git@github.com:mfyuce/")
                        .replace(&gl, "git@gitlab.com:mfyuce/");
                }
                (o.status.code().unwrap_or(-1), out)
            }
            Err(_) => (127, String::new()),
        }
    }
}

struct Env {
    _t: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    proj_root: PathBuf,
    fake: Fake,
}

impl Env {
    fn new() -> Env {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let home = root.join("home");
        let remotes = root.join("remotes");
        let proj_root = home.join(".claude").join("projects");
        std::fs::create_dir_all(&remotes).unwrap();
        std::fs::create_dir_all(&proj_root).unwrap();
        let fake = Fake {
            remotes,
            created: Mutex::new(vec![]),
            existing: Mutex::new(HashSet::new()),
            vis: Mutex::new(None),
            glab_vis: false.into(),
            home: home.clone(),
            calls: Mutex::new(vec![]),
            broken: Mutex::new(never as fn(&[&str]) -> bool),
            remote_v: Mutex::new(None),
        };
        Env {
            _t: t,
            root,
            home,
            proj_root,
            fake,
        }
    }
    fn cx(&self) -> Ctx<'_> {
        Ctx {
            sys: &self.fake,
            home: self.home.clone(),
        }
    }
    fn project(
        &self,
        name: &str,
        files: &[(&str, &str)],
        remote: Option<&str>,
        tracked: bool,
    ) -> PathBuf {
        self.project_in("work", name, files, remote, tracked)
    }
    fn project_in(
        &self,
        parent: &str,
        name: &str,
        files: &[(&str, &str)],
        remote: Option<&str>,
        tracked: bool,
    ) -> PathBuf {
        let cwd = self.root.join(parent).join(name);
        std::fs::create_dir_all(&cwd).unwrap();
        git(&["init", "-q", "-b", "main"], &cwd, &self.home);
        if let Some(r) = remote {
            git(&["remote", "add", "origin", r], &cwd, &self.home);
        }
        if tracked {
            std::fs::create_dir_all(cwd.join("memory")).unwrap();
            std::fs::write(cwd.join("memory/a.md"), "old").unwrap();
            git(&["add", "memory/a.md"], &cwd, &self.home);
            git(&["commit", "-qm", "old"], &cwd, &self.home);
        }
        let pd = self
            .proj_root
            .join(cwd.display().to_string().replace('/', "-"));
        std::fs::create_dir_all(pd.join("memory")).unwrap();
        let default = [("a.md", "fact a")];
        for (f, t) in if files.is_empty() {
            &default[..]
        } else {
            files
        } {
            std::fs::write(pd.join("memory").join(f), t).unwrap();
        }
        std::fs::write(
            pd.join("s.jsonl"),
            format!("{{\"cwd\": \"{}\"}}\n", cwd.display()),
        )
        .unwrap();
        cwd
    }
    fn roster(&self, cwds: &[&Path]) -> BTreeMap<PathBuf, String> {
        cwds.iter()
            .map(|c| {
                (
                    realpath(c),
                    c.file_name().unwrap().to_string_lossy().into_owned(),
                )
            })
            .collect()
    }
    fn marks(&self, cwds: &[&Path]) -> BTreeMap<String, String> {
        cwds.iter()
            .map(|c| {
                (
                    c.file_name().unwrap().to_string_lossy().into_owned(),
                    "on".to_string(),
                )
            })
            .collect()
    }
    fn remote_files(&self, kind: &str, name: &str) -> Vec<String> {
        let d = self.fake.remotes.join(kind).join(format!("{name}.git"));
        git(
            &[
                "--git-dir",
                &d.display().to_string(),
                "ls-tree",
                "-r",
                "--name-only",
                "main",
            ],
            &self.root,
            &self.home,
        )
        .split_whitespace()
        .map(String::from)
        .collect()
    }
    fn created_sorted(&self) -> Vec<(String, String, bool)> {
        let mut c = self.fake.created.lock().unwrap().clone();
        c.sort();
        c
    }
}

fn plan(
    env: &Env,
    roster: &BTreeMap<PathBuf, String>,
    marks: &BTreeMap<String, String>,
    apply: bool,
) -> (Vec<Ent>, usize) {
    run_prv(&env.cx(), &env.proj_root, apply, &[], Some(roster), marks).unwrap()
}

#[test]
fn new_project_plans_creation_exclude_and_files() {
    let env = Env::new();
    let cwd = env.project("alpha", &[], None, false);
    let (ents, _) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), false);
    let e = &ents[0];
    assert_eq!(e.status, Status::Ok);
    assert_eq!(e.prv_state, "yeni");
    assert!(e.actions.contains(&"exclude /memory/".to_string()));
    assert_eq!(
        e.creates,
        vec![
            ("github".into(), "alpha-prv".into(), false),
            ("gitlab".into(), "alpha-prv".into(), false)
        ]
    );
    assert!(env.fake.created.lock().unwrap().is_empty());
    assert!(!env.cx().gitdir_of("alpha").exists());
    assert!(!cwd.join("memory").exists());
}

#[test]
fn not_in_roster_skipped() {
    let env = Env::new();
    env.project("beta", &[], None, false);
    let (ents, _) = plan(&env, &BTreeMap::new(), &BTreeMap::new(), false);
    assert_eq!(ents[0].reason, "roster dışı");
}

#[test]
fn secret_skips_and_reports_without_value() {
    let env = Env::new();
    let cwd = env.project("gamma", &[("x.md", "password=hunter2xx")], None, false);
    let (ents, _) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), false);
    assert!(
        ents[0].reason.contains("sır taraması"),
        "{}",
        ents[0].reason
    );
    assert!(ents[0].reason.contains("x.md: password="));
    assert!(!ents[0].reason.contains("hunter2xx"));
    assert!(ents[0].reason.ends_with("(sahibe bildir)"));
}

#[test]
fn company_remote_marked_never_pushed_to() {
    let env = Env::new();
    let cwd = env.project(
        "corp",
        &[],
        Some("git@git.corp.example:team/corp.git"),
        false,
    );
    let (ents, _) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), false);
    assert!(ents[0].company);
    assert_eq!(ents[0].status, Status::Ok);
}

#[test]
fn name_collision_second_skipped() {
    let env = Env::new();
    let a = env.project("dup", &[("a.md", "a")], None, false);
    let b = env.project_in("other", "dup", &[("b.md", "b")], None, false);
    let (ents, _) = plan(&env, &env.roster(&[&a, &b]), &env.marks(&[&a, &b]), false);
    let mut st: Vec<Status> = ents.iter().map(|e| e.status).collect();
    st.sort_by_key(|s| *s as u8);
    assert_eq!(st, vec![Status::Ok, Status::Skip]);
    let sk = ents.iter().find(|e| e.status == Status::Skip).unwrap();
    assert!(sk.reason.contains("ad çakışması"));
    assert!(sk.actions.is_empty());
}

#[test]
fn slug_and_targets() {
    assert_eq!(slug("MIS 233 Web"), "MIS-233-Web");
    assert_eq!(slug("///"), "proje");
    assert_eq!(slug("çay bahçesi"), "ay-bah-esi");
    assert_eq!(targets_for("iggy"), vec!["gitlab"]);
    assert_eq!(targets_for("x"), vec!["origin", "gitlab"]);
}

#[test]
fn parse_remote_cases() {
    assert_eq!(
        parse_remote("git@github.com:mfyuce/x.git"),
        Some(("github", "mfyuce/x".into()))
    );
    assert_eq!(
        parse_remote("https://tok@gitlab.com/a/b/"),
        Some(("gitlab", "a/b".into()))
    );
    assert_eq!(
        parse_remote("ssh://git@github.com/a/b.git"),
        Some(("github", "a/b".into()))
    );
    assert_eq!(parse_remote("git@git.corp.example:team/corp.git"), None);
    assert_eq!(parse_remote("https://github.com.evil.example/a/b"), None);
}

#[test]
fn secret_patterns_match_python_set() {
    let mk = |t: &str| -> Vec<String> {
        let mut m = BTreeMap::new();
        m.insert("f.md".to_string(), t.to_string());
        scan_secrets(&m)
    };
    assert_eq!(
        mk("-----BEGIN RSA PRIVATE KEY-----"),
        vec!["f.md: BEGIN PRIVATE KEY"]
    );
    assert_eq!(mk("sk-ant-abcdefgh"), vec!["f.md: sk-ant-"]);
    assert!(mk("sk-ant-abc").is_empty());
    assert_eq!(mk(&format!("ghp_{}", "a".repeat(20))), vec!["f.md: ghp_"]);
    assert!(mk(&format!("ghp_{}", "a".repeat(19))).is_empty());
    assert_eq!(mk("glpat-abcdefghij"), vec!["f.md: glpat-"]);
    assert_eq!(mk("AKIAABCDEFGHIJKLMNOP"), vec!["f.md: AKIA"]);
    assert_eq!(mk("PASSWD : \"abcd"), vec!["f.md: password="]);
    assert_eq!(mk("pwd=abc"), Vec::<String>::new());
    assert!(mk("password=<abcd>").is_empty());
    assert!(mk("password=$VAR").is_empty());
    assert!(mk("düz metin, sır yok").is_empty());
    let mut m = BTreeMap::new();
    m.insert("b.md".to_string(), "AKIAABCDEFGHIJKLMNOP".to_string());
    m.insert(
        "a.md".to_string(),
        "ghp_aaaaaaaaaaaaaaaaaaaa AKIAABCDEFGHIJKLMNOP".to_string(),
    );
    assert_eq!(
        scan_secrets(&m),
        vec!["a.md: ghp_", "a.md: AKIA", "b.md: AKIA"]
    );
}

#[test]
fn private_remote_untouched_not_flagged() {
    let env = Env::new();
    let cwd = env.project("priv", &[], Some("git@github.com:mfyuce/priv.git"), true);
    *env.fake.vis.lock().unwrap() = Some("PRIVATE".into());
    let (ents, _) = plan(&env, &env.roster(&[&cwd]), &BTreeMap::new(), true);
    assert_eq!(ents[0].status, Status::Private);
    assert!(env.fake.created.lock().unwrap().is_empty());
    assert_eq!(
        git(&["ls-files", "memory"], &cwd, &env.home).trim(),
        "memory/a.md"
    );
    assert!(!env.cx().gitdir_of("priv").exists());
}

#[test]
fn public_remote_gets_prv() {
    let env = Env::new();
    let cwd = env.project("pub", &[], Some("git@github.com:mfyuce/pub.git"), false);
    *env.fake.vis.lock().unwrap() = Some("PUBLIC".into());
    let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &BTreeMap::new(), true);
    assert_eq!(failed, 0, "{:?}", ents[0].result);
    assert_eq!(ents[0].why, "public repo");
    let kinds: Vec<String> = env.created_sorted().into_iter().map(|c| c.0).collect();
    assert_eq!(kinds, vec!["github", "gitlab"]);
}

#[test]
fn unverifiable_visibility_skips_and_internal_is_private() {
    let env = Env::new();
    let cwd = env.project("unk", &[], Some("git@github.com:mfyuce/unk.git"), false);
    let (ents, _) = plan(&env, &env.roster(&[&cwd]), &BTreeMap::new(), false);
    assert!(ents[0].reason.contains("doğrulanamadı"));
    env.fake
        .glab_vis
        .store(true, std::sync::atomic::Ordering::SeqCst);
    *env.fake.vis.lock().unwrap() = Some("internal".into());
    assert_eq!(visibility_of(&env.cx(), "gitlab", "a/b"), Some("private"));
    *env.fake.vis.lock().unwrap() = Some("weird".into());
    assert_eq!(visibility_of(&env.cx(), "github", "a/b"), None);
}

#[test]
fn no_remote_and_company_are_private_no_action() {
    let env = Env::new();
    let a = env.project("local_only", &[], None, false);
    let b = env.project("corp", &[], Some("git@git.corp.example:t/corp.git"), false);
    let (ents, _) = plan(&env, &env.roster(&[&a, &b]), &BTreeMap::new(), false);
    assert_eq!(
        ents.iter().map(|e| e.status).collect::<Vec<_>>(),
        vec![Status::Private, Status::Private]
    );
}

#[test]
fn flagged_private_repo_gets_prv_with_custom_name() {
    let env = Env::new();
    let cwd = env.project("v1", &[], Some("git@github.com:mfyuce/v1.git"), false);
    *env.fake.vis.lock().unwrap() = Some("PRIVATE".into());
    let roster: BTreeMap<PathBuf, String> = [(realpath(&cwd), "mecdtfl".to_string())].into();
    let marks: BTreeMap<String, String> =
        [("mecdtfl".to_string(), "mecdtfl-prv".to_string())].into();
    let (ents, failed) = plan(&env, &roster, &marks, true);
    assert_eq!(failed, 0, "{:?}", ents[0].result);
    assert_eq!(ents[0].name.as_deref(), Some("mecdtfl"));
    assert_eq!(ents[0].why, "public olacak işareti");
    let names: Vec<String> = env.created_sorted().into_iter().map(|c| c.1).collect();
    assert_eq!(names, vec!["mecdtfl-prv", "mecdtfl-prv"]);
}

#[test]
fn flagged_v1_without_custom_name_uses_roster_name() {
    let env = Env::new();
    let cwd = env.project("v1", &[], None, false);
    let roster: BTreeMap<PathBuf, String> = [(realpath(&cwd), "Proje X".to_string())].into();
    let marks: BTreeMap<String, String> = [("Proje X".to_string(), "on".to_string())].into();
    let (ents, _) = plan(&env, &roster, &marks, false);
    assert_eq!(ents[0].name.as_deref(), Some("Proje-X"));
}

#[test]
fn apply_creates_repos_untracks_and_pushes_both() {
    let env = Env::new();
    let cwd = env.project("alpha", &[], None, true);
    let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), true);
    assert_eq!(failed, 0, "{:?}", ents[0].result);
    assert_eq!(
        env.created_sorted(),
        vec![
            ("github".into(), "alpha-prv".into(), true),
            ("gitlab".into(), "alpha-prv".into(), true)
        ]
    );
    assert_eq!(git(&["ls-files", "memory"], &cwd, &env.home).trim(), "");
    assert!(std::fs::read_to_string(cwd.join(".git/info/exclude"))
        .unwrap()
        .contains("/memory/"));
    assert_eq!(git(&["status", "--porcelain"], &cwd, &env.home).trim(), "");
    for kind in ["github", "gitlab"] {
        let files = env.remote_files(kind, "alpha-prv");
        assert!(files.contains(&"memory/a.md".to_string()));
        assert!(files.contains(&"memory/README.md".to_string()));
    }
    assert!(env.cx().created_log().is_file());
    let readme = std::fs::read_to_string(cwd.join("memory/README.md")).unwrap();
    assert!(readme.starts_with("# Claude hafıza yedeği (alpha)\n\nBu dizin Claude'un"));
    assert!(readme.ends_with("Sır içermez (yedekleme öncesi taranır).\n"));
}

#[test]
fn second_apply_is_noop() {
    let env = Env::new();
    let cwd = env.project("alpha", &[], None, false);
    let r = env.roster(&[&cwd]);
    let m = env.marks(&[&cwd]);
    plan(&env, &r, &m, true);
    let before = env.fake.created.lock().unwrap().len();
    let (ents, failed) = plan(&env, &r, &m, true);
    assert_eq!(failed, 0);
    assert_eq!(env.fake.created.lock().unwrap().len(), before);
    assert_eq!(ents[0].prv_state, "var");
    assert_eq!(ents[0].result.as_deref(), Some("değişiklik yok"));
}

#[test]
fn existing_remote_repo_is_not_recreated_history_kept() {
    let env = Env::new();
    let cwd = env.project("delta", &[], None, false);
    for kind in ["github", "gitlab"] {
        let d = env.fake.bare(kind, "delta-prv");
        let seed = env.root.join(format!("seed_{kind}"));
        git(
            &[
                "clone",
                "-q",
                &d.display().to_string(),
                &seed.display().to_string(),
            ],
            &env.root,
            &env.home,
        );
        std::fs::write(seed.join("keep.txt"), "k").unwrap();
        git(&["add", "keep.txt"], &seed, &env.home);
        let mut c = Command::new("git");
        c.args(["commit", "-qm", "seed"]).current_dir(&seed);
        git_env(&mut c, &env.home);
        c.env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z");
        assert!(c.status().unwrap().success());
        git(&["push", "-q", "origin", "HEAD:main"], &seed, &env.home);
    }
    env.fake
        .existing
        .lock()
        .unwrap()
        .insert("mfyuce/delta-prv".into());
    let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), true);
    assert_eq!(failed, 0, "{:?}", ents[0].result);
    assert!(env.fake.created.lock().unwrap().is_empty());
    let files = env.remote_files("github", "delta-prv");
    assert!(files.contains(&"keep.txt".to_string()));
    assert!(files.contains(&"memory/a.md".to_string()));
}

#[test]
fn company_repo_untrack_not_pushed() {
    let env = Env::new();
    let cwd = env.project(
        "corp",
        &[],
        Some("git@git.corp.example:team/corp.git"),
        true,
    );
    let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), true);
    assert_eq!(failed, 0, "{:?}", ents[0].result);
    assert!(ents[0].result.as_deref().unwrap().contains("şirket repo"));
    assert_eq!(
        git(&["remote", "get-url", "origin"], &cwd, &env.home).trim(),
        "git@git.corp.example:team/corp.git"
    );
    // şirket remote'una hiçbir push denenmedi
    let calls = env.fake.calls.lock().unwrap();
    assert!(!calls
        .iter()
        .any(|c| c.get(1).map(String::as_str) == Some("push")
            && c.iter().any(|x| x == "origin")
            && c.iter().all(|x| !x.starts_with("--git-dir"))));
}

#[test]
fn iggy_gitlab_only() {
    let env = Env::new();
    let cwd = env.project("iggy", &[], None, false);
    let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), true);
    assert_eq!(failed, 0, "{:?}", ents[0].result);
    let kinds: Vec<String> = env.created_sorted().into_iter().map(|c| c.0).collect();
    assert_eq!(kinds, vec!["gitlab"]);
    let rems = git(
        &[
            "--git-dir",
            &env.cx().gitdir_of("iggy").display().to_string(),
            "remote",
        ],
        &env.root,
        &env.home,
    );
    assert!(!rems.split_whitespace().any(|r| r == "origin"));
}

#[test]
fn staged_changes_block_untrack() {
    let env = Env::new();
    let cwd = env.project("st", &[], None, true);
    std::fs::write(cwd.join("other.txt"), "x").unwrap();
    git(&["add", "other.txt"], &cwd, &env.home);
    let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), true);
    assert_eq!(failed, 1);
    assert!(ents[0]
        .result
        .as_deref()
        .unwrap()
        .starts_with("HATA: ana repoda hazırlanmış"));
}

// ---------------------------------------------------------------- B2: projenin kendi `memory/` klasörü

fn commit_files(env: &Env, cwd: &Path, files: &[(&str, &str)]) {
    for (f, t) in files {
        let p = cwd.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
        git(&["add", f], cwd, &env.home);
    }
    git(&["commit", "-qm", "dosyalar"], cwd, &env.home);
}

#[test]
fn projects_own_memory_dir_is_untouched() {
    for files in [
        &[("memory/pool.py", "x = 1"), ("memory/a.md", "old")][..],
        &[("memory/tasarım.md", "belge")],
        &[("memory/a.md", "old"), ("memory/sub/a.md", "x")],
        &[("memory/README.md", "# Bellek modülü")],
    ] {
        let env = Env::new();
        let cwd = env.project("src", &[], None, false);
        commit_files(&env, &cwd, files);
        let head = git(&["rev-parse", "HEAD"], &cwd, &env.home);
        let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), true);
        assert_eq!((ents[0].status, failed), (Status::Skip, 0), "{files:?}");
        assert!(
            ents[0].reason.contains("yabancı dosya") && ents[0].reason.contains("sahibe bildir"),
            "{}",
            ents[0].reason
        );
        assert_eq!(git(&["rev-parse", "HEAD"], &cwd, &env.home), head);
        assert_eq!(git(&["status", "--porcelain"], &cwd, &env.home), "");
        let exc = std::fs::read_to_string(cwd.join(".git/info/exclude")).unwrap_or_default();
        assert!(!exc.contains("memory"));
        assert!(env.fake.created.lock().unwrap().is_empty());
        assert!(!env.cx().gitdir_of("src").exists());
    }
}

#[test]
fn copy_with_our_readme_is_still_moved() {
    let env = Env::new();
    let cwd = env.project("copy", &[], None, false);
    let readme = "# Claude hafıza yedeği (copy)\n\nmetin\n";
    commit_files(
        &env,
        &cwd,
        &[("memory/a.md", "old"), ("memory/README.md", readme)],
    );
    let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), true);
    assert_eq!(failed, 0, "{:?} {}", ents[0].result, ents[0].reason);
    assert_eq!(git(&["ls-files", "memory"], &cwd, &env.home), "");
}

/// Hafızadan silinen dosyanın eski yedek kopyası projeyi yabancı klasör yapmaz; elle dokunulmuşsa yapar.
#[test]
fn deleted_memory_file_is_not_foreign() {
    let commit = |env: &Env, cwd: &Path, msg: &str| {
        git(&["add", "memory"], cwd, &env.home);
        git(&["commit", "-qm", msg], cwd, &env.home);
    };
    for hand_edited in [false, true] {
        let env = Env::new();
        let cwd = env.project("copy", &[], None, false);
        commit_files(&env, &cwd, &[("memory/a.md", "old")]);
        let gone = cwd.join("memory/silinen.md");
        std::fs::write(&gone, "eski not").unwrap();
        commit(&env, &cwd, "chore(memory): Claude hafıza yedeği");
        if hand_edited {
            std::fs::write(&gone, "elle").unwrap();
            commit(&env, &cwd, "elle düzenleme");
        }
        let (ents, failed) = plan(&env, &env.roster(&[&cwd]), &env.marks(&[&cwd]), true);
        if hand_edited {
            assert_eq!(ents[0].foreign, ["memory/silinen.md"]);
        } else {
            assert_eq!(failed, 0, "{:?} {}", ents[0].result, ents[0].reason);
            assert_eq!(git(&["ls-files", "memory"], &cwd, &env.home), "");
            assert!(gone.is_file()); // diskte kalır
        }
    }
}

// ---------------------------------------------------------------- B3: -prv commit/push hatası sonraki koşuda unutulmaz

fn prv_text(env: &Env, kind: &str) -> String {
    let d = env.fake.remotes.join(kind).join("alpha-prv.git");
    git(
        &["--git-dir", d.to_str().unwrap(), "show", "main:memory/a.md"],
        &env.root,
        &env.home,
    )
}

#[test]
fn prv_failure_is_reported_every_run_then_retried() {
    type Match = fn(&[&str]) -> bool;
    let steps: [(&str, bool, Match); 4] = [
        ("push", false, |a| a.get(2) == Some(&"push")),
        ("push gitlab", false, |a| {
            a.get(2..4) == Some(&["push", "gitlab"][..])
        }),
        ("commit", false, |a| {
            a[1].starts_with("--git-dir") && a[2] == "commit"
        }),
        ("ilk koşuda add", true, |a| {
            a[1].starts_with("--git-dir") && a[2] == "add"
        }),
    ];
    for (name, first, broken) in steps {
        let env = Env::new();
        let cwd = env.project("alpha", &[], None, false);
        let (r, m) = (env.roster(&[&cwd]), env.marks(&[&cwd]));
        if !first {
            assert_eq!(plan(&env, &r, &m, true).1, 0);
        }
        let src = env
            .proj_root
            .join(cwd.display().to_string().replace('/', "-"))
            .join("memory/a.md");
        std::fs::write(src, "yeni bilgi").unwrap();
        *env.fake.broken.lock().unwrap() = broken;
        for _ in 0..2 {
            let (ents, failed) = plan(&env, &r, &m, true);
            assert_eq!(failed, 1, "{name}: {:?}", ents[0].result);
        }
        *env.fake.broken.lock().unwrap() = |_| false;
        let (ents, _) = plan(&env, &r, &m, false);
        assert!(
            ents[0].actions.iter().any(|a| a.contains("önceki koşudan")),
            "{name}: {:?}",
            ents[0].actions
        );
        let (ents, failed) = plan(&env, &r, &m, true);
        assert_eq!(failed, 0, "{name}: {:?}", ents[0].result);
        assert!(ents[0].result.as_deref().unwrap().contains("yedeklendi ("));
        for kind in ["github", "gitlab"] {
            assert_eq!(prv_text(&env, kind), "yeni bilgi", "{name}");
        }
        let (ents, _) = plan(&env, &r, &m, true);
        assert_eq!(ents[0].result.as_deref(), Some("değişiklik yok"), "{name}");
    }
}

#[test]
fn prv_remote_ahead_and_foreign_staged_files_are_fine() {
    let env = Env::new();
    let cwd = env.project("alpha", &[], None, false);
    let (r, m) = (env.roster(&[&cwd]), env.marks(&[&cwd]));
    plan(&env, &r, &m, true);
    for kind in ["github", "gitlab"] {
        let seed = env.root.join(format!("seed_{kind}"));
        let bare = env.fake.remotes.join(kind).join("alpha-prv.git");
        let (b, s) = (bare.display().to_string(), seed.display().to_string());
        git(&["clone", "-q", &b, &s], &env.root, &env.home);
        git(
            &["commit", "-q", "--allow-empty", "-m", "x"],
            &seed,
            &env.home,
        );
        git(&["push", "-q", "origin", "HEAD:main"], &seed, &env.home);
    }
    // paylaşılan gitdir'de hazırlanmış başka dosya bu aracın commit'ine girmez
    let gd = env.cx().gitdir_of("alpha").display().to_string();
    std::fs::write(cwd.join("TODO.md"), "not").unwrap();
    git(&["--git-dir", &gd, "add", "TODO.md"], &cwd, &env.home);
    let (ents, failed) = plan(&env, &r, &m, true);
    assert_eq!(
        (failed, ents[0].result.as_deref()),
        (0, Some("değişiklik yok"))
    );
    let ls = git(
        &["--git-dir", &gd, "ls-tree", "-r", "--name-only", "HEAD"],
        &cwd,
        &env.home,
    );
    assert_eq!(
        ls.split_whitespace().collect::<Vec<_>>(),
        ["memory/README.md", "memory/a.md"]
    );
}

// ---------------------------------------------------------------- B4: hafızayı public repodan kaldıran push

/// `a.md`si izlenen ve iki uzağa itilmiş "pub" projesi.
fn public_project(env: &Env) -> PathBuf {
    let cwd = env.project("pub", &[], None, true);
    for rn in ["origin", "gl"] {
        let d = env.fake.bare("main", rn).display().to_string();
        git(&["remote", "add", rn, &d], &cwd, &env.home);
        git(&["push", "-q", rn, "main"], &cwd, &env.home);
    }
    *env.fake.remote_v.lock().unwrap() = Some(
        ["origin", "gl"]
            .map(|n| format!("{n}\tgit@github.com:mfyuce/pub.git (push)\n"))
            .concat(),
    );
    cwd
}

#[test]
fn failed_untrack_push_is_reported_every_run_then_retried() {
    let env = Env::new();
    let cwd = public_project(&env);
    let (r, m) = (env.roster(&[&cwd]), env.marks(&[&cwd]));
    *env.fake.broken.lock().unwrap() = |a| a.get(..3) == Some(&["git", "push", "gl"][..]);
    for _ in 0..2 {
        let (ents, failed) = plan(&env, &r, &m, true);
        let res = ents[0].result.clone().unwrap();
        assert_eq!(failed, 1, "{res}");
        assert!(res.contains("uzakta hâlâ görünüyor (gl: push)"), "{res}");
    }
    assert!(env.remote_files("main", "origin").is_empty());
    assert_eq!(env.remote_files("main", "gl"), ["memory/a.md"]);
    assert!(env
        .remote_files("github", "pub-prv")
        .contains(&"memory/a.md".to_string()));
    // sahibin itmediği işi bu araç yayımlamaz
    commit_files(&env, &cwd, &[("yerel.txt", "x")]);
    *env.fake.broken.lock().unwrap() = |_| false;
    let (ents, _) = plan(&env, &r, &m, false);
    assert!(ents[0].untrack_unpushed, "{:?}", ents[0].actions);
    let (ents, failed) = plan(&env, &r, &m, true);
    assert_eq!(failed, 0, "{:?}", ents[0].result);
    assert!(env.remote_files("main", "gl").is_empty());
    let (ents, failed) = plan(&env, &r, &m, true);
    assert_eq!(
        (failed, ents[0].result.as_deref()),
        (0, Some("değişiklik yok"))
    );
    assert!(ents[0].actions.is_empty(), "{:?}", ents[0].actions);
}

#[test]
fn failed_untrack_commit_is_rolled_back_and_retried() {
    let env = Env::new();
    let cwd = public_project(&env);
    let (r, m) = (env.roster(&[&cwd]), env.marks(&[&cwd]));
    *env.fake.broken.lock().unwrap() = |a| a.get(..2) == Some(&["git", "commit"][..]);
    for _ in 0..2 {
        let (ents, _) = plan(&env, &r, &m, true);
        assert_eq!(ents[0].result.as_deref(), Some("HATA: untrack commit"));
        let st = git(
            &["status", "--porcelain", "--untracked-files=no"],
            &cwd,
            &env.home,
        );
        assert_eq!(st, "");
    }
    *env.fake.broken.lock().unwrap() = |_| false;
    let (ents, failed) = plan(&env, &r, &m, true);
    assert_eq!(failed, 0, "{:?}", ents[0].result);
    assert!(env.remote_files("main", "origin").is_empty());
}

#[test]
fn unpublished_branch_is_not_pushed_and_detached_head_refuses() {
    let env = Env::new();
    let cwd = public_project(&env);
    let (r, m) = (env.roster(&[&cwd]), env.marks(&[&cwd]));
    git(&["checkout", "-q", "-b", "yerel-dal"], &cwd, &env.home);
    assert_eq!(plan(&env, &r, &m, true).1, 0);
    let gl = env.fake.remotes.join("main/gl.git").display().to_string();
    let br = git(
        &["--git-dir", &gl, "branch", "--format=%(refname:short)"],
        &env.root,
        &env.home,
    );
    assert_eq!(br.trim(), "main");
    git(&["checkout", "-q", "main"], &cwd, &env.home);
    git(&["checkout", "-q", "--detach"], &cwd, &env.home);
    let (ents, failed) = plan(&env, &r, &m, true);
    assert_eq!(failed, 1);
    assert!(ents[0].result.as_deref().unwrap().contains("detached HEAD"));
    assert_eq!(
        git(&["ls-files", "memory"], &cwd, &env.home).trim(),
        "memory/a.md"
    );
}

#[test]
fn job_summary_matches_python() {
    let env = Env::new();
    let a = env.project("alpha", &[], None, false);
    let g = env.project("gam", &[("x.md", "password=hunter2xx")], None, false);
    std::fs::create_dir_all(env.home.join(".claude/claudeops")).unwrap();
    std::fs::write(
        env.home.join(".claude/claudeops/roster.tsv"),
        format!("# başlık\nalpha\t{}\ngam\t{}\n\n", a.display(), g.display()),
    )
    .unwrap();
    let marks: BTreeMap<String, String> =
        [("alpha".into(), "on".into()), ("gam".into(), "on".into())].into();
    let plan_r = run_memory_prv(&env.cx(), false, &marks).unwrap();
    assert!(plan_r.ok && !plan_r.applied);
    assert_eq!(plan_r.msg, "1 proje, SIR TARAMASINDA TAKILAN: gam (plan)");
    assert_eq!(plan_r.skipped, 1);
    let r = run_memory_prv(&env.cx(), true, &marks).unwrap();
    assert!(r.ok);
    assert_eq!(r.created, vec!["alpha-prv"]);
    assert_eq!(
        r.msg,
        "1 proje, oluşturulan: alpha-prv, SIR TARAMASINDA TAKILAN: gam"
    );
    assert_eq!(r.secret, vec!["gam"]);
    // projenin kendi memory/ klasörü özet iletisinde adıyla görünür
    std::fs::write(a.join("memory/pool.py"), "x = 1").unwrap();
    git(&["add", "-f", "memory/pool.py"], &a, &env.home);
    let r = run_memory_prv(&env.cx(), false, &marks).unwrap();
    assert!(
        r.msg
            .ends_with(", memory/ KAYNAK KLASÖRÜ (yedeklenmedi): alpha (plan)"),
        "{}",
        r.msg
    );
}

#[test]
fn render_prv_layout() {
    let env = Env::new();
    let a = env.project("alpha", &[], None, false);
    let b = env.project("loc", &[], None, false);
    let g = env.project("gam", &[("x.md", "AKIAABCDEFGHIJKLMNOP")], None, false);
    let roster = env.roster(&[&a, &b, &g]);
    let marks: BTreeMap<String, String> =
        [("alpha".into(), "on".into()), ("gam".into(), "on".into())].into();
    let (ents, _) = plan(&env, &roster, &marks, false);
    let t = render_prv(&ents, false);
    assert!(t.starts_with("memory-backup -prv kipi (DRY-RUN: hiçbir şey yazılmadı, hiçbir repo oluşturulmadı)\n\nPROJE"));
    assert!(t.contains("alpha                        yeni       public olacak işareti kişisel  exclude /memory/; gitdir "));
    assert!(t.contains("\n\nDOKUNULMAYAN private/yerel repolar (1): loc"));
    assert!(t.contains("\n\nATLANAN / BİLDİRİLECEK:\n  gam"));
    assert!(t.ends_with("OLUŞTURULACAK repo sayısı: 2 (alpha-prv)"));
}

#[test]
fn marks_and_roster_parsing() {
    use cops_state::json::Json;
    let j = Json::parse(r#"{"a":"on","b":"x-prv","c":true,"d":null,"e":3}"#).unwrap();
    let m = marks_from_json(Some(&j)).unwrap();
    assert_eq!(m["a"], "on");
    assert_eq!(m["c"], "True");
    assert_eq!(m["d"], "None");
    assert_eq!(m["e"], "3");
    assert!(marks_from_json(Some(&Json::parse(r#"{"a":1.5}"#).unwrap())).is_err());
    assert!(marks_from_json(Some(&Json::parse("[1]").unwrap()))
        .unwrap()
        .is_empty());
    assert!(marks_from_json(None).unwrap().is_empty());
    let env = Env::new();
    // eksik dosya boş; geçersiz UTF-8 Python'a bırakılır
    assert!(roster_cwds(&env.cx(), None).unwrap().is_empty());
    let p = env.root.join("r.tsv");
    std::fs::write(&p, [0xffu8, 0xfe]).unwrap();
    assert!(roster_cwds(&env.cx(), Some(&p)).is_err());
    std::fs::write(&p, "n1\t~/x\nbozuk\n#c\tz\nn2\t \n").unwrap();
    let r = roster_cwds(&env.cx(), Some(&p)).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[&env.home.join("x")], "n1");
}

#[test]
fn mirror_cwd_fallback_and_only_filter() {
    let env = Env::new();
    let cwd = env.project("alpha", &[], None, false);
    let pd = env
        .proj_root
        .join(cwd.display().to_string().replace('/', "-"));
    // transkripti ayna dizinine taşı
    let mir = env
        .home
        .join(".claude/claudeops/backups/chat-mirror/claude-projects")
        .join(pd.file_name().unwrap());
    std::fs::create_dir_all(&mir).unwrap();
    std::fs::rename(pd.join("s.jsonl"), mir.join("s.jsonl")).unwrap();
    let r = env.roster(&[&cwd]);
    let m = env.marks(&[&cwd]);
    let (ents, _) = run_prv(
        &env.cx(),
        &env.proj_root,
        false,
        &["nope".to_string()],
        Some(&r),
        &m,
    )
    .unwrap();
    assert!(ents.is_empty());
    let (ents, _) = run_prv(
        &env.cx(),
        &env.proj_root,
        false,
        &["alpha".to_string()],
        Some(&r),
        &m,
    )
    .unwrap();
    assert_eq!(ents.len(), 1);
    assert_eq!(ents[0].status, Status::Ok);
}

#[test]
fn real_sys_runs_and_times_out() {
    let s = RealSys;
    let (rc, out) = s.run(&["echo".into(), "merhaba".into()], None, 5);
    assert_eq!((rc, out.as_str()), (0, "merhaba\n"));
    assert_eq!(
        s.run(&["/nonexistent-bin-xyz".into()], None, 5),
        (127, String::new())
    );
    let t = Instant::now();
    assert_eq!(s.run(&["sleep".into(), "30".into()], None, 1).0, 127);
    assert!(t.elapsed().as_secs() < 10);
}
use std::time::Instant;
