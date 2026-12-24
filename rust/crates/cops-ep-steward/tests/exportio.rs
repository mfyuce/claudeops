//! `exportio` birim testleri (`docs/rs-ep-steward.md` §28): hedef yol kuralları, hedef metni okuma, sona ekleme. Hepsi
//! geçici dizinde; gerçek Python karşılaştırması `tests/review_export.rs`.
use cops_ep_steward::exportio::{append_export, write_path, Append, Built, WritePath};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn dir() -> (tempfile::TempDir, String) {
    let t = tempfile::tempdir().unwrap();
    let d = std::fs::canonicalize(t.path()).unwrap();
    let s = d.to_string_lossy().into_owned();
    (t, s)
}

#[test]
fn plain_target_and_missing_target_are_paths() {
    let (_t, d) = dir();
    assert_eq!(
        write_path(&d, "TODO.md"),
        WritePath::Path(format!("{d}/TODO.md"))
    );
    std::fs::write(format!("{d}/TODO.md"), "x").unwrap();
    assert_eq!(
        write_path(&d, "TODO.md"),
        WritePath::Path(format!("{d}/TODO.md"))
    );
}

#[test]
fn symlink_rules() {
    let (_t, d) = dir();
    let main = format!("{d}/main");
    let wt = format!("{d}/wt");
    std::fs::create_dir_all(format!("{main}/.git/worktrees/wt")).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(format!("{main}/TODO.md"), "ana").unwrap();
    std::os::unix::fs::symlink(format!("{main}/TODO.md"), format!("{wt}/TODO.md")).unwrap();
    // `.git` dosyası yok: red
    assert_eq!(write_path(&wt, "TODO.md"), WritePath::Refused);
    std::fs::write(
        format!("{wt}/.git"),
        format!("gitdir: {main}/.git/worktrees/wt\n"),
    )
    .unwrap();
    assert_eq!(
        write_path(&wt, "TODO.md"),
        WritePath::Path(format!("{main}/TODO.md"))
    );
    // başka ad: red
    std::fs::write(format!("{main}/BASKA.md"), "x").unwrap();
    std::fs::remove_file(format!("{wt}/TODO.md")).unwrap();
    std::os::unix::fs::symlink(format!("{main}/BASKA.md"), format!("{wt}/TODO.md")).unwrap();
    assert_eq!(write_path(&wt, "TODO.md"), WritePath::Refused);
    // worktree dizinine uymayan gitdir: red
    std::fs::remove_file(format!("{wt}/TODO.md")).unwrap();
    std::os::unix::fs::symlink(format!("{main}/TODO.md"), format!("{wt}/TODO.md")).unwrap();
    std::fs::write(format!("{wt}/.git"), "gitdir: /baska/.git/worktrees/wt").unwrap();
    assert_eq!(write_path(&wt, "TODO.md"), WritePath::Refused);
    // gitdir ön eki yok: red
    std::fs::write(format!("{wt}/.git"), "yanlis").unwrap();
    assert_eq!(write_path(&wt, "TODO.md"), WritePath::Refused);
    // göreli gitdir: Python süreç dizinine göre çözer, belirsiz = Python'a
    std::fs::write(format!("{wt}/.git"), "gitdir: ../main/.git/worktrees/wt").unwrap();
    assert_eq!(write_path(&wt, "TODO.md"), WritePath::Defer);
    // büyük `.git` dosyası: belirsiz
    std::fs::write(format!("{wt}/.git"), "x".repeat(5000)).unwrap();
    assert_eq!(write_path(&wt, "TODO.md"), WritePath::Defer);
    // hedef düz dosya değil (dizin): bağ onu gösteriyorsa red
    std::fs::write(
        format!("{wt}/.git"),
        format!("gitdir: {main}/.git/worktrees/wt"),
    )
    .unwrap();
    std::fs::create_dir_all(format!("{main}/D/TODO.md")).unwrap();
    std::fs::remove_file(format!("{wt}/TODO.md")).unwrap();
    std::os::unix::fs::symlink(format!("{main}/D/TODO.md"), format!("{wt}/TODO.md")).unwrap();
    assert_eq!(write_path(&wt, "TODO.md"), WritePath::Refused);
    // kopuk bağ: red
    std::fs::remove_file(format!("{wt}/TODO.md")).unwrap();
    std::os::unix::fs::symlink(format!("{d}/yok"), format!("{wt}/TODO.md")).unwrap();
    assert_eq!(write_path(&wt, "TODO.md"), WritePath::Refused);
}

fn append_line(text: &str) -> Built {
    if text.contains("bulgu") {
        return Some((None, Vec::new()));
    }
    let sep = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    Some((Some(format!("{text}{sep}bulgu\n")), vec!["f1".to_string()]))
}

#[test]
fn append_keeps_existing_bytes_and_mode() {
    let (_t, d) = dir();
    let p = format!("{d}/T.md");
    std::fs::write(&p, b"a\r\nb\xff").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        append_export(&p, &mut append_line),
        Append::Done(vec!["f1".to_string()])
    );
    assert_eq!(std::fs::read(&p).unwrap(), b"a\r\nb\xff\nbulgu\n");
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        append_export(&p, &mut append_line),
        Append::Done(Vec::new())
    );
}

#[test]
fn append_keeps_line_added_meanwhile() {
    let (_t, d) = dir();
    let p = format!("{d}/TODO.md");
    std::fs::write(&p, "a\n").unwrap();
    let mut noisy = |text: &str| -> Built {
        let mut other = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        std::io::Write::write_all(&mut other, b"baskasi\n").unwrap(); // proje oturumu araya yazdı
        append_line(text)
    };
    assert_eq!(
        append_export(&p, &mut noisy),
        Append::Done(vec!["f1".to_string()])
    );
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "a\nbaskasi\nbulgu\n");
}

#[test]
fn append_gives_up_when_target_keeps_being_replaced() {
    let (_t, d) = dir();
    let p = format!("{d}/TODO.md");
    std::fs::write(&p, "a\n").unwrap();
    let mut n = 0;
    let mut noisy = |_: &str| -> Built {
        n += 1;
        let tmp = format!("{d}/tmp");
        std::fs::write(&tmp, format!("yazan {n}\n")).unwrap();
        std::fs::rename(&tmp, &p).unwrap();
        Some((Some("a\nbulgu\n".to_string()), vec!["f1".to_string()]))
    };
    assert_eq!(append_export(&p, &mut noisy), Append::Conflict);
    assert_eq!(n, 3);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "yazan 3\n");
}

#[test]
fn append_refuses_symlink_and_directory() {
    let (_t, d) = dir();
    let p = format!("{d}/TODO.md");
    std::os::unix::fs::symlink(format!("{d}/yok"), &p).unwrap();
    assert_eq!(append_export(&p, &mut append_line), Append::Failed);
    assert!(!Path::new(&format!("{d}/yok")).exists());
    std::fs::remove_file(&p).unwrap();
    std::fs::create_dir(&p).unwrap();
    assert_eq!(append_export(&p, &mut append_line), Append::Failed);
}
