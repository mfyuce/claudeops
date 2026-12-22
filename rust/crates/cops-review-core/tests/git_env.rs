//! `changed_after_review`in git çağrısı `GIT_DIR` gibi yönlendirme değişkenlerini almaz. Süreç ortamını değiştirdiği için
//! AYRI test ikilisi (tek test).
use cops_review_core::export;
use cops_state::json::Json;
use std::process::Command;

#[test]
fn redirect_env_is_not_inherited() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_COMMITTER_DATE", "2001-01-01T00:00:00Z")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    std::fs::write(repo.join("a.py"), "x\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "a.py"]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "commit",
        "-qm",
        "c",
    ]);
    // rapor commit'ten SONRA, dosyanın mtime'ından ÖNCE: karar git zamanından gelirse `false`, mtime'dan gelirse `true`
    let report = tmp.path().join("r.md");
    std::fs::write(&report, "r").unwrap();
    let at = |secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    let touch = |p: &std::path::Path, secs| {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(at(secs))
            .unwrap();
    };
    touch(&report, 1_000_000_000);
    touch(&repo.join("a.py"), 1_500_000_000);
    let row = Json::parse(&format!(
        r#"{{"where": "a.py:1", "review_file": "{}"}}"#,
        report.display()
    ))
    .unwrap();
    let row = row.as_object().unwrap().clone();
    std::env::set_var("GIT_DIR", tmp.path().join("yok"));
    assert!(!export::changed_after_review(&row, &repo.to_string_lossy()));
}
