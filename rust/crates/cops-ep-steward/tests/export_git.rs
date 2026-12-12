//! `exportio::changed_after_review` alt süreç davranışı (docs/rs-ep-steward.md §28): sabit argv, temiz ortam, zaman aşımında
//! öldürme + biçme, sıfır olmayan çıkış / UTF-8 olmayan çıktı / git yok = `None` (Python'a). `PATH` süreç genelinde değiştiği için
//! bu ikilide TEK test olmalı.
use cops_ep_steward::exportio::changed_after_review_within;
use cops_state::{Json, Map};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

fn open_fds() -> usize {
    std::fs::read_dir("/proc/self/fd").map_or(0, |d| d.count())
}

fn fake_git(bin: &Path, script: &str) {
    let p = bin.join("git");
    let _ = std::fs::remove_file(&p);
    std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn git_calls_are_bounded_clean_and_defer_on_doubt() {
    let t = tempfile::tempdir().unwrap();
    let d = std::fs::canonicalize(t.path()).unwrap();
    let bin = d.join("bin");
    let repo = d.join("repo");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::write(repo.join("a.py"), "x").unwrap();
    let report = d.join("r.md");
    std::fs::write(&report, "r").unwrap();
    let set = |p: &Path, secs: u64| {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap()
    };
    // dosya (mtime 2000) rapordan (mtime 3000) ESKİ: git yanıtı yoksa `false`
    set(&repo.join("a.py"), 2000);
    set(&report, 3000);
    let mut row = Map::new();
    row.insert("where".into(), Json::Str("a.py:1".into()));
    row.insert(
        "review_file".into(),
        Json::Str(report.to_string_lossy().into_owned()),
    );
    let cwd = repo.to_string_lossy().into_owned();
    let call = |timeout: Duration| changed_after_review_within(&row, &cwd, timeout);
    std::env::set_var("PATH", &bin);
    // çocuğa sızmaması gerekenler
    std::env::set_var("GIT_DIR", "/nonexistent");
    std::env::set_var("SECRET_X", "1");

    // 1) takılan git: zaman aşımında öldürülür, biçilir, tanıtıcı sızmaz
    let pidfile = d.join("git.pid");
    fake_git(
        &bin,
        &format!("echo $$ > '{}'\nexec /bin/sleep 60", pidfile.display()),
    );
    let before = open_fds();
    let start = Instant::now();
    assert_eq!(call(Duration::from_secs(1)), None);
    let took = start.elapsed();
    assert!(
        took >= Duration::from_millis(900) && took < Duration::from_secs(10),
        "süre {took:?}"
    );
    assert_eq!(open_fds(), before, "boru tanıtıcısı sızdı");
    let pid = std::fs::read_to_string(&pidfile).unwrap();
    assert!(
        !Path::new(&format!("/proc/{}", pid.trim())).exists(),
        "git öldürülüp biçilmedi"
    );

    // 2) ortam temiz: GIT_DIR/SECRET_X sızarsa betik `1` basar (eski), sızmazsa gelecekte bir zaman basar
    fake_git(
        &bin,
        r#"if [ -n "$GIT_DIR" ] || [ -n "$SECRET_X" ]; then echo 1; else echo 4102444800; fi"#,
    );
    assert_eq!(call(Duration::from_secs(5)), Some(true), "ortam sızdı");

    // 3) argv sabit ve sırayla: `-C <kök> --literal-pathspecs log -1 --format=%ct -- <yol>`
    let argv = d.join("argv.txt");
    fake_git(
        &bin,
        &format!(
            "printf '%s\\n' \"$@\" > '{}'\necho 4102444800",
            argv.display()
        ),
    );
    assert_eq!(call(Duration::from_secs(5)), Some(true));
    let got = std::fs::read_to_string(&argv).unwrap();
    let want = format!(
        "-C\n{cwd}\n--literal-pathspecs\nlog\n-1\n--format=%ct\n--\n{}\n",
        std::fs::canonicalize(repo.join("a.py")).unwrap().display()
    );
    assert_eq!(got, want);

    // 4) çıktı rakam değilse mtime'a düşülür (Python gibi): dosya eski -> false
    fake_git(&bin, "echo abc");
    assert_eq!(call(Duration::from_secs(5)), Some(false));
    // boş çıktı da mtime'a
    fake_git(&bin, "true");
    assert_eq!(call(Duration::from_secs(5)), Some(false));
    // git eski bir commit zamanı verirse
    fake_git(&bin, "echo 1000");
    assert_eq!(call(Duration::from_secs(5)), Some(false));

    // 5) sıfır olmayan çıkış, UTF-8 olmayan çıktı, git yok: belirsiz = None
    fake_git(&bin, "echo 4102444800; exit 3");
    assert_eq!(call(Duration::from_secs(5)), None);
    fake_git(&bin, "printf '\\377\\376'");
    assert_eq!(call(Duration::from_secs(5)), None);
    std::fs::remove_file(bin.join("git")).unwrap();
    assert_eq!(call(Duration::from_secs(5)), None);

    // 6) `.git` yoksa git hiç çağrılmaz (mtime): dosya eski -> false; dosya yeni -> true
    fake_git(&bin, "exit 3");
    std::fs::remove_dir_all(repo.join(".git")).unwrap();
    assert_eq!(call(Duration::from_secs(5)), Some(false));
    set(&repo.join("a.py"), 4000);
    assert_eq!(call(Duration::from_secs(5)), Some(true));
}
