//! CLI-4 `cleanup-backups` (dry-run): Rust ↔ Python PARİTE (stdout, stderr, çıkış kodu). Sahte `backups/` ağacı geçici
//! CLAUDEOPS_DIR altında; gerçek `~/.claude` yok. Rust koşusu ağacı DEĞİŞTİRMEZ (önce/sonra anlık görüntü eşit).
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, SystemTime};

fn age(p: &Path, days: f64) {
    let t = SystemTime::now() - Duration::from_secs_f64(days * 86400.0);
    File::open(p).unwrap().set_modified(t).unwrap();
}

fn age_at(p: &Path, t: SystemTime) {
    File::open(p).unwrap().set_modified(t).unwrap();
}

fn file(p: &Path, days: f64) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b"x").unwrap();
    age(p, days);
}

fn snapshot(root: &Path) -> Vec<String> {
    let mut v = Vec::new();
    let mut st = vec![root.to_path_buf()];
    while let Some(d) = st.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let m = fs::symlink_metadata(e.path()).unwrap();
            v.push(format!(
                "{} {:?} {}",
                e.path().display(),
                m.modified().unwrap(),
                m.len()
            ));
            if m.is_dir() {
                st.push(e.path());
            }
        }
    }
    v.sort();
    v
}

fn build(sb: &Sandbox) -> std::path::PathBuf {
    let b = sb.state().join("backups");
    fs::create_dir_all(&b).unwrap();
    // eski girdiler (10..40 gün), farklı mtime
    for (i, n) in ["old-a", "old-b", "old-c", "old-d", "old-e"]
        .iter()
        .enumerate()
    {
        file(&b.join(n).join("f"), 10.0 + i as f64 * 5.0);
        age(&b.join(n), 10.0 + i as f64 * 5.0);
    }
    file(&b.join("plain-file.txt"), 12.0);
    // eşit mtime (ada göre sıra)
    let same_t = SystemTime::now() - Duration::from_secs(20 * 86400);
    for n in ["tie-z", "tie-a", "tie-m"] {
        file(&b.join(n), 20.0);
        age_at(&b.join(n), same_t);
    }
    // canlı adlar/uzantılar
    file(&b.join("chat-mirror/x"), 50.0);
    age(&b.join("chat-mirror"), 50.0);
    file(&b.join("gate_watch.sh"), 50.0);
    file(&b.join("brain_usage.py"), 50.0);
    // mevcut arşiv ve sembolik bağ
    file(&b.join("archive-old.tar.gz"), 60.0);
    std::os::unix::fs::symlink(b.join("old-a"), b.join("link-old")).unwrap();
    std::os::unix::fs::symlink(b.join("yok"), b.join("broken-link")).unwrap();
    // yeni üst düzey girdi
    file(&b.join("fresh-top"), 0.5);
    // eski dizin, derinde yeni dosya (canlı)
    file(&b.join("deep-live/a/b/c/new"), 0.1);
    for d in [
        "deep-live/a/b/c",
        "deep-live/a/b",
        "deep-live/a",
        "deep-live",
    ] {
        age(&b.join(d), 30.0);
    }
    // eski dizin içinde sembolik bağ (bozuk + dizine) yalnız eski dosyalarla: canlı değil
    file(&b.join("with-links/f"), 33.0);
    std::os::unix::fs::symlink(b.join("fresh-top"), b.join("with-links/to-fresh-file")).unwrap();
    std::os::unix::fs::symlink(b.join("yok"), b.join("with-links/broken")).unwrap();
    std::os::unix::fs::symlink(b.join("deep-live"), b.join("with-links/to-dir")).unwrap();
    age(&b.join("with-links"), 33.0);
    // 20000 dosya (sınırda, canlı DEĞİL) ve 20001 dosya (aşar, canlı)
    for (name, n) in [("big-20000", 20000usize), ("big-20001", 20001)] {
        let d = b.join(name);
        for i in 0..n {
            let sub = d.join(format!("s{}", i % 7));
            if i < 7 {
                fs::create_dir_all(&sub).unwrap();
            }
            let p = sub.join(format!("f{i}"));
            File::create(&p).unwrap();
            age(&p, 40.0);
        }
        age(&d, 40.0);
    }
    b
}

fn parity(sb: &Sandbox, args: &[&str]) {
    let mut a = vec!["cleanup-backups"];
    a.extend_from_slice(args);
    let py = sb.run(&py_cops(), &a);
    let before = snapshot(&sb.state());
    let rs = sb.run(&bin(), &a);
    assert_eq!(
        before,
        snapshot(&sb.state()),
        "Rust ağacı değiştirdi: {args:?}"
    );
    same(&py, &rs, &format!("{args:?}"));
}

#[test]
fn parity_dry_run_variants() {
    let sb = Sandbox::new();
    build(&sb);
    for args in [
        &[][..],
        &["--keep", "0"],
        &["--keep=0"],
        &["--keep", "1"],
        &["--keep=2"],
        &["--keep", "5"],
        &["--keep", "1000"],
        &["--keep", "-3"],
        &["--keep=-1"],
        &["--keep", "007"],
        &["--keep=1", "--keep", "3"],
    ] {
        parity(&sb, args);
    }
    // sanity: gerçekten eski girdi listeleniyor
    let o = sb.run(&bin(), ["cleanup-backups", "--keep", "0"]);
    let t = String::from_utf8_lossy(&o.stdout);
    assert!(
        t.contains("[dry-run] old-a") && t.contains("uygulamak için --apply"),
        "{t}"
    );
    assert!(
        !t.contains("big-20001") && !t.contains("deep-live") && !t.contains("chat-mirror"),
        "{t}"
    );
    assert!(t.contains("big-20000"), "{t}");
}

#[test]
fn parity_missing_empty_and_nondir() {
    let sb = Sandbox::new();
    parity(&sb, &[]); // backups yok
    let b = sb.state().join("backups");
    fs::create_dir_all(&b).unwrap();
    parity(&sb, &[]); // boş
    fs::remove_dir(&b).unwrap();
    fs::write(&b, b"x").unwrap();
    parity(&sb, &["--keep", "2"]); // dizin değil
}

#[test]
fn delegated_forms_match_python() {
    let sb = Sandbox::new();
    build(&sb);
    // Python dry-run'a düşen devredilmiş biçimler (--apply HİÇ koşulmaz)
    for args in [
        &["--keep", "+2"][..],
        &["--keep", " 2"],
        &["--keep", "2_0"],
        &["--ke", "1"],
        &["--kee=1"],
        &["-h"],
        &["--keep"],
        &["--keep", "x"],
        &["bogus"],
    ] {
        let mut a = vec!["cleanup-backups"];
        a.extend_from_slice(args);
        same(
            &sb.run(&py_cops(), &a),
            &sb.run(&bin(), &a),
            &format!("{args:?}"),
        );
    }
}

#[test]
fn apply_is_delegated_to_python() {
    // `--apply` Rust'ta yok: `COPS_PY` geçersizse devir hata verir ve ağaç DEĞİŞMEZ; Rust kendisi yazmaz.
    let sb = Sandbox::new();
    build(&sb);
    let before = snapshot(&sb.state());
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops")
        .args(["cleanup-backups", "--apply"]);
    let o = c.output().unwrap();
    assert_ne!(o.status.code(), Some(0));
    assert_eq!(before, snapshot(&sb.state()));
}

#[test]
fn rust_dry_run_needs_no_python() {
    let sb = Sandbox::new();
    build(&sb);
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops")
        .args(["cleanup-backups", "--keep", "1"]);
    let o = c.output().unwrap();
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(String::from_utf8_lossy(&o.stdout).contains("arşivlenecek"));
}
