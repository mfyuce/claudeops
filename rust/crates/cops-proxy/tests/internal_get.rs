//! B3b-2: `Proxy::with_internal_get` (`/api/_internal/hosts-cache`). Dışarıya 404 kalır; yalnız loopback eş + ön kapı gizlisi
//! + eşin uid'i (gerçek `/proc`; test süreci bizim uid'imiz) tutarsa uç cevaplar. Diğer iç yollar HER ZAMAN 404.
use cops_proxy::gate::InternalGet;
use cops_proxy::Proxy;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const PATH: &str = "/api/_internal/hosts-cache";

struct Fixed(Option<&'static str>);
impl InternalGet for Fixed {
    fn get(&self) -> Option<Vec<u8>> {
        self.0.map(|s| s.as_bytes().to_vec())
    }
}

async fn serve(px: Arc<Proxy>) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(l, px));
    addr
}

async fn raw(addr: SocketAddr, req: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

fn get(path: &str, secret: Option<&str>) -> String {
    let h = secret.map_or(String::new(), |s| format!("X-Cops-Front: {s}\r\n"));
    format!("GET {path} HTTP/1.1\r\nHost: x\r\n{h}Connection: close\r\n\r\n")
}

fn status(r: &str) -> &str {
    r.lines().next().unwrap_or("")
}

async fn proxy(body: Option<&'static str>) -> SocketAddr {
    // üst sunucu kullanılmaz (iç uç Python'a gitmez): kapalı bir port yeter
    let dead: SocketAddr = "127.0.0.1:9".parse().unwrap();
    serve(Proxy::with_secret(dead, "onkapi").with_internal_get(PATH, Arc::new(Fixed(body)))).await
}

#[tokio::test]
async fn answers_only_with_secret_and_stays_404_otherwise() {
    let addr = proxy(Some(r#"{"ok":true,"hosts":[]}"#)).await;
    let ok = raw(addr, &get(PATH, Some("onkapi"))).await;
    assert!(status(&ok).contains("200"), "{ok}");
    assert!(ok.ends_with(r#"{"ok":true,"hosts":[]}"#), "{ok}");
    assert!(ok.to_ascii_lowercase().contains("cache-control: no-store"));
    // gizli yok / yanlış / boş: dış istemciyle AYNI 404
    for secret in [None, Some("yanlis"), Some("")] {
        let r = raw(addr, &get(PATH, secret)).await;
        assert!(status(&r).contains("404"), "{secret:?}: {r}");
        assert!(r.contains(r#"{"error":"not found"}"#));
        assert!(!r.contains("hosts"));
    }
    // yöntem, sorgu, başka iç yollar: gizli doğru olsa da 404
    for req in [
        format!("POST {PATH} HTTP/1.1\r\nHost: x\r\nX-Cops-Front: onkapi\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        get(&format!("{PATH}?full=1"), Some("onkapi")),
        get("/api/_internal/authz", Some("onkapi")),
        get(&format!("{PATH}/x"), Some("onkapi")),
        get(&format!("/{PATH}"), Some("onkapi")),
    ] {
        let r = raw(addr, &req).await;
        assert!(status(&r).contains("404"), "{req}: {r}");
    }
}

#[tokio::test]
async fn no_data_is_503_and_unconfigured_proxy_is_404() {
    let addr = proxy(None).await;
    let r = raw(addr, &get(PATH, Some("onkapi"))).await;
    assert!(status(&r).contains("503"), "{r}");
    let dead: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let addr = serve(Proxy::with_secret(dead, "onkapi")).await;
    let r = raw(addr, &get(PATH, Some("onkapi"))).await;
    assert!(status(&r).contains("404"), "{r}");
}
