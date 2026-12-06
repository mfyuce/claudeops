//! C6d uçtan uca: vekil + sahte uzakgoz daemon'u. Kimlik bilgisi daemon'a ulaşmaz; ham bayt köprüsü iki yöne akar.
use cops_auth::Token;
use cops_ep_desktop::*;
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PANEL: &str = "panel-tok-NOT-REAL";
const DTOK: &str = "daemon-tok-NOT-REAL";

/// Sahte daemon: istek başını kaydeder; `/viewer.js` -> JS, `/ws/desktop` -> 101 + yankı (ilk 4 bayt 'HELO' önden gönderilir).
async fn daemon(seen: Arc<Mutex<Vec<String>>>) -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let head = String::from_utf8_lossy(&buf).into_owned();
                seen.lock().unwrap().push(head.clone());
                if head.starts_with("GET /viewer.js?token=") {
                    let ok = head.contains(&format!("token={DTOK}"));
                    let (st, body) = if ok {
                        ("200 OK", "console.log(1)")
                    } else {
                        ("403 Forbidden", "x")
                    };
                    let _ = c
                        .write_all(
                            format!(
                                "HTTP/1.0 {st}\r\nContent-Length: {}\r\n\r\n{body}",
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .await;
                } else if head.starts_with("GET /ws/desktop") {
                    let _ = c.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\nHELO").await;
                    loop {
                        let n = c.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        let _ = c.write_all(&tmp[..n]).await;
                    }
                }
            });
        }
    });
    addr
}

async fn upstream() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut tmp = [0u8; 4096];
                let _ = c.read(&mut tmp).await;
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nUPSTREAM").await;
            });
        }
    });
    addr
}

async fn proxy(d: Daemon) -> SocketAddr {
    let mut t = RouteTable::new();
    for (path, asset) in [(VIEWER_PATH, "viewer.js"), (GESTURES_PATH, "gestures.js")] {
        t.get(
            path,
            Arc::new(AssetHook {
                daemon: d.clone(),
                path,
                asset,
            }),
        );
    }
    t.ws(
        WS_PATH,
        Arc::new(WsDesktopHook {
            token: Token::new(PANEL),
            daemon: d,
        }),
    );
    let px = Proxy::with_secret(upstream().await, "onkapi").with_route_table(t, Token::new(PANEL));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    a
}

async fn call(addr: SocketAddr, req: &str) -> String {
    let mut c = TcpStream::connect(addr).await.unwrap();
    c.write_all(req.as_bytes()).await.unwrap();
    let mut o = Vec::new();
    let _ = c.read_to_end(&mut o).await;
    String::from_utf8_lossy(&o).into_owned()
}

const WSH: &str = "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn assets_need_panel_token_and_follow_daemon_state() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let d = daemon(seen.clone()).await;
    let port = d.port();
    let up: Daemon = Arc::new(move || Some((port, DTOK.to_string())));
    let a = proxy(up).await;
    let r = call(
        a,
        "GET /desktop/viewer.js HTTP/1.1
Host: x
Connection: close

",
    )
    .await;
    assert!(r.starts_with("HTTP/1.1 401"), "panel token yok: {r}");
    let r = call(
        a,
        &format!(
            "GET /desktop/viewer.js?token={PANEL} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(
        r.starts_with("HTTP/1.1 200") && r.ends_with("console.log(1)"),
        "{r}"
    );
    let l = r.to_lowercase();
    assert!(
        l.contains("content-type: text/javascript; charset=utf-8")
            && l.contains("cache-control: no-store"),
        "{r}"
    );
    assert!(
        !seen.lock().unwrap().iter().any(|h| h.contains(PANEL)),
        "panel token daemon'a gitti"
    );
    // daemon yok -> 503 JSON; daemon 403 -> 502
    let none: Daemon = Arc::new(|| None);
    let a2 = proxy(none).await;
    let r = call(a2, &format!("GET /desktop/gestures.js?token={PANEL} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")).await;
    assert!(
        r.starts_with("HTTP/1.1 503")
            && r.ends_with("{\"ok\": false, \"error\": \"remote desktop daemon calismiyor\"}"),
        "{r}"
    );
    let bad: Daemon = Arc::new(move || Some((port, "yanlis".to_string())));
    let a3 = proxy(bad).await;
    let r = call(
        a3,
        &format!(
            "GET /desktop/viewer.js?token={PANEL} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(
        r.starts_with("HTTP/1.1 502") && r.contains("viewer.js alinamadi"),
        "{r}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_bridge_strips_credentials_and_pumps_both_ways() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let d = daemon(seen.clone()).await;
    let port = d.port();
    let a = proxy(Arc::new(move || Some((port, DTOK.to_string())))).await;
    // kimliksiz: 401, daemon'a hiç gidilmez
    let r = call(
        a,
        &format!("GET /ws/desktop HTTP/1.1\r\nHost: x\r\n{WSH}Connection: close\r\n\r\n"),
    )
    .await;
    assert!(r.starts_with("HTTP/1.1 401"), "{r}");
    assert!(seen.lock().unwrap().is_empty());
    let mut c = TcpStream::connect(a).await.unwrap();
    let req = format!("GET /ws/desktop?x=1&token={PANEL}&ticket=T HTTP/1.1\r\nHost: evil\r\nOrigin: http://evil\r\nCookie: cops_ext=zzz\r\n{WSH}\r\n");
    c.write_all(req.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    let mut tmp = [0u8; 4096];
    while !String::from_utf8_lossy(&got).contains("HELO") {
        let n = tokio::time::timeout(std::time::Duration::from_secs(5), c.read(&mut tmp))
            .await
            .unwrap()
            .unwrap();
        assert!(n > 0, "bağlantı kapandı: {}", String::from_utf8_lossy(&got));
        got.extend_from_slice(&tmp[..n]);
    }
    let s = String::from_utf8_lossy(&got).to_string();
    assert!(s.starts_with("HTTP/1.1 101"), "{s}");
    assert!(
        s.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
        "daemon'un accept değeri: {s}"
    );
    c.write_all(b"\x81\x84abcdping").await.unwrap(); // ham bayt: daemon yankılar
    let mut echo = Vec::new();
    while echo.len() < 10 {
        let n = tokio::time::timeout(std::time::Duration::from_secs(5), c.read(&mut tmp))
            .await
            .unwrap()
            .unwrap();
        assert!(n > 0);
        echo.extend_from_slice(&tmp[..n]);
    }
    assert_eq!(&echo[..10], b"\x81\x84abcdping");
    let h = seen.lock().unwrap()[0].clone();
    let l = h.to_lowercase();
    assert!(
        h.starts_with(&format!("GET /ws/desktop?x=1&token={DTOK} HTTP/1.1")),
        "{h}"
    );
    assert!(
        !h.contains(PANEL)
            && !l.contains("cookie:")
            && !l.contains("origin:")
            && !l.contains("host: evil"),
        "kimlik/Origin sızdı: {h}"
    );
    assert!(
        l.contains(&format!("host: 127.0.0.1:{port}")) && l.contains("sec-websocket-key:"),
        "{h}"
    );
    // daemon yok: 503 düz metin
    let none: Daemon = Arc::new(|| None);
    let a2 = proxy(none).await;
    let r = call(
        a2,
        &format!(
            "GET /ws/desktop?token={PANEL} HTTP/1.1\r\nHost: x\r\n{WSH}Connection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(
        r.starts_with("HTTP/1.1 503")
            && r.ends_with("remote desktop daemon calismiyor - once /api/desktop/start"),
        "{r}"
    );
}
