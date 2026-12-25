//! `https://` varaka istemcisi (rustls, sertifika doğrulaması AÇIK) SAHTE loopback TLS sunucusuna karşı. Gerçek varaka'ya istek YOK.
//! Kapsam: güvenilen kök -> çalışır; güvenilmeyen kök / ad uyuşmazlığı / TLS konuşmayan sunucu -> `None`/`ok:false`, istek gövdesi
//! (Bearer token) sunucuya HİÇ ulaşmaz.
use cops_steward_core::jobs2;
use cops_steward_engine::jobport::{JobSubmit, Varaka};
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::varaka_http::{HttpVaraka, SubmitCtx};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::pki_types::PrivateKeyDer;
use rustls::{RootCertStore, ServerConfig};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

struct Pki {
    roots: RootCertStore,
    server: Arc<ServerConfig>,
}

/// Kök CA + `names` için yaprak sertifika (IP dizeleri IP SAN olur).
fn pki(names: &[&str]) -> Pki {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca, ca_key);
    let key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(ca_cert.der().clone()).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
        )
        .unwrap();
    Pki {
        roots,
        server: Arc::new(server),
    }
}

/// Kimlik doğrulaması geçen bağlantıların çözülmüş isteklerini toplayan TLS sunucusu; her bağlantıya `resp` döner.
fn tls_server(cfg: Arc<ServerConfig>, resp: &'static str, seen: Arc<Mutex<Vec<String>>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for tcp in l.incoming().flatten() {
            let Ok(conn) = rustls::ServerConnection::new(cfg.clone()) else {
                continue;
            };
            let mut tls = rustls::StreamOwned::new(conn, tcp);
            let mut raw = vec![];
            let mut buf = [0u8; 4096];
            loop {
                match tls.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
                }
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
            if raw.is_empty() {
                continue; // el sıkışma başarısız: istek yok
            }
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&raw).into_owned());
            let _ = tls.write_all(resp.as_bytes());
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    });
    format!("https://{addr}/pre")
}

fn setup(url: &str, roots: RootCertStore) -> (tempfile::TempDir, HttpVaraka) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("steward")).unwrap();
    std::fs::write(d.path().join("tok"), "abc123\n").unwrap();
    let svc = json!({"varaka": {"url": url, "auth": {"token_file": d.path().join("tok").to_str().unwrap()}}});
    std::fs::write(d.path().join("steward/services.json"), svc.to_string()).unwrap();
    let c = HttpVaraka::new(d.path()).with_tls_roots(roots);
    (d, c)
}

const KINDS: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"kinds\": [{\"name\": \"embed\"}]}";

#[test]
fn kinds_over_https_with_trusted_root() {
    let p = pki(&["127.0.0.1"]);
    let seen = Arc::new(Mutex::new(vec![]));
    let url = tls_server(p.server.clone(), KINDS, seen.clone());
    let (_d, mut c) = setup(&url, p.roots);
    assert_eq!(c.kinds("varaka"), Some(vec!["embed".to_string()]));
    let reqs = seen.lock().unwrap();
    assert!(
        reqs[0].starts_with("GET /pre/api/jobs/kinds HTTP/1.1"),
        "{}",
        reqs[0]
    );
    assert!(reqs[0].contains("Authorization: Bearer abc123"));
}

#[test]
fn untrusted_root_is_refused_and_token_never_sent() {
    let server_pki = pki(&["127.0.0.1"]);
    let other = pki(&["127.0.0.1"]); // istemci başka bir kökü güvenir
    let seen = Arc::new(Mutex::new(vec![]));
    let url = tls_server(server_pki.server, KINDS, seen.clone());
    let (_d, mut c) = setup(&url, other.roots);
    assert_eq!(c.kinds("varaka"), None);
    assert!(seen.lock().unwrap().is_empty(), "istek sunucuya ulaşmamalı");
}

#[test]
fn hostname_mismatch_is_refused() {
    let p = pki(&["localhost"]); // sertifika 127.0.0.1 için değil
    let seen = Arc::new(Mutex::new(vec![]));
    let url = tls_server(p.server.clone(), KINDS, seen.clone());
    let (_d, mut c) = setup(&url, p.roots);
    assert_eq!(c.kinds("varaka"), None);
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn https_to_plain_http_server_is_refused() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap_or(0);
            s2.lock().unwrap().push(buf[..n].to_vec());
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\n\r\n{}");
        }
    });
    let p = pki(&["127.0.0.1"]);
    let (_d, mut c) = setup(&format!("https://{addr}"), p.roots);
    assert_eq!(c.kinds("varaka"), None);
    for b in seen.lock().unwrap().iter() {
        assert!(
            !String::from_utf8_lossy(b).contains("abc123"),
            "token düz metin gitmemeli"
        );
    }
}

#[test]
fn submit_json_over_https() {
    let p = pki(&["127.0.0.1"]);
    let seen = Arc::new(Mutex::new(vec![]));
    let url = tls_server(
        p.server.clone(),
        "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"id\": \"j9\", \"state\": \"queued\"}",
        seen.clone(),
    );
    let (d, c) = setup(&url, p.roots);
    let proj = d.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let cwd = proj.to_str().unwrap().to_string();
    let mut c = c.with_submit(SubmitCtx {
        sid: "default".into(),
        store: StoreWriter::new(d.path(), "default"),
        project_cwd: Box::new(move |n| (n == "kzm").then(|| cwd.clone())),
        clock: Box::new(|| 1000.0),
        host: "local".into(),
    });
    let r = c.submit(&JobSubmit {
        project: "kzm".into(),
        kind: "embed".into(),
        params: json!({"a": 1}),
        spec_text: "not".into(),
        files: vec![],
        actor: "engine".into(),
    });
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["id"], "j9");
    let sent = seen.lock().unwrap()[0].clone();
    assert!(sent.starts_with("POST /pre/api/jobs HTTP/1.1"), "{sent}");
    assert!(sent.contains("Authorization: Bearer abc123"));
    let _ = jobs2::safe_filename; // bağımlılık yüzeyi: aynı çekirdek
}
