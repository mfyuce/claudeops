//! `GET /api/cli/status` yerel dalı ↔ gerçek Python `cli_install.all_cli_status` (geçici `CLAUDEOPS_DIR`, kontrollü `PATH`,
//! sahte çalıştırılabilir dosyalar): yanıt eşit.
use cops_ep_hosts::cli_status::{all_status, read_settings};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

const PY: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops import cli_install
print(json.dumps({"ok": True, "clis": cli_install.all_cli_status()}))
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn exe(path: &Path, mode: u32) {
    std::fs::write(path, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn python(state: &Path, home: &Path, path_env: &str) -> Value {
    let py = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let o = Command::new("/usr/bin/python3")
        .args(["-c", PY])
        .arg(py)
        .env_clear()
        .env("HOME", home)
        .env("CLAUDEOPS_DIR", state)
        .env("PATH", path_env)
        .env("PYTHONUSERBASE", user_base())
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn status_matches_python() {
    let root = tempfile::tempdir().unwrap();
    let (state, home, bin1, bin2) = (
        root.path().join("state"),
        root.path().join("home"),
        root.path().join("bin1"),
        root.path().join("bin2"),
    );
    for d in [&state, &home, &bin1, &bin2] {
        std::fs::create_dir_all(d).unwrap();
    }
    exe(&bin1.join("claude"), 0o755);
    exe(&bin2.join("codex"), 0o755);
    exe(&bin2.join("copilot"), 0o644); // çalıştırılamaz
    std::fs::create_dir(bin1.join("agy")).unwrap(); // dizin
    exe(&home.join("mycodex"), 0o755);
    let path_env = format!("{}:{}:/nonexistent", bin1.display(), bin2.display());
    let cases: Vec<Value> = vec![
        json!({}),
        json!({"cli_managed": {"claude": true, "codex": 0}}),
        json!({"provider_bin": {"codex": format!("{}/mycodex", home.display())}}),
        json!({"provider_bin": {"codex": "~/mycodex", "claude": "  "}}),
        json!({"provider_bin": {"codex": "/yok/codex", "claude": "claude", "agy": 5}}),
        json!({"provider_bin": ["x"], "cli_managed": ""}),
        json!({"provider_bin": "x", "cli_managed": []}),
    ];
    for (i, settings) in cases.iter().enumerate() {
        std::fs::write(state.join("settings.json"), settings.to_string()).unwrap();
        let want = python(&state, &home, &path_env);
        let got = all_status(
            &read_settings(&state),
            Some(&path_env),
            Some(home.to_str().unwrap()),
        )
        .expect("Rust üstlenmeli");
        assert_eq!(got, want, "case {i}: {settings}");
    }
}

#[test]
fn missing_or_broken_settings_are_defaults() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    for body in [None, Some("{bozuk"), Some("[1]")] {
        let state = tempfile::tempdir_in(root.path()).unwrap();
        if let Some(b) = body {
            std::fs::write(state.path().join("settings.json"), b).unwrap();
        }
        let want = python(state.path(), &home, "/nonexistent");
        let got = all_status(&read_settings(state.path()), Some("/nonexistent"), None).unwrap();
        assert_eq!(got, want, "{body:?}");
    }
}
