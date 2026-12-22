//! `POST /api/hosts/remove` ↔ gerçek Python `hosts.remove_host` (geçici `CLAUDEOPS_DIR`): aynı başlangıç belgesi, aynı ad,
//! sonuç belgesi ve yanıt eşit. Python'a bırakılan durumlarda (bozuk / düzensiz) Rust DOKUNMAZ.
use cops_ep_hosts::hosts_remove::{apply, Outcome};
use cops_state::{StateDir, StateDocs};
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};

const PY: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops import hosts
print(json.dumps(hosts.remove_host(sys.argv[2])))
"#;

fn py_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

/// (yanıt, sonuç belgesi: dosya)
fn python(initial: &str, name: &str) -> (Value, String) {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("hosts.json"), initial).unwrap();
    let o = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .arg(name)
        .env_clear()
        .env("HOME", home.path())
        .env("CLAUDEOPS_DIR", home.path())
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert!(o.status.success(), "python failed");
    let reply: Value = serde_json::from_slice(&o.stdout).unwrap();
    let file = std::fs::read_to_string(home.path().join("hosts.json")).unwrap();
    (reply, file)
}

fn rust(initial: &str, name: &str) -> Option<String> {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("hosts.json");
    std::fs::write(&path, initial).unwrap();
    let docs = StateDocs::new(StateDir::at(home.path()));
    match apply(&docs, &path, name) {
        Outcome::Pass => None,
        Outcome::Done { .. } => Some(std::fs::read_to_string(&path).unwrap()),
    }
}

#[test]
fn result_document_matches_python() {
    let two = json!([
        {"name": "a", "base_url": "http://10.0.0.1:1", "token": "t1", "future": {"x": 1}},
        {"name": "b", "base_url": "http://10.0.0.2:1", "token": "t2", "grpc_url": "http://10.0.0.2:2", "extra_urls": ["http://10.0.0.3:1"]}
    ])
    .to_string();
    for (initial, name) in [
        (two.as_str(), "a"),
        (two.as_str(), "b"),
        (two.as_str(), "yok"),
        (two.as_str(), ""),
        ("[]", "a"),
    ] {
        let (preply, pfile) = python(initial, name);
        assert_eq!(preply, json!({"ok": true}), "{initial} / {name}");
        let rfile = rust(initial, name).expect("Rust üstlenmeli");
        let (p, r): (Value, Value) = (
            serde_json::from_str(&pfile).unwrap(),
            serde_json::from_str(&rfile).unwrap(),
        );
        assert_eq!(p, r, "{initial} / {name}");
    }
}

#[test]
fn corrupt_and_irregular_are_left_to_python() {
    for initial in [
        "{\"a\": 1}",
        "[1, {\"name\": \"a\"}]",
        "[{\"base_url\": \"x\"}]",
    ] {
        assert!(rust(initial, "a").is_none(), "{initial}");
    }
}
