//! Sahte sunucu YALNIZ test içinde 127.0.0.1:0'da açılır; canlı 8765/28765'e ve gerçek token dosyasına dokunulmaz (token testin kendi geçici dosyası).
use cops_loopback::{urlencode, Client, Error, PanelTransport};
use cops_periodic::chat_pull::{pull, Transport};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Log = Arc<Mutex<Vec<(String, Vec<u8>)>>>;
type Handler = Box<dyn Fn(&str, &str, &[u8]) -> Vec<u8> + Send>;

/// `(istek satırı+başlıklar, gövde)` kaydeder, `h` ham yanıt baytlarını üretir; bağlantı başına bir istek.
fn serve(h: Handler) -> (SocketAddr, Log) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let lg = log.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let mut buf = Vec::new();
            let mut t = [0u8; 4096];
            let end = loop {
                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break p;
                }
                match s.read(&mut t) {
                    Ok(0) | Err(_) => break buf.len(),
                    Ok(n) => buf.extend_from_slice(&t[..n]),
                }
            };
            let head = String::from_utf8_lossy(&buf[..end.min(buf.len())]).into_owned();
            let clen: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap())
                })
                .unwrap_or(0);
            let mut body = buf.get(end + 4..).unwrap_or(&[]).to_vec();
            while body.len() < clen {
                let n = s.read(&mut t).unwrap_or(0);
                if n == 0 {
                    break;
                }
                body.extend_from_slice(&t[..n]);
            }
            let first = head.lines().next().unwrap_or("").to_string();
            lg.lock().unwrap().push((head.clone(), body.clone()));
            let _ = s.write_all(&h(&first, &head, &body));
        }
    });
    (addr, log)
}

fn resp(status: u16, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
}

fn tok(td: &tempfile::TempDir, t: &str) -> std::path::PathBuf {
    let p = td.path().join("web.token");
    std::fs::write(&p, format!("{t}\n")).unwrap();
    p
}

#[test]
fn sends_bearer_token_from_file_and_reads_json() {
    let td = tempfile::tempdir().unwrap();
    let (a, log) = serve(Box::new(|_, _, _| resp(200, r#"{"ok":true}"#)));
    let c = Client::new(a, tok(&td, "TESTTOKEN123"));
    let r = c.request("POST", "/api/x?y=1", Some(b"{\"a\":1}")).unwrap();
    assert_eq!((r.status, &r.body[..]), (200, &br#"{"ok":true}"#[..]));
    let l = log.lock().unwrap();
    assert!(l[0].0.starts_with("POST /api/x?y=1 HTTP/1.1"));
    assert!(l[0].0.contains("Authorization: Bearer TESTTOKEN123"));
    assert!(!l[0].0.contains("token="), "token sorgu dizesine girmez");
    assert_eq!(l[0].1, b"{\"a\":1}");
}

#[test]
fn token_never_in_errors_and_missing_token_sends_nothing() {
    let td = tempfile::tempdir().unwrap();
    let (a, log) = serve(Box::new(|_, _, _| resp(200, "{}")));
    let c = Client::new(a, td.path().join("yok"));
    assert!(matches!(c.request("GET", "/", None), Err(Error::Token)));
    assert!(
        log.lock().unwrap().is_empty(),
        "token yoksa bağlantı bile kurulmaz"
    );
    let bad = td.path().join("bad");
    std::fs::write(&bad, "a b\nSECRETX").unwrap();
    let e = Client::new(a, bad).request("GET", "/", None).unwrap_err();
    assert!(!e.to_string().contains("SECRETX"));
    // kapalı port: hata metni token içermez
    let dead = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let e = Client::new(dead, tok(&td, "SECRETY"))
        .request("GET", "/", None)
        .unwrap_err();
    assert!(!format!("{e} {e:?}").contains("SECRETY"));
}

#[test]
fn refuses_non_loopback_and_bad_paths() {
    let td = tempfile::tempdir().unwrap();
    let c = Client::new("10.1.2.3:80".parse().unwrap(), tok(&td, "T"));
    assert!(matches!(
        c.request("GET", "/", None),
        Err(Error::NotLoopback)
    ));
    let (a, log) = serve(Box::new(|_, _, _| resp(200, "{}")));
    let c = Client::new(a, tok(&td, "T"));
    assert!(matches!(
        c.request("GET", "/a b", None),
        Err(Error::Protocol(_))
    ));
    assert!(matches!(
        c.request("GET", "/a\r\nX: y", None),
        Err(Error::Protocol(_))
    ));
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn guard_refusal_sends_no_bytes() {
    let td = tempfile::tempdir().unwrap();
    let (a, log) = serve(Box::new(|_, _, _| resp(200, "{}")));
    let mut c = Client::new(a, tok(&td, "T"));
    c.guard.uid = Some(c.guard.uid.unwrap() + 12345); // dinleyici başka kullanıcıya ait sayılsın
    assert!(matches!(
        c.request("GET", "/", None),
        Err(Error::Refused(_))
    ));
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        log.lock().unwrap().iter().all(|(h, _)| h.is_empty()),
        "istek baytı gitmedi"
    );
}

#[test]
fn parses_chunked_and_close_delimited_and_limits() {
    let td = tempfile::tempdir().unwrap();
    let (a, _) = serve(Box::new(|p, _, _| {
        if p.contains("/chunked") {
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6;x=1\r\n world\r\n0\r\n\r\n".to_vec()
        } else if p.contains("/close") {
            b"HTTP/1.1 404 NF\r\n\r\nraw".to_vec()
        } else if p.contains("/trunc") {
            b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc".to_vec()
        } else {
            b"HTTP/1.1 200 OK\r\nContent-Length: 999999999999\r\n\r\n".to_vec()
        }
    }));
    let c = Client::new(a, tok(&td, "T"));
    assert_eq!(
        c.request("GET", "/chunked", None).unwrap().body,
        b"hello world"
    );
    let r = c.request("GET", "/close", None).unwrap();
    assert_eq!((r.status, &r.body[..]), (404, &b"raw"[..]));
    assert!(c.request("GET", "/trunc", None).is_err());
    assert!(matches!(c.request("GET", "/big", None), Err(Error::TooBig)));
}

#[test]
fn timeout_is_enforced() {
    let td = tempfile::tempdir().unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap();
    std::thread::spawn(move || {
        let _keep: Vec<_> = l.incoming().take(1).flatten().collect();
        std::thread::sleep(Duration::from_secs(3));
    });
    let mut c = Client::new(a, tok(&td, "T"));
    c.timeout = Duration::from_millis(300);
    let t0 = std::time::Instant::now();
    assert!(c.request("GET", "/", None).is_err());
    assert!(t0.elapsed() < Duration::from_secs(2));
}

#[test]
fn urlencode_matches_python() {
    assert_eq!(
        urlencode(&[("a b", "x/y&z"), ("n", "é~_.-")]),
        "a+b=x%2Fy%26z&n=%C3%A9~_.-"
    );
}

#[test]
fn panel_transport_runs_a_full_pull_against_the_fake_panel() {
    let td = tempfile::tempdir().unwrap();
    let p = ".chatpull-node_b-20261212.tgz.p";
    let state = Arc::new(Mutex::new(0u32)); // pack komutu gönderildi mi
    let st = state.clone();
    let (a, log) = serve(Box::new(move |first, _head, body| {
        let path = first.split(' ').nth(1).unwrap_or("");
        if path.starts_with("/api/term/input") {
            if String::from_utf8_lossy(body).contains("tar czf") {
                *st.lock().unwrap() = 1;
            }
            return resp(200, r#"{"ok":true}"#);
        }
        if path.starts_with("/api/term/output") {
            return resp(200, r#"{"ok":true,"text":"\u001b[32muser@h\u001b[0m:~$ "}"#);
        }
        if path.starts_with("/api/files/list") {
            let done = *st.lock().unwrap() == 1;
            let es = if done {
                format!(
                    r#"[{{"name":"{p}000","is_dir":false}},{{"name":".chatpull-node_b-20261212.done","is_dir":false}},{{"name":"d","is_dir":true}}]"#
                )
            } else {
                "[]".into()
            };
            return resp(
                200,
                &format!(r#"{{"ok":true,"path":"/home/u/e3","entries":{es}}}"#),
            );
        }
        if path.starts_with("/api/files/download") {
            return resp(200, "ARCHIVEBYTES");
        }
        resp(404, "{}")
    }));
    let tx = PanelTransport {
        client: Client::new(a, tok(&td, "TT")),
        host: "node_b".into(),
        session: "shell_node_b".into(),
    };
    assert!(tx.idle().unwrap());
    let dest = td.path().join("o/out.tgz");
    let r = pull(
        &tx,
        "node_b",
        "20261212",
        dest.to_str().unwrap(),
        None,
        60.0,
        0.01,
        &|_| {},
        &{
            let t0 = std::time::Instant::now();
            move || t0.elapsed().as_secs_f64()
        },
    );
    assert!(r.ok, "{}", r.msg);
    assert_eq!(std::fs::read(&dest).unwrap(), b"ARCHIVEBYTES");
    let l = log.lock().unwrap();
    assert!(l.iter().all(|(h, _)| h.contains("Bearer TT")));
    assert!(
        l.iter()
            .filter(|(h, _)| h.starts_with("GET"))
            .all(|(h, _)| h.lines().next().unwrap().contains("host=node_b")),
        "host yönlendirmesi"
    );
    assert!(l.iter().any(|(h, b)| h.starts_with("POST /api/term/input")
        && String::from_utf8_lossy(b).contains(r#""host":"node_b""#)
        && String::from_utf8_lossy(b).contains(r#""auto":true"#)));
}

#[test]
fn panel_transport_errors_are_runtime_error_text() {
    let td = tempfile::tempdir().unwrap();
    let (a, _) = serve(Box::new(|_, _, _| resp(200, r#"{"ok":false,"error":"x"}"#)));
    let tx = PanelTransport {
        client: Client::new(a, tok(&td, "TT")),
        host: "h".into(),
        session: "s".into(),
    };
    assert!(tx
        .send("x")
        .unwrap_err()
        .starts_with("RuntimeError: term/input"));
    assert!(tx
        .root()
        .unwrap_err()
        .starts_with("RuntimeError: files/list"));
    assert!(!tx.idle().unwrap());
}

#[test]
fn request_with_sends_binary_body_and_custom_content_type() {
    let td = tempfile::tempdir().unwrap();
    let (addr, log) = serve(Box::new(|_, _, _| resp(200, r#"{"ok":true}"#)));
    let c = Client::new(addr, tok(&td, "gizli-tok"));
    let body: Vec<u8> = (0u8..=255).collect();
    let r = c
        .request_with(
            "POST",
            "/api/files/upload?x=1",
            Some("application/octet-stream"),
            Some(&body),
        )
        .unwrap();
    assert_eq!(r.status, 200);
    let l = log.lock().unwrap();
    let (head, got) = &l[0];
    assert!(head.starts_with("POST /api/files/upload?x=1 HTTP/1.1"));
    assert!(head.contains("Content-Type: application/octet-stream"));
    assert!(head.contains(&format!("Content-Length: {}", body.len())));
    assert!(!head.contains("application/json"));
    assert_eq!(got, &body);
    assert!(matches!(
        c.request_with("POST", "/x", Some("a\r\nb"), Some(b"")),
        Err(Error::Protocol(_))
    ));
}
