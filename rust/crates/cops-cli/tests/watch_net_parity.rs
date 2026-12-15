//! `watch/net.rs` gerçek ağ kapıları: Rust <-> Python (GERÇEK `urllib` + `websockets`), canlı sahte panel (loopback, aynı uid).
use cops_cli::watch::clients::HttpPost;
use cops_cli::watch::net::{LoopbackHttp, TungsteniteConnect};
use cops_cli::watch::transport::{RestTransport, WsTransport};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;

fn oracle(spec: Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_net_oracle.py")
            .to_str()
            .unwrap(),
    ])
    .env_clear()
    .env("PYTHONPATH", root.join("py"))
    .env("PYTHONHASHSEED", "0")
    .env("HOME", std::env::var("HOME").unwrap_or_default())
    .env("PATH", "/usr/bin:/bin")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    if let Ok(u) = std::env::var("PYTHONUSERBASE") {
        c.env("PYTHONUSERBASE", u);
    }
    let mut ch = c.spawn().unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "oracle: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

/// Sunucunun gördüğü istek: ilk satır + seçili başlıklar + gövde.
type Seen = Value;

fn read_req(s: &mut TcpStream) -> (String, Vec<(String, String)>, Vec<u8>) {
    let mut buf = vec![];
    let mut b = [0u8; 4096];
    let end = loop {
        let n = s.read(&mut b).unwrap();
        assert!(n > 0, "erken kapandı");
        buf.extend_from_slice(&b[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap().to_string();
    let hs: Vec<(String, String)> = lines
        .filter_map(|l| {
            l.split_once(':')
                .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
        })
        .collect();
    let clen: usize = hs
        .iter()
        .find(|(k, _)| k == "content-length")
        .map(|(_, v)| v.parse().unwrap())
        .unwrap_or(0);
    let mut body = buf[end + 4..].to_vec();
    while body.len() < clen {
        let n = s.read(&mut b).unwrap();
        body.extend_from_slice(&b[..n]);
    }
    (first, hs, body)
}

fn hdr(hs: &[(String, String)], k: &str) -> Value {
    hs.iter()
        .find(|(a, _)| a == k)
        .map(|(_, v)| json!(v))
        .unwrap_or(Value::Null)
}

/// HTTP sahte sunucu: tek istek, hazır yanıt; görülen istek kanaldan döner.
fn http_server(status: u16, body: &'static str) -> (u16, mpsc::Receiver<Seen>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let (first, hs, b) = read_req(&mut s);
        let _ = tx.send(
            json!({"line": first, "auth": hdr(&hs, "authorization"), "ct": hdr(&hs, "content-type"),
            "cl": hdr(&hs, "content-length"), "body": String::from_utf8_lossy(&b)}),
        );
        let _ = write!(
            s,
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    (port, rx)
}

fn closed_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

fn rust_get(port: u16) -> Value {
    let http = LoopbackHttp::system();
    let tok = || Ok("tok".to_string());
    let clock = || 0.0;
    let sleep = |_: f64| {};
    let t = RestTransport::new(port, "", "s", &http, &tok, &clock, &sleep);
    match t.fetch() {
        Ok(v) => json!({"frame": v}),
        Err(e) => json!({"err": [e.detail, e.auth]}),
    }
}

fn rust_post(port: u16, body: &str) -> Value {
    let http = LoopbackHttp::system();
    match http.post(
        &format!("http://127.0.0.1:{port}/api/term/resize"),
        "tok",
        body.as_bytes(),
        20.0,
    ) {
        Ok(b) => json!([true, String::from_utf8_lossy(&b)]),
        Err(cops_cli::watch::size::NetErr::Http(c)) => json!([false, format!("http {c}")]),
        Err(cops_cli::watch::size::NetErr::Other(m)) => json!([false, m]),
    }
}

#[test]
fn get_parity() {
    for (st, body) in [
        (200, r#"{"a":1}"#),
        (401, "x"),
        (403, "x"),
        (500, "x"),
        (200, "nojson"),
        (200, "[1]"),
    ] {
        let (p1, r1) = http_server(st, body);
        let py = oracle(json!({"mode": "get", "port": p1}));
        let (p2, r2) = http_server(st, body);
        let rs = rust_get(p2);
        let norm = |v: Value, p: u16| v.to_string().replace(&p.to_string(), "PORT");
        assert_eq!(norm(rs, p2), norm(py, p1), "{st} {body}");
        assert_eq!(
            r1.recv().unwrap(),
            r2.recv().unwrap(),
            "istek baytları {st}"
        );
    }
    let p = closed_port();
    assert_eq!(rust_get(p), oracle(json!({"mode": "get", "port": p})));
}

#[test]
fn post_parity() {
    for (st, body) in [(200, r#"{"ok":true}"#), (500, "x"), (401, "x")] {
        let (p1, r1) = http_server(st, body);
        let py = oracle(json!({"mode": "post", "port": p1, "body": "{\"cols\": 3}"}));
        let (p2, r2) = http_server(st, body);
        let rs = rust_post(p2, "{\"cols\": 3}");
        assert_eq!(rs, py, "{st}");
        assert_eq!(
            r1.recv().unwrap(),
            r2.recv().unwrap(),
            "istek baytları {st}"
        );
    }
    let p = closed_port();
    assert_eq!(
        rust_post(p, "{}"),
        oracle(json!({"mode": "post", "port": p, "body": "{}"}))
    );
}

#[test]
fn guard_refuses_foreign_listener_without_sending() {
    // Guard'ı hiçbir uid güvenilmeyecek şekilde kur: bağlantı kurulur ama TEK bayt gitmemeli.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_millis(800)))
            .unwrap();
        let mut b = [0u8; 16];
        s.read(&mut b).unwrap_or(0)
    });
    let mut http = LoopbackHttp::system();
    http.guard.uid = Some(u32::MAX - 7);
    use cops_cli::watch::transport::HttpGet;
    let r = http.get(&format!("http://127.0.0.1:{port}/x"), "tok", 5.0);
    assert!(r.is_err());
    assert_eq!(h.join().unwrap(), 0, "doğrulanmadan bayt gitti");
}

/// WS sahte sunucu: `scenario`: "msgs" (2 kare + normal kapanış), "401", "500".
#[allow(clippy::result_large_err)] // tungstenite geri çağrı imzası sabit
fn ws_server(scenario: &'static str) -> (u16, mpsc::Receiver<Seen>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        let tx2 = tx.clone();
        let cb = move |req: &tungstenite::handshake::server::Request,
                       resp: tungstenite::handshake::server::Response|
              -> Result<
            tungstenite::handshake::server::Response,
            tungstenite::handshake::server::ErrorResponse,
        > {
            let _ = tx2.send(json!({"path": req.uri().to_string(),
                "auth": req.headers().get("authorization").and_then(|v| v.to_str().ok())}));
            match scenario {
                "401" | "500" => {
                    let code = if scenario == "401" { 401 } else { 500 };
                    Err(tungstenite::http::Response::builder()
                        .status(code)
                        .body(None)
                        .unwrap())
                }
                _ => Ok(resp),
            }
        };
        if let Ok(mut ws) = tungstenite::accept_hdr(s, cb) {
            for i in 0..2 {
                let _ = ws.send(tungstenite::Message::text(
                    json!({"type": "term", "data": {"n": i}}).to_string(),
                ));
            }
            let _ = ws.close(Some(tungstenite::protocol::CloseFrame {
                code: tungstenite::protocol::frame::coding::CloseCode::Normal,
                reason: "".into(),
            }));
            let _ = ws.flush();
            thread::sleep(std::time::Duration::from_millis(300));
        }
    });
    (port, rx)
}

fn rust_ws(port: u16, want: usize) -> Value {
    let conn = TungsteniteConnect::system();
    let tok = || Ok("tok".to_string());
    let clock = || {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
    };
    let t = WsTransport::new(port, "", "s", &conn, &tok, &clock);
    let mut items: Vec<Value> = vec![];
    let stop = std::cell::Cell::new(false);
    let res = t.run(&|| stop.get(), &|| 0.2, &mut |f| {
        items.push(f.unwrap_or(Value::Null));
        if items.len() >= want {
            stop.set(true);
        }
    });
    json!({"items": items, "err": res.err().map(|e| json!([e.detail, e.auth])).unwrap_or(Value::Null)})
}

#[test]
fn ws_parity() {
    for sc in ["msgs", "401", "500"] {
        let (p1, r1) = ws_server(sc);
        let py = oracle(json!({"mode": "ws", "port": p1, "want": 5}));
        let (p2, r2) = ws_server(sc);
        let rs = rust_ws(p2, 5);
        assert_eq!(rs, py, "{sc}");
        assert_eq!(r1.recv().unwrap(), r2.recv().unwrap(), "el sıkışma {sc}");
    }
    // istenen kare sayısına ulaşınca temiz çıkış
    let (p1, _r1) = ws_server("msgs");
    let py = oracle(json!({"mode": "ws", "port": p1, "want": 1}));
    let (p2, _r2) = ws_server("msgs");
    assert_eq!(rust_ws(p2, 1), py);
    let p = closed_port();
    assert_eq!(
        rust_ws(p, 1),
        oracle(json!({"mode": "ws", "port": p, "want": 1}))
    );
}

#[test]
fn ws_guard_refuses_foreign_listener_without_sending() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let h = thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_millis(800)))
            .unwrap();
        let mut b = [0u8; 16];
        s.read(&mut b).unwrap_or(0)
    });
    let mut conn = TungsteniteConnect::system();
    conn.guard.uid = Some(u32::MAX - 7);
    use cops_cli::watch::transport::WsConnect;
    let r = conn.connect(&format!("ws://127.0.0.1:{port}/ws/term"), "Bearer tok");
    assert!(r.is_err());
    assert_eq!(h.join().unwrap(), 0, "doğrulanmadan bayt gitti");
}
