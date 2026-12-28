//! `cops-stewardd` argüman denetimi: güvensiz `--apply` birleşimleri açılışta reddedilir (çıkış 2), hiçbir şey yazılmaz.
use std::process::Command;

/// (çıkış kodu, stderr); `extra` = zorunlu yolların yanına eklenenler.
fn run(extra: &[&str]) -> (Option<i32>, String) {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let state = d.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_cops-stewardd"))
        .env("HOME", d)
        .env("CLAUDEOPS_DIR", &state)
        .arg("--state-dir")
        .arg(&state)
        .arg("--status-file")
        .arg(d.join("status.json"))
        .args(extra)
        .output()
        .unwrap();
    assert_eq!(
        std::fs::read_dir(&state).unwrap().count(),
        0,
        "reddedilen açılış durum dizinine yazdı"
    );
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// R1-06: olgusuz görünümle eylem uygulanmaz.
#[test]
fn apply_needs_live_facts() {
    let (code, err) = run(&["--own-engine", "--apply", "--interval", "60"]);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("--apply needs --live-facts"), "{err}");
}

/// R1-10: okunamayan/boş gizliyle açılmaz.
#[test]
fn empty_or_missing_secret_refuses_to_start() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("secret");
    let args = |p: &str| run(&["--once", "--listen", "127.0.0.1:0", "--secret-file", p]);
    let p = f.to_string_lossy().into_owned();
    let (code, err) = args(&p);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("--secret-file"), "{err}");
    std::fs::write(&f, "\n").unwrap();
    let mode = |m: u32| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(m)).unwrap();
    };
    mode(0o600);
    let (code, err) = args(&p);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("boş gizli"), "{err}");
    // S25: grup/diğer okuyabilen gizli dosyasıyla açılmaz
    std::fs::write(&f, "abc\n").unwrap();
    mode(0o644);
    let (code, err) = args(&p);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("0600"), "{err}");
}

/// R1-14: `--once --apply` hiçbir zaman eylem uygulamazdı; sağlıklı görünmesin.
#[test]
fn once_with_apply_is_refused() {
    let (code, err) = run(&["--own-engine", "--live-facts", "--apply", "--once"]);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("--once and --apply"), "{err}");
}
