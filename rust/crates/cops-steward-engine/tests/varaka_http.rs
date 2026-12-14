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
    let (_d, mut c) = setup(&url);
    assert_eq!(c.services().len(), 2);
    let mut cache = KindsCache::default();
    let (reg, kinds) = cache.registered(&mut c, 1000.0);
    assert!(reg);
    assert_eq!(
        kinds,
        Some(vec!["embed".to_string(), "sql_readonly".to_string()])
    );
    let (_, again) = cache.registered(&mut c, 1100.0); // TTL içinde: ikinci istek YOK
    assert_eq!(again.unwrap().len(), 2);
    let reqs = seen.lock().unwrap();
    assert!(reqs.len() <= 2 && !reqs.is_empty(), "{}", reqs.len());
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
    let (_d6, mut c6) = setup("https://example.invalid"); // TLS yok: None, ağa çıkılmaz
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
