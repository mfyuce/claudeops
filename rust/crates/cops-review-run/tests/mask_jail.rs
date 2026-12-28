//! `forbidden_mounts` / `mask_jail` (Python `web_review.py`): geçici dizinde sahte dosyalar; süreç AÇILMAZ, bwrap ÇALIŞMAZ.
use cops_review_run::argv::{bwrap_jail, forbidden_mounts, mask_jail, MASK_MAX};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::Path;

fn touch(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, "x").unwrap();
}

fn tmp() -> (tempfile::TempDir, std::path::PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let r = std::fs::canonicalize(t.path()).unwrap();
    (t, r)
}

fn st(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

fn paths(v: &[String]) -> Vec<std::path::PathBuf> {
    v.iter().map(Into::into).collect()
}

fn jail(home: &str) -> Vec<String> {
    let argv: Vec<String> = ["/opt/agy", "--print=p"].map(String::from).to_vec();
    bwrap_jail(&argv, home, "bwrap")
}

#[test]
fn finds_files_dirs_and_symlink_targets() {
    let (_t, base) = tmp();
    let (cwd, out) = (base.join("proj"), base.join("out"));
    for f in [
        "proj/.env",
        "proj/sub/x.pem",
        "proj/sub/ok.txt",
        "proj/tokens/inner/.env",
        "proj/.git/refs/heads/token-fix",
        "proj/.git/.env",
        "proj/plain/secret.txt",
        "out/real.pem",
        "out/innocent",
    ] {
        touch(&base.join(f));
    }
    // bağ adı uymuyor, hedef adı uyuyor (hedef cwd dışında)
    symlink(out.join("real.pem"), cwd.join("link1")).unwrap();
    // bağ adı uyuyor, hedef adı uymuyor
    symlink(out.join("innocent"), cwd.join("my_token")).unwrap();
    // kopuk bağ ve cwd'yi içeren hedefe bağ: maskelenmez
    symlink(out.join("yok.pem"), cwd.join("dangling.pem")).unwrap();
    symlink(&base, cwd.join("token_up")).unwrap();
    // uymayan dizin bağının içine inilmez
    touch(&base.join("other/.env"));
    symlink(base.join("other"), cwd.join("otherdir")).unwrap();

    let (files, dirs) = forbidden_mounts(&st(&cwd), &[]);
    let mut want = vec![
        st(&cwd.join(".env")),
        st(&cwd.join("sub/x.pem")),
        st(&out.join("real.pem")),
        st(&out.join("innocent")),
    ];
    want.sort();
    assert_eq!(files, paths(&want));
    assert_eq!(dirs, vec![cwd.join("tokens")]);
}

#[test]
fn protected_paths_are_not_masked() {
    let (_t, base) = tmp();
    let cwd = base.join("proj");
    touch(&cwd.join("token_home/.env"));
    touch(&cwd.join("token_bin/agy"));
    touch(&cwd.join("credentials"));
    let home = st(&cwd.join("token_home"));
    let bin = st(&cwd.join("token_bin/agy"));
    // HOME taranmaz; ikiliyi içeren eşleşen dizin maskelenmez ama içi taranır
    let (files, dirs) = forbidden_mounts(&st(&cwd), &[&home, &bin]);
    assert_eq!(files, vec![cwd.join("credentials")]);
    assert!(dirs.is_empty(), "{dirs:?}");
}

#[test]
fn mask_jail_inserts_before_separator() {
    let (_t, base) = tmp();
    let cwd = base.join("proj");
    touch(&cwd.join(".env"));
    touch(&cwd.join("tokens/a"));
    let argv = jail("/h");
    let got = mask_jail(&argv, "/h", &st(&cwd)).unwrap();
    let i = argv.iter().position(|a| a == "--").unwrap();
    let (env, tok) = (st(&cwd.join(".env")), st(&cwd.join("tokens")));
    let mut want = argv[..i].to_vec();
    want.extend(
        [
            "--ro-bind",
            "/dev/null",
            &env,
            "--tmpfs",
            &tok,
            "--remount-ro",
            &tok,
        ]
        .map(String::from),
    );
    want.extend_from_slice(&argv[i..]);
    assert_eq!(got, want);
}

#[test]
fn over_limit_is_an_error() {
    let (_t, base) = tmp();
    for i in 0..MASK_MAX {
        touch(&base.join(format!("{i}.pem")));
    }
    assert!(mask_jail(&jail("/h"), "/h", &st(&base)).is_ok());
    touch(&base.join("son.pem"));
    assert_eq!(
        mask_jail(&jail("/h"), "/h", &st(&base)).unwrap_err(),
        format!(
            "agy kafesi: {} yasak yol var, sınır {MASK_MAX}; maskesiz başlatılmadı",
            MASK_MAX + 1
        )
    );
}

#[test]
fn non_utf8_forbidden_path_never_starts_unmasked() {
    let (_t, base) = tmp();
    let name = std::ffi::OsStr::from_bytes(b"\xff.pem");
    std::fs::write(base.join(name), "x").unwrap();
    assert!(mask_jail(&jail("/h"), "/h", &st(&base)).is_err());
}
