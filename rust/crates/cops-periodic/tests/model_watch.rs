//! C7 dilim 6: `model_watch` yürütücüsü ↔ Python `periodic.run_model_watch` (aynı önceki katalog + aynı tarama -> aynı ileti, aynı katalog
//! içeriği, aynı `ok`) ve `run_job` sözleşmesi (bağ yoksa reddedilir, plan yazmaz, apply durum + katalog yazar).
use cops_periodic::exec::{run_job_hooks, ExecError, Hooks};
use cops_periodic::handover::handover;
use cops_periodic::model_watch;
use cops_periodic::state::State;
use cops_state::StateDir;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn py_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py")
}

const PY: &str = r#"
import sys, json, time, os
sys.path.insert(0, sys.argv[1])
from claudeops import periodic, model_watch
cases = json.load(sys.stdin)
out = []
d = os.environ["CLAUDEOPS_DIR"]
path = os.path.join(d, "model_catalog.json")
for c in cases:
    if os.path.exists(path):
        os.remove(path)
    if c.get("raw") is not None:
        open(path, "w").write(c["raw"])
    elif c.get("prev") is not None:
        open(path, "w").write(json.dumps(c["prev"]))
    model_watch.scan = lambda fetch=None, cur=c["current"]: {k: list(v) for k, v in cur.items()}
    time.time = lambda: 1700000000.5
    try:
        r = periodic.run_model_watch({}, c["apply"], {})
        res = {"ok": r["ok"], "msg": r["msg"]}
    except Exception as e:
        res = {"error": type(e).__name__}
    try:
        res["file"] = json.load(open(path))
    except Exception:
        res["file"] = None
    out.append(res)
json.dump(out, sys.stdout)
"#;

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn python(cases: &serde_json::Value) -> serde_json::Value {
    let home = tempfile::tempdir().unwrap();
    let mut ch = Command::new("python3")
        .args(["-c", PY])
        .arg(py_dir())
        .env_clear()
        .env("HOME", home.path())
        .env("CLAUDEOPS_DIR", home.path())
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONUSERBASE", user_base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(cases.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn prov(models: &[(&str, &str)], ok: bool) -> serde_json::Value {
    let m: serde_json::Map<String, serde_json::Value> = models
        .iter()
        .map(|(k, v)| (k.to_string(), serde_json::json!(v)))
        .collect();
    serde_json::json!({"models": m, "ok": ok})
}

#[test]
fn matches_python() {
    let prev = serde_json::json!({"checked_at": 1.0, "providers": {
        "agy": prov(&[("a1", "present"), ("a2", "present"), ("a3", "gone")], true),
        "codex": prov(&[("c1", "present")], true),
        "ucli": prov(&[("u1", "present"), ("u2", "present")], true),
        "claude": prov(&[("k1", "present")], true),
    }});
    let cur = |a: &[&str], c: &[&str], u: &[&str], k: &[&str]| serde_json::json!({"agy": a, "codex": c, "ucli": u, "claude": k});
    let cases = vec![
        // taban çizgisi
        serde_json::json!({"prev": null, "current": cur(&["a1"], &["c1"], &["u1", "u2"], &["k1"]), "apply": true}),
        // yeni + kaybolan + geri gelen
        serde_json::json!({"prev": prev, "current": cur(&["a1", "a3", "a9"], &["c1"], &["u1"], &["k1", "k2"]), "apply": true}),
        // boş tarama kaydı değiştirmez
        serde_json::json!({"prev": prev, "current": cur(&[], &["c1"], &["u1", "u2"], &[]), "apply": true}),
        // tekrarlı ve sırasız liste
        serde_json::json!({"prev": prev, "current": cur(&["a2", "a1", "a2", "z", "b"], &["c1", "c0"], &["u2", "u1"], &["k1"]), "apply": true}),
        // plan: dosya yazılmaz
        serde_json::json!({"prev": prev, "current": cur(&["a1", "new"], &["c1"], &["u1", "u2"], &["k1"]), "apply": false}),
        serde_json::json!({"prev": null, "current": cur(&["a1"], &["c1"], &["u1"], &["k1"]), "apply": false}),
        // önceki kayıtta sağlayıcı yok: yeni sayılmaz
        serde_json::json!({"prev": {"checked_at": 1, "providers": {"agy": prov(&[("a1","present")], true)}}, "current": cur(&["a1", "a2"], &["c1"], &["u1"], &["k1"]), "apply": true}),
        // boş katalog nesnesi / providers yok
        serde_json::json!({"prev": {}, "current": cur(&["a1"], &["c1"], &["u1"], &["k1"]), "apply": true}),
        serde_json::json!({"prev": {"providers": null}, "current": cur(&["a1"], &["c1"], &["u1"], &["k1"]), "apply": true}),
        // bozuk dosya = taban çizgisi
        serde_json::json!({"raw": "{bozuk", "current": cur(&["a1"], &["c1"], &["u1"], &["k1"]), "apply": true}),
        serde_json::json!({"raw": "null", "current": cur(&["a1"], &["c1"], &["u1"], &["k1"]), "apply": true}),
        // sözlük olmayan ama doğru değerli kayıt: Python istisna
        serde_json::json!({"prev": [1], "current": cur(&["a1"], &["c1"], &["u1"], &["k1"]), "apply": true}),
        serde_json::json!({"prev": {"providers": {"agy": [1]}}, "current": cur(&["a1"], &["c1"], &["u1"], &["k1"]), "apply": true}),
        // sözlük olmayan boş kayıt / yanlış tipli durum değeri
        serde_json::json!({"prev": {"providers": {"agy": [], "codex": {"models": {"c1": 5, "c2": "present"}}}}, "current": cur(&["a1"], &["c1"], &["u1"], &["k1"]), "apply": true}),
        // unicode ve büyük/küçük harf sıralaması
        serde_json::json!({"prev": prev, "current": cur(&["Zeta", "alfa", "Ünlü", "a1"], &["c1"], &["u1"], &["k1"]), "apply": true}),
    ];
    let py = python(&serde_json::Value::Array(cases.clone()));
    for (i, (c, p)) in cases.iter().zip(py.as_array().unwrap()).enumerate() {
        let d = tempfile::tempdir().unwrap();
        let dir = StateDir::at(d.path());
        let path = d.path().join("model_catalog.json");
        if let Some(raw) = c.get("raw").and_then(|r| r.as_str()) {
            std::fs::write(&path, raw).unwrap();
        } else if !c["prev"].is_null() {
            std::fs::write(&path, c["prev"].to_string()).unwrap();
        }
        let cur = c["current"].clone();
        let fetch = move |n: &str| -> Vec<String> {
            cur[n]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect()
        };
        let r = model_watch::exec(&dir, &fetch, c["apply"].as_bool().unwrap(), 1700000000.5);
        let file: Option<serde_json::Value> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        if p.get("error").is_some() {
            assert!(!r.ok, "case {i}: Python istisna, Rust ok olmamalı: {r:?}");
        } else {
            assert!(r.ok, "case {i}: {r:?}");
            assert_eq!(r.msg, p["msg"].as_str().unwrap(), "case {i} msg");
        }
        assert_eq!(
            file.unwrap_or(serde_json::Value::Null),
            p["file"],
            "case {i} dosya"
        );
    }
}

#[test]
fn file_is_private_and_run_job_contract() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let dir = StateDir::at(d.path());
    let st = State::open(&d.path().join("periodic.db")).unwrap();
    let hooks = Hooks {
        model_fetch: Some(Box::new(|n| vec![format!("{n}-m1")])),
        host_probe: None,
        usage: None,
        ..Hooks::default()
    };
    assert_eq!(
        run_job_hooks(&dir, &st, "model_watch", true, None, &hooks).unwrap_err(),
        ExecError::NotOwned
    );
    handover(&dir, &st, "model_watch").unwrap();
    // bağ yoksa reddedilir, durum yazılmaz
    assert!(matches!(
        run_job_hooks(&dir, &st, "model_watch", true, None, &Hooks::default()).unwrap_err(),
        ExecError::NotReady(_)
    ));
    assert!(st.get("model_watch").unwrap().is_none());
    // plan: hiçbir şey yazılmaz
    let r = run_job_hooks(&dir, &st, "model_watch", false, None, &hooks).unwrap();
    assert!(r.ok && !r.applied && r.msg.ends_with("(plan)"), "{r:?}");
    assert!(!d.path().join("model_catalog.json").exists());
    assert!(st.get("model_watch").unwrap().is_none());
    // apply: katalog 0600, durum + Python aynası
    let r = run_job_hooks(&dir, &st, "model_watch", true, None, &hooks).unwrap();
    assert!(
        r.ok && r.applied && r.msg.starts_with("taban çizgisi"),
        "{r:?}"
    );
    let mode = std::fs::metadata(d.path().join("model_catalog.json"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    let e = st.get("model_watch").unwrap().unwrap();
    assert_eq!(e.get("last_ok").and_then(|j| j.as_bool()), Some(true));
    assert!(d.path().join("periodic_state.json").exists());
    // ikinci koşu: yeni model yok
    let r = run_job_hooks(&dir, &st, "model_watch", true, None, &hooks).unwrap();
    assert_eq!(r.msg, "yeni model yok");
}
