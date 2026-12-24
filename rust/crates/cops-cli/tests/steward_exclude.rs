//! CLI-2 dilim E2a `steward exclude-check`: Rust <-> Python PARİTE (stdout, stderr, çıkış kodu). Geçici HOME/CLAUDEOPS_DIR,
//! geçici git depoları (`git init`, ağ yok); gerçek `~/.claude` kullanılmaz. Rust hiçbir şey yazmaz.
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

fn repo(sb: &Sandbox, name: &str, exclude: &str) -> PathBuf {
    let d = sb.t.path().join("w").join(name);
    fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q"]);
    fs::write(d.join(".git/info/exclude"), exclude).unwrap();
    d
}

fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Ok(b) = fs::read(&p) {
                out.push((p.strip_prefix(root).unwrap().display().to_string(), b));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// projeler: (ad, host, cwd); cwd `None` = instances kaydı yok.
fn setup(sb: &Sandbox, projs: &[(&str, &str, Option<&Path>)]) {
    let sd = sb.state().join("steward");
    fs::create_dir_all(&sd).unwrap();
    let mut p = serde_json::Map::new();
    let mut i = serde_json::Map::new();
    for (n, h, c) in projs {
        p.insert(
            (*n).into(),
            serde_json::json!({"phase": "planned", "host": h, "goal": "g"}),
        );
        if let Some(c) = c {
            i.insert(
                (*n).into(),
                serde_json::json!({"cwd": c.display().to_string()}),
            );
        }
    }
    fs::write(
        sd.join("projects.json"),
        serde_json::Value::Object(p).to_string(),
    )
    .unwrap();
    fs::write(
        sb.state().join("instances.json"),
        serde_json::json!({"version": 1, "instances": i}).to_string(),
    )
    .unwrap();
}

fn check(sb: &Sandbox, what: &str) -> String {
    let args = ["steward", "exclude-check"];
    let py = sb.run(&py_cops(), args);
    let before = snapshot(&sb.state());
    let rs = sb.run(&bin(), args);
    same(&py, &rs, what);
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(args);
    let alone = c.output().unwrap();
    same(&py, &alone, &format!("{what}: Python'suz"));
    assert_eq!(
        before,
        snapshot(&sb.state()),
        "{what}: Rust durum dizinini değiştirdi"
    );
    String::from_utf8_lossy(&py.stdout).into_owned()
}

#[test]
fn all_ok() {
    let sb = Sandbox::new();
    let a = repo(&sb, "a", "# c\n/RTODO.md\nRTBD.md\n");
    let b = repo(&sb, "b", "RTODO.md\r\n!x\r/RTBD.md\n");
    setup(&sb, &[("pa", "", Some(&a)), ("pb", "local", Some(&b))]);
    let out = check(&sb, "ok");
    assert_eq!(out, "tum projelerde RTODO.md/RTBD.md exclude'da, iz yok\n");
}

#[test]
fn missing_exclude_and_tracked() {
    let sb = Sandbox::new();
    let a = repo(&sb, "a", "RTODO.md\n");
    let b = repo(&sb, "b", "#RTODO.md\n!RTBD.md\n");
    let c = repo(&sb, "c", "RTODO.md\nRTBD.md\n");
    fs::write(c.join("RTODO.md"), "x").unwrap();
    git(&c, &["add", "-f", "RTODO.md"]);
    let d = repo(&sb, "d", "");
    fs::write(d.join("RTBD.md"), "x").unwrap();
    fs::write(d.join("RTODO.md"), "x").unwrap();
    git(&d, &["add", "-f", "RTBD.md", "RTODO.md"]);
    setup(
        &sb,
        &[
            ("pa", "", Some(&a)),
            ("pb", "", Some(&b)),
            ("pc", "", Some(&c)),
            ("pd", "", Some(&d)),
        ],
    );
    let out = check(&sb, "missing/tracked");
    assert!(
        out.contains("IZ VAR") && out.contains("exclude'da yok"),
        "{out}"
    );
}

#[test]
fn not_git_no_dir_remote() {
    let sb = Sandbox::new();
    let plain = sb.t.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    let gone = sb.t.path().join("gone");
    let a = repo(&sb, "a", "RTODO.md\nRTBD.md\n");
    setup(
        &sb,
        &[
            ("plain", "", Some(&plain)),
            ("gone", "", Some(&gone)),
            ("noinst", "", None),
            ("uzak", "node_b", Some(&a)),
            ("pa", "", Some(&a)),
        ],
    );
    let out = check(&sb, "not_git/no_dir/uzak");
    assert!(
        out.contains("not_git") && out.contains("no_dir") && !out.contains("uzak"),
        "{out}"
    );
}

#[test]
fn worktree_and_separate_gitdir() {
    let sb = Sandbox::new();
    let main = repo(&sb, "main", "RTODO.md\nRTBD.md\n");
    fs::write(main.join("f"), "1").unwrap();
    git(&main, &["add", "f"]);
    git(&main, &["commit", "-q", "-m", "i"]);
    let wt = sb.t.path().join("w/wt");
    git(&main, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    // ayrı git-dir
    let sep = sb.t.path().join("w/sep");
    fs::create_dir_all(&sep).unwrap();
    let gd = sb.t.path().join("w/sep.git");
    git(
        &sep,
        &["init", "-q", "--separate-git-dir", gd.to_str().unwrap()],
    );
    fs::write(gd.join("info/exclude"), "RTODO.md\n").unwrap();
    setup(&sb, &[("wt", "", Some(&wt)), ("sep", "", Some(&sep))]);
    let out = check(&sb, "worktree/separate");
    assert!(
        out.contains("sep: .git/info/exclude'da yok: RTBD.md"),
        "{out}"
    );
}

#[test]
fn shared_root_and_subdir() {
    let sb = Sandbox::new();
    let a = repo(&sb, "a", "RTODO.md\n");
    let sub = a.join("sub");
    fs::create_dir_all(&sub).unwrap();
    setup(
        &sb,
        &[
            ("p1", "", Some(&a)),
            ("p2", "", Some(&a)),
            ("p3", "", Some(&sub)),
        ],
    );
    let out = check(&sb, "ortak kök");
    assert_eq!(out.lines().count(), 3, "{out}");
}

#[test]
fn delegated_inputs() {
    let sb = Sandbox::new();
    let a = repo(&sb, "a", "RTODO.md\n");
    setup(&sb, &[("pa", "", Some(&a))]);
    // dize olmayan cwd / bozuk belgeler / ek argüman / -s: Rust devreder
    let cases: Vec<(&str, Vec<&str>)> = vec![
        ("extra", vec!["steward", "exclude-check", "x"]),
        ("-s", vec!["steward", "-s", "iso", "exclude-check"]),
    ];
    for (w, args) in cases {
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(&args);
        assert_eq!(c.output().unwrap().status.code(), Some(125), "{w}");
    }
    fs::write(
        sb.state().join("instances.json"),
        r#"{"version":1,"instances":{"pa":{"cwd":5}}}"#,
    )
    .unwrap();
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops")
        .args(["steward", "exclude-check"]);
    assert_eq!(c.output().unwrap().status.code(), Some(125), "cwd int");
    fs::write(sb.state().join("instances.json"), "{bozuk").unwrap();
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops")
        .args(["steward", "exclude-check"]);
    assert_eq!(
        c.output().unwrap().status.code(),
        Some(125),
        "instances bozuk"
    );
    setup(&sb, &[("pa", "", Some(&a))]);
    fs::write(sb.state().join("steward/projects.json"), "{bozuk").unwrap();
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops")
        .args(["steward", "exclude-check"]);
    assert_eq!(
        c.output().unwrap().status.code(),
        Some(125),
        "projects bozuk"
    );
}
