//! CLI-4 `memory-backup`: Rust ↔ Python PARİTE (stdout, stderr, çıkış kodu; `--apply` sonrası repo/ağaç/uzak aynı HASH'lerle).
//! Sahte dünya: geçici HOME/CLAUDEOPS_DIR/projeler, `roster.tsv`, yerel bare "uzak"lar, PATH'te sahte `gh`/`glab` ve
//! `git@github.com:mfyuce/` -> yerel bare yönlendiren `git` sarmalayıcısı. Gerçek ağ/gh/glab/`~/.claude` yok;
//! `GIT_CONFIG_GLOBAL=/dev/null`, sabit git kimliği/tarihi. Her senaryo AYNI yolda iki kez kurulur (önce Python, sonra Rust).
mod common;
use common::{bin, py_cops, user_base, write_exe};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const GIT: &str = "/usr/bin/git";

fn g(args: &[&str], cwd: &Path) -> String {
    let o = Command::new(GIT)
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

struct World {
    root: PathBuf,
}

impl World {
    fn home(&self) -> PathBuf {
        self.root.join("home")
    }
    fn state(&self) -> PathBuf {
        self.root.join("state")
    }
    fn remotes(&self) -> PathBuf {
        self.root.join("remotes")
    }

    /// Dört proje: `alpha` (remote yok, işaretli), `beta` (public github remote), `gamma` (roster dışı), `delta` (işaretli, sırlı).
    fn build(root: &Path) -> World {
        let w = World {
            root: root.to_path_buf(),
        };
        let _ = std::fs::remove_dir_all(&w.root);
        for d in [
            "home/.claude/projects",
            "home/.claude/claudeops",
            "state",
            "remotes/github",
            "remotes/gitlab",
            "fakebin",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let fb = root.join("fakebin");
        write_exe(
            &fb.join("git"),
            &format!(
                "#!/bin/bash\na=()\nfor x in \"$@\"; do\n x=${{x//git@github.com:mfyuce\\//file://$FAKE_REMOTES/github/}}\n x=${{x//git@gitlab.com:mfyuce\\//file://$FAKE_REMOTES/gitlab/}}\n a+=(\"$x\")\ndone\n# saklanan adres file:// olur; push öncesi private denetimi (`get-url`) gerçek adresi görsün\nif [[ \" $* \" == *\" remote get-url \"* ]]; then\n set -o pipefail\n {GIT} \"${{a[@]}}\" | sed -e \"s#file://$FAKE_REMOTES/github/#git@github.com:mfyuce/#\" -e \"s#file://$FAKE_REMOTES/gitlab/#git@gitlab.com:mfyuce/#\"\n exit\nfi\nexec {GIT} \"${{a[@]}}\"\n"
            ),
        );
        write_exe(
            &fb.join("gh"),
            &format!(
                "#!/bin/bash\nR=$FAKE_REMOTES\ncase \"$1 $2\" in\n \"repo view\")\n  if [[ \" $* \" == *\" --json visibility \"* ]]; then\n   [[ $3 == *-prv ]] && {{ echo '{{\"visibility\": \"PRIVATE\"}}'; exit 0; }}\n   [ \"$FAKE_VIS\" = fail ] && exit 1\n   echo \"{{\\\"visibility\\\": \\\"$FAKE_VIS\\\"}}\"; exit 0\n  fi\n  n=${{3##*/}}; [ -d \"$R/github/$n.git\" ] && {{ echo '{{\"name\": \"x\"}}'; exit 0; }}; exit 1;;\n \"repo create\") n=${{3##*/}}; {GIT} init -q --bare -b main \"$R/github/$n.git\"; exit 0;;\nesac\n[ \"$1\" = api ] && {{ echo mfyuce; exit 0; }}\nexit 1\n"
            ),
        );
        write_exe(
            &fb.join("glab"),
            &format!(
                "#!/bin/bash\nR=$FAKE_REMOTES\ncase \"$1 $2\" in\n \"repo view\") n=${{3##*/}}; [ -d \"$R/gitlab/$n.git\" ] && {{ echo '{{\"visibility\": \"private\", \"name\": \"x\"}}'; exit 0; }}; exit 1;;\n \"repo create\") n=$3; {GIT} init -q --bare -b main \"$R/gitlab/$n.git\"; exit 0;;\n \"api user\") echo '{{\"username\": \"mfyuce\"}}'; exit 0;;\nesac\nexit 1\n"
            ),
        );
        let mut roster = String::new();
        let mut marks = Vec::new();
        for (name, remote, mark, roster_in, secret) in [
            ("alpha", None, true, true, false),
            (
                "beta",
                Some("git@github.com:mfyuce/beta.git"),
                false,
                true,
                false,
            ),
            ("gamma", None, false, false, false),
            ("delta", None, true, true, true),
        ] {
            let cwd = root.join("work").join(name);
            std::fs::create_dir_all(&cwd).unwrap();
            g(&["init", "-q", "-b", "main"], &cwd);
            if let Some(r) = remote {
                g(&["remote", "add", "origin", r], &cwd);
            }
            std::fs::create_dir_all(cwd.join("memory")).unwrap();
            std::fs::write(cwd.join("memory/a.md"), "old").unwrap();
            g(&["add", "memory/a.md"], &cwd);
            g(&["commit", "-qm", "old"], &cwd);
            // hafıza ana repodan çıkarılınca uzağa itilir: uzak okunamazsa koşu hata döner
            if remote.is_some() {
                let bare = w.remotes().join("github").join(format!("{name}.git"));
                let bare = bare.display().to_string();
                g(&["init", "-q", "--bare", "-b", "main", &bare], &cwd);
                g(&["push", "-q", &bare, "main"], &cwd);
                // sahte `git` yalnız argümanlardaki adresi çevirir; `origin` adıyla yapılan erişim için repo ayarı şart
                let base = format!("url.file://{}/github/.insteadOf", w.remotes().display());
                g(&["config", &base, "git@github.com:mfyuce/"], &cwd);
            }
            let pd = w
                .home()
                .join(".claude/projects")
                .join(cwd.display().to_string().replace('/', "-"));
            std::fs::create_dir_all(pd.join("memory")).unwrap();
            std::fs::write(pd.join("memory/a.md"), format!("fact {name}")).unwrap();
            if secret {
                std::fs::write(pd.join("memory/s.md"), "token sk-ant-abcdefgh12345").unwrap();
            }
            std::fs::write(
                pd.join("s.jsonl"),
                format!("{{\"cwd\": \"{}\"}}\n", cwd.display()),
            )
            .unwrap();
            if roster_in {
                roster += &format!("{name}\t{}\n", cwd.display());
            }
            if mark {
                marks.push(format!("\"{name}\": \"on\""));
            }
        }
        std::fs::write(w.home().join(".claude/claudeops/roster.tsv"), roster).unwrap();
        std::fs::write(
            w.state().join("settings.json"),
            format!("{{\"memory_prv_public\": {{{}}}}}", marks.join(", ")),
        )
        .unwrap();
        w
    }

    fn cmd(&self, prog: &Path, vis: &str) -> Command {
        let mut c = Command::new(prog);
        c.env_clear()
            .env("HOME", self.home())
            .env("CLAUDEOPS_DIR", self.state())
            .env("CLAUDEOPS_EXTENSIONS", "off")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("fakebin").display()),
            )
            .env("LANG", "C.UTF-8")
            .env("COPS_PY", py_cops())
            .env("PYTHONUSERBASE", user_base())
            .env("FAKE_REMOTES", self.remotes())
            .env("FAKE_VIS", vis)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .current_dir(&self.root);
        c
    }

    /// Repo/ağaç durumu: proje ağaçları, -prv gitdir'leri, uzaklar (HASH dahil).
    fn snapshot(&self) -> String {
        let mut out = String::new();
        for n in ["alpha", "beta", "gamma", "delta"] {
            let cwd = self.root.join("work").join(n);
            out += &format!("== {n}\n");
            out += &g(&["ls-files", "-s"], &cwd);
            out += &g(&["status", "--porcelain"], &cwd);
            out += &std::fs::read_to_string(cwd.join(".git/info/exclude")).unwrap_or_default();
            let mut files: Vec<String> = std::fs::read_dir(cwd.join("memory"))
                .map(|rd| {
                    rd.flatten()
                        .map(|e| {
                            format!(
                                "{}={}",
                                e.file_name().to_string_lossy(),
                                std::fs::read_to_string(e.path()).unwrap_or_default()
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            files.sort();
            out += &files.join("|");
            out.push('\n');
            let gd = self.home().join(format!(".{n}-docs.git"));
            if gd.is_dir() {
                let gds = gd.display().to_string();
                out += &g(&["--git-dir", &gds, "log", "--format=%H %s", "--all"], &cwd);
            }
        }
        let mut dirs: Vec<PathBuf> = ["github", "gitlab"]
            .iter()
            .flat_map(|k| {
                std::fs::read_dir(self.remotes().join(k))
                    .unwrap()
                    .flatten()
                    .map(|e| e.path())
            })
            .collect();
        dirs.sort();
        for d in dirs {
            let ds = d.display().to_string();
            out += &format!(
                "remote {}\n",
                d.strip_prefix(self.remotes()).unwrap().display()
            );
            out += &g(&["--git-dir", &ds, "ls-tree", "-r", "main"], &self.root);
            out += &g(
                &["--git-dir", &ds, "log", "--format=%H", "main"],
                &self.root,
            );
        }
        out
    }
}

type Res = (Option<i32>, String, String);

fn res(o: &Output) -> Res {
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// Senaryo: her adım `(görünürlük, argv)`; çıktılar + son durum.
fn scenario(root: &Path, prog: &Path, steps: &[(&str, &[&str])]) -> (Vec<Res>, String) {
    let w = World::build(root);
    let mut outs = Vec::new();
    for (vis, args) in steps {
        let mut c = w.cmd(prog, vis);
        outs.push(res(&c.arg("memory-backup").args(*args).output().unwrap()));
    }
    (outs, w.snapshot())
}

fn parity(steps: &[(&str, &[&str])]) -> Vec<Res> {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap().join("w");
    let py = scenario(&root, &py_cops(), steps);
    let rs = scenario(&root, &bin(), steps);
    assert_eq!(py.0, rs.0, "çıktı/çıkış kodu");
    assert_eq!(py.1, rs.1, "repo/ağaç durumu");
    rs.0
}

#[test]
fn parity_plan_modes() {
    let outs = parity(&[
        ("public", &[]),
        ("public", &["--dry-run"]),
        ("public", &["--only", "alpha"]),
        ("public", &["--only=alpha,beta"]),
        ("public", &["--only", " ,x, "]),
        ("fail", &[]),
        ("private", &[]),
        ("public", &["--apply", "--dry-run"]),
        ("public", &["--dry-run", "--apply"]),
    ]);
    assert!(outs[0].1.contains("DRY-RUN"), "{}", outs[0].1);
    assert!(outs[0].1.contains("alpha"), "{}", outs[0].1);
    assert!(
        outs[0].1.contains("SIR") || outs[0].1.contains("sır"),
        "{}",
        outs[0].1
    );
    assert_eq!(outs[0].0, Some(0));
}

#[test]
fn parity_apply_trees_and_idempotence() {
    let outs = parity(&[
        ("public", &["--apply"]),
        ("public", &["--apply"]),
        ("public", &["--only", "alpha", "--apply"]),
    ]);
    assert!(outs[0].1.contains("APPLY"), "{}", outs[0].1);
    assert!(outs[0].1.contains("yedeklendi"), "{}", outs[0].1);
    assert!(outs[1].1.contains("değişiklik yok"), "{}", outs[1].1);
}

#[test]
fn parity_apply_failure_exit_code() {
    // gh sorgusu başarısız: beta atlanır; alpha yine de yedeklenir
    let outs = parity(&[("fail", &["--apply"])]);
    assert_eq!(outs[0].0, Some(0), "{}", outs[0].1);
}

#[test]
fn delegated_modes_run_python_with_same_argv() {
    // Python'a devredilenler iki yolda da Python çıktısı (ayar yazan kipler dahil; ikinci koşu idempotent)
    let outs = parity(&[
        ("public", &["--mark-public", "beta=beta-ozel"]),
        ("public", &["--mark-public", "beta=beta-ozel"]),
        ("public", &["--unmark-public", "beta"]),
        ("public", &["--legacy-repo"]),
        ("public", &["--dry"]),
        ("public", &["-h"]),
        ("public", &["--bogus"]),
        ("public", &["extra"]),
        ("public", &["--only"]),
    ]);
    assert!(outs[0].1.contains("işaretlendi: beta"), "{}", outs[0].1);
    assert!(outs[5].1.contains("usage"), "{}", outs[5].1);
    assert_eq!(outs[6].0, Some(2));
    assert_eq!(outs[8].0, Some(2));
}

#[test]
fn bad_settings_is_delegated_not_guessed() {
    for bad in ["{", "[1]", "{\"memory_prv_public\": {\"a\": 1.5}}", ""] {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap().join("w");
        let w = World::build(&root);
        std::fs::write(w.state().join("settings.json"), bad).unwrap();
        let py = res(&w.cmd(&py_cops(), "public").output_with(&[]));
        let w2 = World::build(&root);
        std::fs::write(w2.state().join("settings.json"), bad).unwrap();
        let rs = res(&w2.cmd(&bin(), "public").output_with(&[]));
        assert_eq!(py, rs, "settings {bad:?}");
    }
}

trait OutputWith {
    fn output_with(&mut self, extra: &[&str]) -> Output;
}
impl OutputWith for Command {
    fn output_with(&mut self, extra: &[&str]) -> Output {
        self.arg("memory-backup").args(extra).output().unwrap()
    }
}

#[test]
fn rust_modes_do_not_need_python_but_delegated_ones_do() {
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap().join("w");
    let w = World::build(&root);
    let run = |args: &[&str]| {
        let mut c = w.cmd(&bin(), "public");
        c.env("COPS_PY", "/nonexistent/cops").arg("memory-backup");
        res(&c.args(args).output().unwrap())
    };
    for args in [&[][..], &["--dry-run"], &["--only", "alpha"], &["--apply"]] {
        let r = run(args);
        assert_eq!(r.0, Some(0), "{args:?}: {r:?}");
        assert!(r.1.contains("memory-backup -prv kipi"), "{args:?}: {r:?}");
    }
    for args in [&["--legacy-repo"][..], &["--mark-public", "a"], &["-h"]] {
        assert_eq!(run(args).0, Some(125), "{args:?} devredilmeli");
    }
}
