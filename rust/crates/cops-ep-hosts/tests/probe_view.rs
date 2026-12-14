//! `GET /api/hosts` okuyucusu: `probe_view::public_view` ↔ Python `host_probe.public_view` (aynı `host_probe.json`, deterministik
//! girdiler; ağ yok). `fail_rate` Python float: JSON değerleri sayısal eşitlikle karşılaştırılır (0.0 == 0).
use cops_ep_hosts::probe_view::{load_store, public_view};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const PY: &str = r#"
import sys, json, os
sys.path.insert(0, sys.argv[1])
from claudeops import host_probe
host_probe._cache["mtime"] = None
case = json.load(sys.stdin)
json.dump({n: host_probe.public_view(n) for n in case["names"]}, sys.stdout)
"#;

fn py_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

fn python(dir: &Path, names: &[&str]) -> Value {
    let mut ch = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .env_clear()
        .env("HOME", dir)
        .env("CLAUDEOPS_DIR", dir)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(json!({"names": names}).to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(o.status.success(), "python failed");
    serde_json::from_slice(&o.stdout).unwrap()
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn url(ok: Value, window: Value) -> Value {
    json!({"ok": ok, "ms": 40, "avg_ms": 41, "fails": 0, "total": 9, "total_fail": 1, "err": "", "at": 1700000000.5,
           "window": window, "samples": [40, 42]})
}

#[test]
fn public_view_matches_python() {
    let dir = tempfile::tempdir().unwrap();
    let w12: Vec<Value> = (0..12).map(|i| json!(100 + i * 10)).collect();
    let mixed: Vec<Value> = vec![
        json!(100),
        Value::Null,
        json!(300),
        json!(250),
        Value::Null,
        json!(125),
    ];
    let store = json!({"updated_at": 1.0, "hosts": {
        "a": {"urls": {
            "https://slow": url(json!(true), json!([900, 950, 1000])),
            "https://fast": url(json!(true), Value::Array(w12.clone())),
            "https://flaky": url(json!(false), Value::Array(mixed.clone())),
            "https://none": url(json!(false), json!([null, null, null])),
            "https://empty": url(json!(true), json!([])),
            "https://half": url(json!(true), json!([1, 2])),
            "https://tie1": url(json!(true), json!([500])),
            "https://tie2": url(json!(false), json!([500])),
            "https://nowin": {"ok": true},
        }},
        "b": {"urls": {}},
        "c": {}
    }});
    std::fs::write(dir.path().join("host_probe.json"), store.to_string()).unwrap();
    let names = ["a", "b", "c", "yok"];
    let want = python(dir.path(), &names);
    let got = load_store(dir.path());
    for n in names {
        let g = public_view(&got, n);
        assert!(same(&g, &want[n]), "{n}: rust {g}\npython {}", want[n]);
    }
}

#[test]
fn bad_or_missing_store_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(public_view(&load_store(dir.path()), "a"), json!([]));
    std::fs::write(dir.path().join("host_probe.json"), "{bozuk").unwrap();
    assert_eq!(public_view(&load_store(dir.path()), "a"), json!([]));
    std::fs::write(dir.path().join("host_probe.json"), r#"{"hosts": [1]}"#).unwrap();
    assert_eq!(public_view(&load_store(dir.path()), "a"), json!([]));
}
