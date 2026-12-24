//! `POST /api/hosts` ↔ gerçek Python `hosts.save_host` (geçici `CLAUDEOPS_DIR`, sıfırlanmış ortam, yalnız IP literali ve
//! `localhost`: ağ yok): yanıt ve `hosts.json` BAYT olarak eşit.
use cops_ep_hosts::hosts_save::HostsSaveHook;
use cops_proxy::gate::WakeSink;
use cops_state::{StateDir, StateDocs};
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

const PY: &str = r#"
import sys, json
sys.path.insert(0, sys.argv[1])
from claudeops import hosts
d = json.loads(sys.argv[2])
a = {k: str(d.get(k, "")) for k in ("name", "base_url", "token", "grpc_url", "extra_urls")}
print(json.dumps(hosts.save_host(lang="en" if d.get("lang") == "en" else "tr", **a)))
"#;

struct NoWake;
impl WakeSink for NoWake {
    fn wake(&self) {}
}

fn user_base() -> String {
    let o = Command::new("/usr/bin/python3")
        .args(["-c", "import site; print(site.getuserbase())"])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn setup(hosts: Option<&str>, settings: Option<&str>) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (name, body) in [("hosts.json", hosts), ("settings.json", settings)] {
        if let Some(b) = body {
            std::fs::write(t.path().join(name), b).unwrap();
        }
    }
    t
}

fn python(dir: &Path, body: &Value) -> Value {
    let py = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let o = Command::new("/usr/bin/python3")
        .args(["-c", PY])
        .arg(py)
        .arg(body.to_string())
        .env_clear()
        .env("HOME", dir)
        .env("CLAUDEOPS_DIR", dir)
        .env("PYTHONUSERBASE", user_base())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

async fn rust(dir: &Path, body: &str) -> Option<Value> {
    let hook = HostsSaveHook::new(
        dir.to_path_buf(),
        Arc::new(StateDocs::new(StateDir::at(dir))),
        Arc::new(NoWake),
    );
    let r = hook.save(body.as_bytes()).await?;
    assert_eq!(r.status, 200);
    Some(serde_json::from_slice(&r.body).unwrap())
}

const DOC: &str = r#"[
  {"future": {"z": 1, "a": 2}, "name": "a", "token": "T", "base_url": "http://10.0.0.1", "grpc_url": "http://10.0.0.1:1", "extra_urls": ["http://10.0.0.9"], "k": "ş"},
  {"name": "b", "token": 5, "base_url": "http://10.0.0.2", "extra_urls": "x", "grpc_url": ""}
]"#;

#[tokio::test]
async fn save_matches_python() {
    let u =
        |name: &str, url: &str, token: &str| json!({"name": name, "base_url": url, "token": token});
    let cases: Vec<(Option<&str>, Option<&str>, Value)> = vec![
        (None, None, u("c", "http://10.0.0.3", "t")),
        (None, None, u(" c ", " https://10.0.0.3:8443/ / ", " t ")),
        (Some(DOC), None, u("c", "http://10.0.0.3", "t")),
        // Güncelleme: token korunur, boş isteğe bağlılar kalkar, tanınmayan alan ve sıra kalır.
        (Some(DOC), None, u("a", "http://10.0.0.4", "")),
        (Some(DOC), None, u("b", "http://10.0.0.4", "")),
        (
            Some(DOC),
            None,
            json!({"name": "a", "base_url": "http://10.0.0.4", "token": "N", "grpc_url": "http://10.0.0.4:2/",
                   "extra_urls": "http://10.0.0.5,\n http://127.0.0.1:18765/ ,", "lang": "en"}),
        ),
        (Some(DOC), None, u("c", "http://10.0.0.3", "")),
        (
            None,
            None,
            json!({"name": "c", "base_url": "http://10.0.0.3", "lang": "en"}),
        ),
        (None, None, u("C", "http://10.0.0.3", "t")),
        (None, None, u("", "", "")),
        (None, None, u("local", "http://10.0.0.3", "t")),
        (None, None, u("c", "ftp://10.0.0.3", "t")),
        (None, None, u("c", "HTTP://10.0.0.3", "t")),
        (
            None,
            None,
            json!({"name": "c", "base_url": "http://10.0.0.3", "token": "t", "grpc_url": "x"}),
        ),
        (
            None,
            None,
            json!({"name": "c", "base_url": "http://10.0.0.3", "token": "t", "extra_urls": "http://10.0.0.4, nope"}),
        ),
        (None, None, u("c", "http://localhost:1", "t")),
        (None, None, u("c", "http://169.254.169.254", "t")),
        (None, None, u("c", "http://[::ffff:127.0.0.1]", "t")),
        (None, None, u("c", "http://2130706433", "t")),
        (
            None,
            None,
            json!({"name": "c", "base_url": "http://10.0.0.3", "token": "t", "extra_urls": "http://127.0.0.1:1"}),
        ),
        (
            None,
            Some(r#"{"host_loopback_ports": ""}"#),
            json!({"name": "c", "base_url": "http://10.0.0.3", "token": "t", "extra_urls": "http://127.0.0.1:18765"}),
        ),
        (
            None,
            Some(r#"{"host_loopback_ports": "80"}"#),
            json!({"name": "c", "base_url": "http://10.0.0.3", "token": "t", "extra_urls": "http://127.0.0.1"}),
        ),
        (
            None,
            Some(r#"{"host_loopback_ports": "80"}"#),
            json!({"name": "c", "base_url": "http://10.0.0.3", "token": "t", "extra_urls": "http://127.0.0.1:80"}),
        ),
    ];
    for (i, (hosts, settings, body)) in cases.iter().enumerate() {
        let (py, rs) = (setup(*hosts, *settings), setup(*hosts, *settings));
        let want = python(py.path(), body);
        let got = rust(rs.path(), &body.to_string())
            .await
            .unwrap_or_else(|| panic!("case {i}: Rust üstlenmeli: {body}"));
        assert_eq!(got, want, "case {i}: {body}");
        let file = |d: &Path| std::fs::read_to_string(d.join("hosts.json")).ok();
        assert_eq!(file(rs.path()), file(py.path()), "case {i}: {body}");
    }
}

#[tokio::test]
async fn uncertain_requests_pass_and_write_nothing() {
    let ok = r#"{"name":"c","base_url":"http://10.0.0.3","token":"t"}"#;
    for (hosts, settings, body) in [
        (None, None, "{bozuk"),
        (None, None, "[1]"),
        (None, None, r#"{"name":5}"#),
        // loopback reach `base_url`: karar mevcut kayda bakar (Python `reach_kept`), Rust üstlenmez
        (
            None,
            None,
            r#"{"name":"c","base_url":"http://127.0.0.1:18765","token":"t"}"#,
        ),
        (
            None,
            None,
            r#"{"name":"c","base_url":"http://u@10.0.0.3","token":"t"}"#,
        ),
        (
            None,
            None,
            r#"{"name":"c","base_url":"http://10.0.0.3?x=1","token":"t"}"#,
        ),
        (
            None,
            None,
            r#"{"name":"c","base_url":"http://ｌｏｃａｌｈｏｓｔ","token":"t"}"#,
        ),
        (
            None,
            None,
            r#"{"name":"c","base_url":"http://10.0.0.3","token":"a\tb"}"#,
        ),
        (Some("{bozuk"), None, ok),
        (Some("{}"), None, ok),
        (Some("[3]"), None, ok),
        (None, Some("{bozuk"), ok),
        (None, Some(r#"{"host_loopback_ports": 80}"#), ok),
    ] {
        let t = setup(hosts, settings);
        assert!(
            rust(t.path(), body).await.is_none(),
            "{body} {hosts:?} {settings:?}"
        );
        let after = std::fs::read_to_string(t.path().join("hosts.json")).ok();
        assert_eq!(after.as_deref(), hosts, "{body}");
    }
}
