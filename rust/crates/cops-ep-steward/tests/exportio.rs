//! `exportio` birim testleri (`docs/rs-ep-steward.md` §28): hedef yol kuralları, hedef metni okuma, iki aşamalı yazım. Hepsi
//! geçici dizinde; gerçek Python karşılaştırması `tests/review_export.rs`.
use cops_ep_steward::exportio::{
    prepare, read_target, stage, write_path, Built, Commit, Replace, WritePath,
};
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

#[test]
fn read_target_translates_newlines_and_refuses_odd_files() {
    let (_t, d) = dir();
    let p = format!("{d}/T.md");
    assert_eq!(read_target(&p).as_deref(), Some(""));
    std::fs::write(&p, "a\r\nb\rc\n").unwrap();
    assert_eq!(read_target(&p).as_deref(), Some("a\nb\nc\n"));
    std::fs::write(&p, [0xffu8]).unwrap();
    assert_eq!(read_target(&p), None);
    std::fs::remove_file(&p).unwrap();
    std::fs::create_dir(&p).unwrap();
    assert_eq!(read_target(&p), None);
}

#[test]
fn staging_changes_nothing_until_commit() {
    let (_t, d) = dir();
    let p = format!("{d}/T.md");
    std::fs::write(&p, "eski").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    let st = stage(&p, "yeni").unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "eski");
    drop(st);
    let names = |d: &str| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        names(&d),
        vec!["T.md"],
        "bırakılan hazırlık geçici dosya bıraktı"
    );
    let st = stage(&p, "yeni").unwrap();
    assert_eq!(st.commit_if_unchanged(Some("eski")), Replace::Done);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "yeni");
    assert_eq!(names(&d), vec!["T.md"]);
    // var olan hedefin izni korunur
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // okunduktan sonra değişen ya da o arada yaratılan hedefe dokunulmaz, geçici dosya kalmaz
    for before in [Some("eski"), None] {
        let st = stage(&p, "ezme").unwrap();
        assert_eq!(st.commit_if_unchanged(before), Replace::Changed);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "yeni");
        assert_eq!(names(&d), vec!["T.md"]);
    }
}

fn append_line(text: &str) -> Built {
    Some((Some(format!("{text}bulgu\n")), vec!["f1".to_string()]))
}

#[test]
fn commit_rebuilds_when_target_changed_meanwhile() {
    let (_t, d) = dir();
    let p = format!("{d}/TODO.md");
    std::fs::write(&p, "a\n").unwrap();
    let prepared = prepare(&p, &mut append_line).unwrap();
    std::fs::write(&p, "a\nbaskasi\n").unwrap(); // proje oturumu araya yazdı
    assert_eq!(
        prepared.commit(&mut append_line),
        Commit::Done(vec!["f1".to_string()])
    );
    assert_eq!(
        std::fs::read_to_string(&p).unwrap(),
        "a\nbaskasi\nbulgu\n"
    );
}

#[test]
fn commit_gives_up_when_target_keeps_changing() {
    let (_t, d) = dir();
    let p = format!("{d}/TODO.md");
    std::fs::write(&p, "a\n").unwrap();
    let mut n = 0;
    let mut noisy = |text: &str| -> Built {
        n += 1;
        std::fs::write(&p, format!("yazan {n}\n")).unwrap();
        append_line(text)
    };
    let prepared = prepare(&p, &mut noisy).unwrap();
    assert_eq!(prepared.commit(&mut noisy), Commit::Conflict);
    assert_eq!(n, 3);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "yazan 3\n");
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
}

#[test]
fn staging_fails_cleanly_when_directory_is_not_writable() {
    let (_t, d) = dir();
    let sub = format!("{d}/ro");
    std::fs::create_dir(&sub).unwrap();
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
    assert!(stage(&format!("{sub}/T.md"), "x").is_none());
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Path::new(&sub).read_dir().unwrap().next().is_none());
}
