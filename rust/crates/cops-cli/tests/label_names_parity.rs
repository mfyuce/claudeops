//! `labels.py::valid_name` ve `key_for(name)` (blueprint yok) <-> `cops_cli::label_cmd::{valid_name, key_for}`: aynı girdiler
//! gerçek `claudeops.labels`e verilir. CLI sözleşmesi: ad yazdırılabilir ASCII değilse (Unicode `\d`, sondaki satır sonu...)
//! Rust DEVRETMELİ (`label_cmd::parse`/`label_write_cmd::parse` = None); devretmiyorsa `key_for` Python ile eşit olmalı.
#[path = "../../cops-ep-registry/tests/common/label_vectors.rs"]
mod label_vectors;
use cops_cli::{label_cmd, label_write_cmd};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

/// Python oracle: stdin JSON `[ad, ...]` -> `[[valid_name, key_for], ...]` (gerçek `claudeops.labels`, geçici dizin).
fn oracle(items: &Value) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let py = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let code = "import sys, json\nsys.path.insert(0, sys.argv[1])\nfrom claudeops import labels as L\n\
        vals = json.loads(sys.stdin.read())\n\
        print(json.dumps([[L.valid_name(v), L.key_for(v) if isinstance(v, str) else None] for v in vals]))";
    let mut c = Command::new("python3")
        .args(["-B", "-c", code])
        .arg(py.canonicalize().unwrap())
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("HOME", tmp.path())
        .env("CLAUDEOPS_DIR", tmp.path().join("state"))
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env(
            "PYTHONUSERBASE",
            std::env::var_os("HOME")
                .map(|h| std::path::PathBuf::from(h).join(".local"))
                .unwrap_or_default(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(items.to_string().as_bytes())
        .unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn cli_valid_name_and_key_for_match_python() {
    let names = label_vectors::names();
    assert!(names.len() >= 100, "{}", names.len());
    let want = oracle(&json!(names));
    let want = want.as_array().unwrap();
    assert_eq!(want.len(), names.len());
    let (mut delegated, mut compared, mut accepted) = (0, 0, 0);
    for (name, w) in names.iter().zip(want) {
        let (py_valid, py_key) = (w[0].as_bool().unwrap(), w[1].as_str().unwrap());
        assert_eq!(label_cmd::valid_name(name), py_valid, "valid_name {name:?}");
        accepted += usize::from(py_valid);
        // okuma yolu: `label NAME`
        match label_cmd::parse(std::slice::from_ref(name)) {
            Some(label_cmd::LabelArgs::Of(n)) => {
                assert_eq!(label_cmd::key_for(&n), py_key, "key_for {name:?}");
                compared += 1;
            }
            Some(_) => {} // `defs` vb.
            None => delegated += 1,
        }
        // yazma yolu: `label NAME +x`
        if let Some(label_write_cmd::WriteArgs::Update { name: key, .. }) =
            label_write_cmd::parse(&[name.clone(), "+x".into()])
        {
            assert_eq!(key, py_key, "yazma anahtarı {name:?}");
        }
        // etiket adı kapısı: `label proj +NAME` yalnız geçerli adı kabul eder
        let op = format!("+{name}");
        let w_ok = label_write_cmd::parse(&["proj".into(), op]).is_some();
        if w_ok {
            assert!(
                py_valid,
                "yazma yolu Python'un geçersiz saydığı adı kabul etti: {name:?}"
            );
        }
    }
    assert!(compared >= 50, "karşılaştırılan az: {compared}");
    assert!(delegated >= 20, "devredilen az: {delegated}");
    assert!(accepted >= 15, "kabul edilen az: {accepted}");
}

/// Python anahtarı Rust'tan FARKLI olan her ad CLI'da devredilir (ASCII dışı / denetim karakteri); sızıntı yok.
#[test]
fn names_where_key_differs_are_delegated() {
    let names = label_vectors::names();
    let want = oracle(&json!(names));
    for (name, w) in names.iter().zip(want.as_array().unwrap()) {
        let py_key = w[1].as_str().unwrap();
        if label_cmd::key_for(name) != py_key {
            assert!(
                label_cmd::parse(std::slice::from_ref(name)).is_none()
                    && label_write_cmd::parse(&[name.clone(), "+x".into()]).is_none(),
                "ayrışan ad devredilmiyor: {name:?} (py {py_key:?})"
            );
        }
    }
}
