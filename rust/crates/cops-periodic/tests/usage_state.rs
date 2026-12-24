//! U1: `usage_state.set_all` / `auth_backoff` ↔ Python (aynı çağrı dizisi -> aynı dosya içeriği ve aynı backoff kümesi).
use cops_periodic::usage_state::{auth_backoff, set_all};
use cops_state::json::{Json, Map};
use cops_state::StateDir;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, json, os
sys.path.insert(0, sys.argv[1])
from claudeops import usage_state as u
steps = json.load(sys.stdin)
out = []
for s in steps:
    u.set_all(s["providers"], now=s["now"], source=s["source"])
    out.append({"file": json.load(open(u.STATE_PATH)), "backoff": sorted(u.auth_backoff(s["now"] + s["probe"]))})
json.dump(out, sys.stdout)
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

#[test]
fn matches_python() {
    let ent = |a: u32| serde_json::json!([{"label": "5h", "pct": a}]);
    let steps = serde_json::json!([
        {"now": 1000.5, "source": "periodic", "probe": 10, "providers": {
            "claude": {"supported": true, "available": true, "checked_via": "fresh", "entries": ent(10)},
            "agy": {"supported": true, "available": false, "reason": "auth_required"},
            "codex": {"supported": true, "available": false, "reason": "no_account_usage", "note": "x"},
            "bozuk": 5}},
        // claude okunamadı: eski başarılı değer korunur, stale_data
        {"now": 1300.0, "source": "tick", "probe": 3500, "providers": {
            "claude": {"supported": true, "available": false, "reason": "read_failed"},
            "agy": {"supported": true, "available": false, "reason": "auth_required"}}},
        // claude yine okunamadı: son iyi değer ve ok_at eski başarıdan taşınır
        {"now": 1600.0, "source": "panel", "probe": 4000, "providers": {
            "claude": {"supported": true, "available": false, "reason": "not_installed"}}},
        {"now": 1700.0, "source": "tick", "probe": 0, "providers": {
            "claude": {"supported": true, "available": false, "reason": "read_failed"}}},
        // geri geldi
        {"now": 1900.0, "source": "panel", "probe": 0, "providers": {
            "claude": {"supported": true, "available": true, "checked_via": "fresh_tui", "entries": ent(20)},
            "agy": {"supported": true, "available": true, "entries": ent(1)}}},
    ]);
    let mut ch = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .env_clear()
        .env("HOME", "/nonexistent")
        .env(
            "CLAUDEOPS_DIR",
            std::env::temp_dir().join(format!("us{}", std::process::id())),
        )
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pydir = std::env::temp_dir().join(format!("us{}", std::process::id()));
    std::fs::create_dir_all(&pydir).unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(steps.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&pydir);
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let py: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let d = tempfile::tempdir().unwrap();
    let dir = StateDir::at(d.path());
    for (i, s) in steps.as_array().unwrap().iter().enumerate() {
        let provs = match Json::parse(&s["providers"].to_string()).unwrap() {
            Json::Object(m) => m,
            _ => Map::new(),
        };
        let now = s["now"].as_f64().unwrap();
        set_all(&dir, &provs, now, s["source"].as_str().unwrap()).unwrap();
        let file: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(d.path().join("usage_state.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(file, py[i]["file"], "adım {i} dosya");
        if (1..=3).contains(&i) {
            assert_eq!(
                file["providers"]["claude"]["entries"],
                ent(10),
                "adım {i}: son iyi değer"
            );
        }
        let probe = s["probe"].as_f64().unwrap();
        assert_eq!(
            serde_json::json!(auth_backoff(&dir, now + probe)),
            py[i]["backoff"],
            "adım {i} backoff"
        );
    }
}
