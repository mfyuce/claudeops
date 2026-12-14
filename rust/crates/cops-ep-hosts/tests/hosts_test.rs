//! `POST /api/hosts/test` yanıtı ↔ gerçek Python `web._Handler` (HTTP, `web_hosts.test_now` sahte, WS bildirimi sahte).
use cops_ep_hosts::hosts_test::{reply, HostsTestHook};
use cops_hosts::status::HostStatus;
use cops_hosts::tier::Tier;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const PY: &str = r#"
import sys, json, threading, http.client, http.server
from unittest import mock
sys.path.insert(0, sys.argv[1])
from claudeops.commands import web
cases = json.load(sys.stdin)
fake = {}
def test_now(name):
    return fake.get(name)
web._Handler.token = "t"
srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), web._Handler)
srv.daemon_threads = True
threading.Thread(target=srv.serve_forever, daemon=True).start()
out = []
with mock.patch.object(web.web_hosts, "test_now", test_now), mock.patch.object(web.web_ws, "notify_status_changed", lambda: None):
    for c in cases:
        fake.clear()
        if c.get("result") is not None:
            fake[c["name"]] = c["result"]
        conn = http.client.HTTPConnection(*srv.server_address, timeout=10)
        conn.request("POST", "/api/hosts/test?token=t", body=json.dumps(c["body"]).encode(), headers={"Content-Type": "application/json"})
        r = conn.getresponse()
        out.append([r.status, json.loads(r.read())])
        conn.close()
print(json.dumps(out))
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

fn python(cases: &Value) -> Value {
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
        .spawn()
        .unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(cases.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(o.status.success(), "python failed");
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn reply_matches_python() {
    let c = |name: &str, lang: Option<&str>, ok: Option<(bool, Option<&str>, &str)>| {
        let mut body = json!({"name": name});
        if let Some(l) = lang {
            body["lang"] = json!(l);
        }
        json!({"name": name, "body": body,
               "result": ok.map(|(o, e, t)| json!({"ok": o, "error": e, "tier": t, "sessions": []}))})
    };
    let cases = json!([
        c("h1", None, Some((true, None, "grpc"))),
        c("h1", Some("en"), Some((false, Some("timeout"), "rest"))),
        c("h2", None, Some((false, Some("HTTP 401"), "ws"))),
        c("yok", None, None),
        c("yok {x}", Some("en"), None),
        c("", None, None),
        c("ş-host", Some("tr"), Some((true, None, "rest"))),
    ]);
    let want = python(&cases);
    for (i, case) in cases.as_array().unwrap().iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let en = case["body"].get("lang") == Some(&json!("en"));
        let res = case["result"].as_object().map(|r| {
            let tier = match r["tier"].as_str().unwrap() {
                "grpc" => Tier::Grpc,
                "ws" => Tier::Ws,
                _ => Tier::Rest,
            };
            let st = HostStatus {
                ok: r["ok"].as_bool().unwrap(),
                error: r["error"].as_str().map(str::to_string),
                ..HostStatus::default()
            };
            (st, tier)
        });
        let (status, body) = reply(en, name, res);
        assert_eq!(json!([status, body]), want[i], "case {i}");
    }
}

#[test]
fn body_parse_defers_unusual_bodies_to_python() {
    assert_eq!(
        HostsTestHook::parse(br#"{"name":"a","lang":"en"}"#),
        Some((true, "a".into()))
    );
    assert_eq!(HostsTestHook::parse(b""), Some((false, String::new())));
    assert_eq!(HostsTestHook::parse(b"[]"), None);
    assert_eq!(HostsTestHook::parse(b"{bozuk"), None);
    assert_eq!(HostsTestHook::parse(br#"{"name":5}"#), None);
    assert_eq!(HostsTestHook::parse(&[0xff, 0xfe]), None);
}
