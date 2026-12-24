//! C8d dilim 10: gerçek varaka istemcisi (salt okuma) SAHTE yerel sunucuya karşı. Gerçek varaka'ya istek YOK.
use cops_steward_engine::jobport::{JobSubmit, KindsCache, Varaka};
use cops_steward_engine::varaka_http::HttpVaraka;
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// Tek yanıtlı sahte sunucu; gelen isteğin metnini döner.
fn fake(resp: &'static str, seen: Arc<Mutex<Vec<String>>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap_or(0);
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let _ = c.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}/pre")
}

fn setup(url: &str) -> (tempfile::TempDir, HttpVaraka) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("steward")).unwrap();
    std::fs::write(d.path().join("tok"), "abc123\n").unwrap();
    let svc = json!({"varaka": {"url": url, "auth": {"token_file": d.path().join("tok").to_str().unwrap()}}, "bad name": {"url": url}});
    std::fs::write(d.path().join("steward/services.json"), svc.to_string()).unwrap();
    let c = HttpVaraka::new(d.path());
    (d, c)
}

#[test]
fn kinds_over_http_with_bearer_and_cache() {
    let seen = Arc::new(Mutex::new(vec![]));
    let url = fake("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"kinds\": [{\"name\": \"embed\"}, {\"name\": \"sql_readonly\"}]}", seen.clone());
    let (d, mut c) = setup(&url);
    let file = d.path().join("steward/services.json");
    let both = std::fs::read_to_string(&file).unwrap();
    let mut one: serde_json::Value = serde_json::from_str(&both).unwrap();
    one.as_object_mut().unwrap().remove("bad name");
    std::fs::write(&file, one.to_string()).unwrap();
    assert_eq!(c.services(), ["varaka"]);
    let mut cache = KindsCache::default();
    let (reg, kinds) = cache.registered(&mut c, 1000.0);
    assert!(reg);
    assert_eq!(
        kinds,
        Some(vec!["embed".to_string(), "sql_readonly".to_string()])
    );
    let (_, again) = cache.registered(&mut c, 1100.0); // TTL içinde: ikinci istek YOK
    assert_eq!(again.unwrap().len(), 2);
    assert_eq!(seen.lock().unwrap().len(), 1);
    // iki servisten birinin türleri okunamıyor (jetonu yok): kayıtlı ama tür listesi bilinmiyor
    std::fs::write(&file, &both).unwrap();
    assert_eq!(c.services().len(), 2);
    assert_eq!(
        KindsCache::default().registered(&mut c, 1200.0),
        (true, None)
    );
    let reqs = seen.lock().unwrap();
    assert!(
        reqs[0].starts_with("GET /pre/api/jobs/kinds HTTP/1.1"),
        "{}",
        reqs[0]
    );
    assert!(reqs[0].contains("Authorization: Bearer abc123"));
}

#[test]
fn chunked_and_failures_are_none() {
    let seen = Arc::new(Mutex::new(vec![]));
    let url = fake("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n15\r\n{\"kinds\": [\"a\", \"b\"]}\r\n0\r\n\r\n", seen.clone());
    let (_d, mut c) = setup(&url);
    // 0x15 = 21 bayt = {"kinds": ["a", "b"]}
    assert_eq!(
        c.kinds("varaka"),
        Some(vec!["a".to_string(), "b".to_string()])
    );
    let url5 = fake("HTTP/1.1 503 Service Unavailable\r\n\r\n", seen.clone());
    let (_d5, mut c5) = setup(&url5);
    assert_eq!(c5.kinds("varaka"), None);
    let url4 = fake("HTTP/1.1 403 Forbidden\r\n\r\n", seen);
    let (_d4, mut c4) = setup(&url4);
    assert_eq!(c4.kinds("varaka"), None);
    let (_d6, mut c6) = setup("https://example.invalid"); // çözümlenemeyen ad: None
    assert_eq!(c6.kinds("varaka"), None);
    assert_eq!(c6.kinds("yok"), None);
    let r = c6.submit(&JobSubmit {
        project: "p".into(),
        kind: "embed".into(),
        params: json!({}),
        spec_text: String::new(),
        files: vec![],
        actor: "engine".into(),
    });
    assert_eq!(r["ok"], false);
}

// ── dilim 11: submit ────────────────────────────────────────────────────────────

use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::varaka_http::SubmitCtx;

/// Gövdesini tam okuyan sahte sunucu (Content-Length'e kadar); her yanıt sırayla.
fn fake_full(resps: Vec<&'static str>, seen: Arc<Mutex<Vec<Vec<u8>>>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut it = resps.into_iter();
        for mut c in l.incoming().flatten() {
            let mut raw = vec![];
            let mut buf = [0u8; 8192];
            loop {
                let n = c.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..i]).to_ascii_lowercase();
                    let len: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    if raw.len() >= i + 4 + len {
                        break;
                    }
                }
            }
            seen.lock().unwrap().push(raw);
            let _ = c.write_all(it.next().unwrap_or("HTTP/1.1 500 X\r\n\r\n").as_bytes());
        }
    });
    format!("http://{addr}")
}

fn submit_client(url: &str) -> (tempfile::TempDir, std::path::PathBuf, HttpVaraka) {
    let (d, c) = setup(url);
    let proj = d.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let cwd = proj.to_str().unwrap().to_string();
    let c = c.with_submit(SubmitCtx {
        sid: "default".into(),
        store: StoreWriter::new(d.path(), "default"),
        project_cwd: Box::new(move |n| (n == "kzm").then(|| cwd.clone())),
        clock: Box::new(|| 1000.0),
        host: "local".into(),
    });
    (d, proj, c)
}

fn req(project: &str, files: Vec<&str>) -> JobSubmit {
    JobSubmit {
        project: project.into(),
        kind: "embed".into(),
        params: json!({"a": 1}),
        spec_text: "not".into(),
        files: files.into_iter().map(String::from).collect(),
        actor: "engine".into(),
    }
}

const OK201: &str = "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"id\": \"j1\", \"state\": \"queued\"}";

#[test]
fn submit_json_records_job_and_dedups() {
    let seen = Arc::new(Mutex::new(vec![]));
    let url = fake_full(vec![OK201], seen.clone());
    let (d, _p, mut c) = submit_client(&url);
    let r = c.submit(&req("kzm", vec![]));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["id"], "j1");
    assert_eq!(r["state"], "queued");
    assert_eq!(r["deduplicated"], false);
    let sent = String::from_utf8_lossy(&seen.lock().unwrap()[0]).into_owned();
    assert!(sent.starts_with("POST /api/jobs HTTP/1.1"), "{sent}");
    assert!(sent.contains("Authorization: Bearer abc123"));
    assert!(sent.contains("Content-Type: application/json"));
    assert!(sent.contains("\"requester\":\"kzm\""));
    assert!(sent.contains("\"idempotency_key\":\"cops:default:kzm:"));
    assert!(sent.contains("\"spec_text\":\"not\""));
    let jobs: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(d.path().join("steward/jobs.json")).unwrap())
            .unwrap();
    assert_eq!(jobs[0]["id"], "j1");
    assert_eq!(jobs[0]["service"], "varaka");
    assert_eq!(jobs[0]["delivered"], false);
    // aynı istek: ağa gitmeden tekilleştirilir
    let again = c.submit(&req("kzm", vec![]));
    assert_eq!(again["deduplicated"], true, "{again}");
    assert_eq!(again["will_deliver"], true, "{again}");
    assert_eq!(seen.lock().unwrap().len(), 1);
    // P5-01: kapanmış ve iletilmiş kayıt: yeni sonuç gelmeyecek
    let mut old = jobs.clone();
    old[0]["state"] = json!("done");
    old[0]["delivered"] = json!(true);
    std::fs::write(d.path().join("steward/jobs.json"), old.to_string()).unwrap();
    let closed = c.submit(&req("kzm", vec![]));
    assert_eq!(closed["will_deliver"], false, "{closed}");
    assert_eq!(seen.lock().unwrap().len(), 1);
    // farklı parametre: yeni istek (sahte sunucu 500 döner) -> ok:false
    let mut other = req("kzm", vec![]);
    other.params = json!({"a": 2});
    assert_eq!(c.submit(&other)["ok"], false);
}

#[test]
fn submit_multipart_streams_file() {
    let seen = Arc::new(Mutex::new(vec![]));
    let url = fake_full(vec![OK201], seen.clone());
    let (_d, p, mut c) = submit_client(&url);
    std::fs::write(p.join("q.sql"), "select 1").unwrap();
    let r = c.submit(&req("kzm", vec!["q.sql"]));
    assert_eq!(r["ok"], true, "{r}");
    let sent = String::from_utf8_lossy(&seen.lock().unwrap()[0]).into_owned();
    assert!(
        sent.contains("multipart/form-data; boundary=cops"),
        "{sent}"
    );
    assert!(sent.contains("name=\"meta\""));
    assert!(sent.contains("name=\"file\"; filename=\"q.sql\""));
    assert!(sent.contains("select 1"));
}

#[test]
fn submit_gates_and_failures() {
    let seen = Arc::new(Mutex::new(vec![]));
    let url = fake_full(
        vec![
            "HTTP/1.1 422 Unprocessable\r\nConnection: close\r\n\r\n{\"error\": \"bad_kind\", \"detail\": \"nope\"}",
            "HTTP/1.1 503 X\r\nConnection: close\r\n\r\n",
        ],
        seen.clone(),
    );
    let (_d, p, mut c) = submit_client(&url);
    let r = c.submit(&req("baska", vec![]));
    assert_eq!(r["error"], "not a project of this steward");
    let mut bad = req("kzm", vec![]);
    bad.kind = "Bad Kind".into();
    assert_eq!(c.submit(&bad)["error"], "invalid kind");
    let outside = c.submit(&req("kzm", vec!["/etc/passwd"]));
    assert!(outside["error"]
        .as_str()
        .unwrap()
        .starts_with("path outside"));
    std::fs::write(p.join("x.txt"), "x").unwrap();
    assert_eq!(
        seen.lock().unwrap().len(),
        0,
        "kapılar ağa çıkmadan reddeder"
    );
    let rej = c.submit(&req("kzm", vec![]));
    assert_eq!(rej["ok"], false);
    assert_eq!(rej["status"], 422);
    assert!(
        rej["error"].as_str().unwrap().contains("bad_kind nope"),
        "{rej}"
    );
    let down = c.submit(&req("kzm", vec!["x.txt"]));
    assert_eq!(down["ok"], false);
    assert_eq!(down["kind"], "unavailable");
    // başarısız iş kaydedilmez
    assert!(c.submit(&req("kzm", vec![]))["ok"] == false);
}

/// Dilim 75: `POST /api/steward/job/submit` yolu (`send_job`): öncelik, onay dayanağı ve host istekte; kayıtsız servis ağa çıkmaz.
#[test]
fn send_job_carries_priority_approval_and_host() {
    use cops_steward_engine::varaka_http::Outgoing;
    let seen = Arc::new(Mutex::new(vec![]));
    let url = fake_full(vec![OK201], seen.clone());
    let (d, c) = setup(&url);
    let store = StoreWriter::new(d.path(), "default");
    let params = json!({"a": 1});
    let approval = "o".repeat(500);
    let out = |service| Outgoing {
        sid: "default",
        project: "kzm",
        kind: "embed",
        params: &params,
        spec_text: "",
        files: &[],
        service,
        priority: Some(3),
        approval_ref: &approval,
        host: "node_b",
    };
    let r = c.send_job(&store, 1000.0, &out("yok"));
    assert_eq!(
        r["error"],
        "service 'yok' is not registered (human: py/cops steward service add)"
    );
    assert_eq!(seen.lock().unwrap().len(), 0);
    let r = c.send_job(&store, 1000.0, &out("varaka"));
    assert_eq!(r["ok"], true, "{r}");
    let sent = String::from_utf8_lossy(&seen.lock().unwrap()[0]).into_owned();
    let meta: serde_json::Value =
        serde_json::from_str(sent.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(meta["priority"], 3);
    assert_eq!(meta["approval_ref"], "o".repeat(400));
    assert_eq!(meta["meta"]["host"], "node_b");
    assert!(meta.get("spec_text").is_none());
}
