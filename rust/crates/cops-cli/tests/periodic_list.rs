//! `periodic list` (C7, Rust'ta salt okur) ↔ Python `py/cops periodic` çıktısı: aynı `periodic.json` + `periodic_state.json` ile BAYT eşit.
//! Rust'ın bilmediği biçimde `None` (Python'a devir); durum DB'si hiç oluşturulmaz.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, io, contextlib, argparse
sys.path.insert(0, sys.argv[1])
from claudeops.commands import periodic_cmd
buf = io.StringIO()
with contextlib.redirect_stdout(buf):
    rc = periodic_cmd.run(argparse.Namespace(pcmd=None))
sys.stdout.write(buf.getvalue())
sys.exit(rc)
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn python(dir: &Path) -> (i32, String) {
    let o = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .env_clear()
        .env("HOME", dir)
        .env("CLAUDEOPS_DIR", dir)
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8(o.stdout).unwrap(),
    )
}

fn case(periodic: Option<&str>, state: Option<&str>) {
    let d = tempfile::tempdir().unwrap();
    if let Some(p) = periodic {
        std::fs::write(d.path().join("periodic.json"), p).unwrap();
    }
    if let Some(s) = state {
        std::fs::write(d.path().join("periodic_state.json"), s).unwrap();
    }
    let (rc, py) = python(d.path());
    assert_eq!(rc, 0, "python: {py}");
    let rs = cops_cli::periodic_cmd::list(d.path().to_str().unwrap())
        .unwrap_or_else(|| panic!("Rust devretti: {periodic:?} {state:?}"));
    assert_eq!(rs, py, "periodic: {periodic:?}\nstate: {state:?}");
    assert!(
        !d.path().join("periodic.db").exists(),
        "list durum DB'si oluşturmaz"
    );
}

#[test]
fn list_matches_python() {
    case(None, None);
    case(
        Some(
            r#"{"jobs":{"host_probe":{"interval_hours":1},"model_watch":{"schedule":"*/10 * * * *"},"usage_refresh":{"enabled":"off"}}}"#,
        ),
        Some(
            r#"{"host_probe":{"last_start":1700000000.5,"last_ok":true,"last_msg":"3 host, 6 adres, 6 erişilebilir"},
                 "model_watch":{"last_start":1700003600,"last_ok":false,"last_msg":"hata: x"},
                 "orphan_watch":{"last_start":0,"last_ok":true,"last_msg":"ğüşiöç çok uzun bir ileti çok uzun bir ileti çok uzun bir ileti çok uzun bir ileti çok uzun bir ileti çok uzun"}}"#,
        ),
    );
    case(
        Some(
            r#"{"jobs":{"yedek":{"kind":"command","command":"true","schedule":"0 9 * * *","enabled":"on"}}}"#,
        ),
        None,
    );
    case(
        Some(
            r#"{"jobs":{"disk_clean":{"interval_hours":6.5,"enabled":"on"},"chat_backup":{"enabled":true}}}"#,
        ),
        Some(r#"{"disk_clean":{"last_ok":true}}"#),
    );
}

#[test]
fn list_hands_over_unknown_shapes() {
    // bozuk durum dosyası: Rust kesin bilmez
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("periodic_state.json"), "{bozuk").unwrap();
    assert_eq!(
        cops_cli::periodic_cmd::list(d.path().to_str().unwrap()),
        None
    );
    let _ = std::io::stdout().flush();
}
