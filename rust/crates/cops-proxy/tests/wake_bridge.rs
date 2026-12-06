//! C3 (dalga 3): Python'a aktarılan mutasyon POST'unun `200 + JSON + "ok": true` yanıtı `/ws` yayınını uyandırır
//! (Python `_json_notify` kuralının dışarıdan kopyası). Yanıt gövdesi istemciye AYNEN gider.
use cops_proxy::gate::{Wake, WakeSink};
use cops_proxy::Proxy;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Upstream: ilk satırdaki yola göre gövde, tür ve uzunluk seçer.
async fn upstream() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut c, _) = ln.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = c.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let (ctype, status, body) = match path.as_str() {
                    "/api/edit" => (
                        "application/json",
                        200,
                        r#"{"ok": true, "x": 1}"#.to_string(),
                    ),
                    "/api/fail" => ("application/json", 200, r#"{"ok": false}"#.to_string()),
                    "/api/err" => ("application/json", 500, r#"{"ok": true}"#.to_string()),
                    "/api/text" => ("text/plain", 200, r#"{"ok": true}"#.to_string()),
                    "/api/term/input" => ("application/json", 200, r#"{"ok": true}"#.to_string()),
                    "/api/big" => (
                        "application/json",
                        200,
                        format!(r#"{{"ok": true, "pad": "{}"}}"#, "a".repeat(70_000)),
                    ),
                    _ => ("application/json", 200, "[1, 2]".to_string()),
                };
                let _ = c
                    .write_all(
                        format!(
                            "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    addr
}

struct Count(AtomicUsize);
impl WakeSink for Count {
    fn wake(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

async fn serve(sink: Arc<dyn WakeSink>) -> SocketAddr {
    let px = Proxy::with_secret(upstream().await, "onkapi").with_waker(sink);
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(l, px));
    addr
}

async fn call(addr: SocketAddr, method: &str, path: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!(
            "{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

#[tokio::test]
async fn ok_true_post_wakes_and_body_is_unchanged() {
    let c = Arc::new(Count(AtomicUsize::new(0)));
    let a = serve(c.clone()).await;
    let r = call(a, "POST", "/api/edit").await;
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    assert!(r.ends_with(r#"{"ok": true, "x": 1}"#), "{r}");
    assert_eq!(c.0.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn everything_else_does_not_wake() {
    let c = Arc::new(Count(AtomicUsize::new(0)));
    let a = serve(c.clone()).await;
    for (m, p) in [
        ("POST", "/api/fail"),       // ok: false
        ("POST", "/api/err"),        // 500
        ("POST", "/api/text"),       // JSON değil
        ("POST", "/api/term/input"), // yüksek frekanslı, Python da bildirmez
        ("POST", "/api/big"),        // > 64 KiB
        ("POST", "/api/other"),      // gövde nesne değil
        ("GET", "/api/edit"),        // GET
    ] {
        let r = call(a, m, p).await;
        assert!(r.starts_with("HTTP/1.1 "), "{m} {p}: {r}");
    }
    assert_eq!(c.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn wake_coalesces_until_consumed() {
    let w = Arc::new(Wake::default());
    w.wake();
    w.wake();
    tokio::time::timeout(Duration::from_millis(200), w.notified())
        .await
        .expect("ilk uyandırma tüketilir");
    assert!(
        tokio::time::timeout(Duration::from_millis(100), w.notified())
            .await
            .is_err(),
        "birleşmiş uyandırma tek kez"
    );
}
