//! D4 küçük birim sınamaları (süreç AÇMAZ): artımlı UTF-8, ders kırpma, `.rc`/`/proc` okuyucuları, claude güveni, agy HOME,
//! izin/dizin kipleri, `killpg` korumaları.
use cops_review_run::fsx::*;
use cops_review_run::lesson::{lesson_line, prune_lessons, AUTO_TAG, FILE_MAX};
use cops_review_run::sys::killpg;
use std::os::unix::fs::PermissionsExt;

#[test]
fn utf8_stream_holds_split_sequences_and_replaces_invalid_bytes() {
    let mut d = Utf8Stream::default();
    let bytes = "ğüş".as_bytes();
    let (a, b) = bytes.split_at(1); // ğ (2 bayt) ortasından kes
    assert_eq!(d.push(a), "");
    assert_eq!(d.push(b), "ğüş");
    assert_eq!(d.push(&[b'a', 0xFF, b'b']), "a\u{FFFD}b");
    assert_eq!(d.push(&[0xE6, 0xBC]), ""); // yarım 3 baytlık dizi
    assert_eq!(d.finish(), "\u{FFFD}");
    assert_eq!(d.finish(), "");
}

#[test]
fn prune_keeps_the_last_auto_lines_and_every_manual_line() {
    let mut t = String::from("# başlık\n");
    for i in 0..(FILE_MAX + 5) {
        t.push_str(&format!("{AUTO_TAG}satır {i}\n"));
        if i == 3 {
            t.push_str("elle not\n");
        }
    }
    let p = prune_lessons(&t, FILE_MAX);
    assert!(p.starts_with("# başlık\n"));
    assert!(p.contains("elle not\n"), "elle not silinmez");
    assert_eq!(p.matches(AUTO_TAG).count(), FILE_MAX);
    assert!(!p.contains("satır 4\n") && p.contains(&format!("satır {}\n", FILE_MAX + 4)));
    assert_eq!(prune_lessons("x\n", FILE_MAX), "x\n");
    assert_eq!(prune_lessons(&t, 0), t);
}

#[test]
fn lesson_line_matches_python_format() {
    let l = lesson_line(
        "2026-12-11 13:20",
        "p",
        "glm-5.3",
        "error",
        "  boom \n",
        &[],
    );
    assert_eq!(
        l,
        "- [otomatik] 2026-12-11 13:20 proje=p model=glm-5.3 durum=error hata=boom: ucli bu model/proje çiftinde review'u bitiremedi; nedenini araştır, TODO/TBD yap, düzelt.\n"
    );
}

#[test]
fn proc_start_and_rc_readers() {
    assert!(!proc_start(std::process::id()).is_empty());
    assert_eq!(proc_start(4_000_000_000), "");
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("x.rc");
    assert_eq!(read_rc(p.to_str().unwrap()), None);
    std::fs::write(&p, "143").unwrap();
    assert_eq!(read_rc(p.to_str().unwrap()), Some(143));
    std::fs::write(&p, "bozuk").unwrap();
    assert_eq!(read_rc(p.to_str().unwrap()), None);
}

#[test]
fn killpg_ignores_pid_one_and_below_and_overflow() {
    assert!(!killpg(0, 9));
    assert!(!killpg(1, 9));
    assert!(!killpg(u32::MAX, 0));
}

#[test]
fn claude_trust_is_idempotent_ascii_json_and_keeps_other_keys() {
    let d = tempfile::tempdir().unwrap();
    let cj = d.path().join(".claude.json");
    std::fs::write(&cj, r#"{"theme": "light", "projects": {"/x": {"a": 1}}}"#).unwrap();
    let cj = cj.to_str().unwrap();
    ensure_claude_trust(cj, "/proj/ğ").unwrap();
    let t = std::fs::read_to_string(cj).unwrap();
    assert!(t.is_ascii(), "json.dump ensure_ascii=True: {t}");
    assert!(t.contains("\"theme\": \"light\"") && t.contains("hasCompletedOnboarding"));
    assert!(t.contains("/proj/\\u011f") && t.contains("hasTrustDialogAccepted\": true"));
    let before = std::fs::metadata(cj).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    ensure_claude_trust(cj, "/proj/ğ").unwrap(); // zaten onaylı: yazmaz
    assert_eq!(std::fs::metadata(cj).unwrap().modified().unwrap(), before);
    // bozuk dosya sıfırdan kurulur
    std::fs::write(cj, "{bozuk").unwrap();
    ensure_claude_trust(cj, "/y").unwrap();
    assert!(std::fs::read_to_string(cj).unwrap().contains("\"/y\""));
}

#[test]
fn agy_home_copies_tokens_privately_and_sets_modes() {
    let d = tempfile::tempdir().unwrap();
    let (root, real) = (d.path().join("root"), d.path().join("home"));
    let real_cli = real.join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&real_cli).unwrap();
    std::fs::write(real_cli.join("antigravity-oauth-token"), "T").unwrap();
    std::fs::create_dir_all(&root).unwrap();
    let r = root.to_str().unwrap();
    let h = agy_home(r, "/p", &["ls".into()], real.to_str().unwrap(), 2, 1.7e9).unwrap();
    assert_eq!(h, format!("{r}/agy_home_2"));
    let cli = format!("{h}/.gemini/antigravity-cli");
    let mode = |p: &str| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&cli), 0o700);
    assert_eq!(mode(&format!("{cli}/antigravity-oauth-token")), 0o600);
    assert_eq!(
        std::fs::read_to_string(format!("{cli}/antigravity-oauth-token")).unwrap(),
        "T"
    );
    assert!(!std::path::Path::new(&format!("{cli}/installation_id")).exists());
    assert_eq!(mode(&format!("{h}/tmp")), 0o700);
    assert!(std::fs::read_to_string(format!("{cli}/settings.json"))
        .unwrap()
        .contains("command(ls)"));
    // hedef symlink ise izlenmez, yerine yeni dosya konur
    let victim = d.path().join("victim");
    std::fs::write(&victim, "dokunma").unwrap();
    std::fs::remove_file(format!("{cli}/antigravity-oauth-token")).unwrap();
    std::os::unix::fs::symlink(&victim, format!("{cli}/antigravity-oauth-token")).unwrap();
    agy_home(r, "/p", &["ls".into()], real.to_str().unwrap(), 2, 1.7e9).unwrap();
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "dokunma");
    assert_eq!(
        std::fs::read_to_string(format!("{cli}/antigravity-oauth-token")).unwrap(),
        "T"
    );
}

#[test]
fn old_agy_tmp_leftovers_are_pruned() {
    let d = tempfile::tempdir().unwrap();
    let tmp = d.path().join("tmp");
    std::fs::create_dir_all(tmp.join("dir")).unwrap();
    std::fs::write(tmp.join("old"), "x").unwrap();
    // 1 günden ileri bir "şimdi": her şey eski sayılır
    prune_agy_tmp(tmp.to_str().unwrap(), wall_now() + 3.0 * 86400.0).unwrap();
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

#[test]
fn agy_log_scan_finds_the_first_new_log_only() {
    let d = tempfile::tempdir().unwrap();
    let ld = d.path().to_str().unwrap();
    std::fs::write(d.path().join("cli-old.log"), "ESKI").unwrap();
    std::fs::write(d.path().join("notes.txt"), "x").unwrap();
    let before = agy_log_names(ld);
    assert_eq!(before.len(), 1);
    std::fs::write(d.path().join("cli-new.log"), "YENI label").unwrap();
    assert_eq!(
        first_new_agy_log(ld, wall_now() - 5.0, &before),
        "YENI label"
    );
    assert_eq!(first_new_agy_log(ld, wall_now() + 100.0, &before), "");
    assert_eq!(first_new_agy_log("/yok/dizin", 0.0, &before), "");
}

#[test]
fn oserror_text_is_python_shaped() {
    let e = std::fs::read("/yok/dosya-xyz").unwrap_err();
    assert_eq!(
        py_oserror(&e, Some("/yok")),
        "[Errno 2] No such file or directory: '/yok'"
    );
    assert_eq!(py_oserror(&e, None), "[Errno 2] No such file or directory");
}

#[test]
fn makedirs_gives_only_the_leaf_its_mode() {
    let d = tempfile::tempdir().unwrap();
    let leaf = d.path().join("a/b/c");
    makedirs_leaf_mode(leaf.to_str().unwrap(), 0o700).unwrap();
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&leaf), 0o700);
    assert_ne!(
        mode(&d.path().join("a/b")),
        0o700,
        "ara dizin 0700 olmamalı (Python 3.7+)"
    );
    makedirs_leaf_mode(leaf.to_str().unwrap(), 0o700).unwrap(); // exist_ok
}

#[test]
fn uniq_tmp_names_differ() {
    assert_ne!(uniq_tmp("/x/y"), uniq_tmp("/x/y"));
}
