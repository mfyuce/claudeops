//! C6d ses akışı uçtan uca: vekil + sahte `Backend` (alt süreç yok). Kimlik, MP3 akışı, dinleyici sınırı, kopunca temizlik.
use cops_auth::authz::BoxFut;
use cops_auth::Token;
use cops_ep_desktop::audio::{
    AudioHooks, Backend, LiveHook, Pipeline, StateHook, LIVE_PATH, STATE_PATH,
};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};

const TOK: &str = "audio-tok-NOT-REAL";

/// Sonsuz "mp3": düşünce sayaç artar (boru hattının bırakıldığının kanıtı).
struct Endless(Arc<AtomicUsize>);
impl AsyncRead for Endless {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let n = buf.remaining().min(1024);
        buf.put_slice(&vec![b'M'; n]);
        Poll::Ready(Ok(()))
    }
}
impl Drop for Endless {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct Fake {
    missing: Vec<String>,
    source: &'static str,
    dropped: Arc<AtomicUsize>,
}
impl Backend for Fake {
    fn missing(&self) -> Vec<String> {
        self.missing.clone()
    }
    fn default_monitor(&self) -> BoxFut<'_, String> {
        Box::pin(async { self.source.to_string() })
    }
    fn open(&self, _source: &str) -> io::Result<Pipeline> {
        Ok(Pipeline::new(
            Box::new(Endless(self.dropped.clone())),
            vec![],
        ))
    }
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
                let mut t = [0u8; 4096];
                let _ = c.read(&mut t).await;
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nUPSTREAM").await;
            });
        }
    });
    addr
}

async fn rig(backend: Fake) -> SocketAddr {
    let hooks = AudioHooks::new(Arc::new(backend));
    let mut t = RouteTable::new();
    t.get(STATE_PATH, Arc::new(StateHook(hooks.clone())));
    t.stream_get(LIVE_PATH, Arc::new(LiveHook(hooks)));
    let px = Proxy::with_secret(upstream().await, "onkapi").with_route_table(t, Token::new(TOK));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    addr
}

fn fake(dropped: &Arc<AtomicUsize>) -> Fake {
    Fake {
        missing: vec![],
        source: "alsa.monitor",
        dropped: dropped.clone(),
    }
}

async fn get(addr: SocketAddr, path: &str, auth: bool) -> TcpStream {
    let mut c = TcpStream::connect(addr).await.unwrap();
    let a = if auth {
        format!("Authorization: Bearer {TOK}\r\n")
    } else {
        String::new()
    };
    c.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: x\r\n{a}Connection: close\r\n\r\n").as_bytes(),
    )
    .await
    .unwrap();
    c
}

async fn head_and_some(c: &mut TcpStream) -> String {
    let mut buf = vec![0u8; 8192];
    let n = tokio::time::timeout(Duration::from_secs(5), c.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

async fn read_all(c: &mut TcpStream) -> String {
    let mut o = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut o)).await;
    String::from_utf8_lossy(&o).into_owned()
}

async fn wait(what: &str, f: impl Fn() -> bool) {
    for _ in 0..100 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what}");
}

#[tokio::test]
async fn state_json_matches_python_shape() {
    let d = Arc::default();
    let addr = rig(fake(&d)).await;
    let r = read_all(&mut get(addr, STATE_PATH, true).await).await;
    assert!(r.contains(r#"{"ok": true, "available": true, "missing": [], "listeners": 0, "max_listeners": 2, "source": "alsa.monitor"}"#), "{r}");
    let r = read_all(&mut get(addr, STATE_PATH, false).await).await;
    assert!(r.starts_with("HTTP/1.1 401"), "{r}");
}

#[tokio::test]
async fn live_requires_auth_and_reports_errors_like_python() {
    let d = Arc::default();
    let addr = rig(fake(&d)).await;
    assert!(read_all(&mut get(addr, LIVE_PATH, false).await)
        .await
        .starts_with("HTTP/1.1 401"));
    let m = Fake {
        missing: vec!["parec".into(), "ffmpeg".into()],
        source: "x",
        dropped: Arc::default(),
    };
    let r = read_all(&mut get(rig(m).await, LIVE_PATH, true).await).await;
    assert!(
        r.starts_with("HTTP/1.1 503") && r.contains("audio tools missing: parec, ffmpeg"),
        "{r}"
    );
    let n = Fake {
        missing: vec![],
        source: "",
        dropped: Arc::default(),
    };
    let r = read_all(&mut get(rig(n).await, LIVE_PATH, true).await).await;
    assert!(
        r.starts_with("HTTP/1.1 503") && r.contains("no default audio output"),
        "{r}"
    );
}

#[tokio::test]
async fn streams_limits_listeners_and_cleans_up_on_disconnect() {
    let d: Arc<AtomicUsize> = Arc::default();
    let addr = rig(fake(&d)).await;
    let mut a = get(addr, LIVE_PATH, true).await;
    let h = head_and_some(&mut a).await;
    assert!(h.starts_with("HTTP/1.1 200"), "{h}");
    let low = h.to_ascii_lowercase();
    assert!(
        low.contains("content-type: audio/mpeg")
            && low.contains("cache-control: no-store")
            && low.contains("connection: close"),
        "{h}"
    );
    let mut b = get(addr, LIVE_PATH, true).await;
    assert!(head_and_some(&mut b).await.starts_with("HTTP/1.1 200"));
    // üçüncü dinleyici: 429
    let r = read_all(&mut get(addr, LIVE_PATH, true).await).await;
    assert!(
        r.starts_with("HTTP/1.1 429") && r.contains("too many listeners"),
        "{r}"
    );
    let st = read_all(&mut get(addr, STATE_PATH, true).await).await;
    assert!(st.contains(r#""listeners": 2"#), "{st}");
    // biri kopar: boru hattı düşer, yuva boşalır, yeniden bağlanılabilir
    drop(a);
    wait("pipeline dropped", || d.load(Ordering::SeqCst) >= 1).await;
    let mut c = get(addr, LIVE_PATH, true).await;
    assert!(head_and_some(&mut c).await.starts_with("HTTP/1.1 200"));
    drop((b, c));
    wait("all released", || d.load(Ordering::SeqCst) >= 3).await;
    let st = read_all(&mut get(addr, STATE_PATH, true).await).await;
    assert!(st.contains(r#""listeners": 0"#), "{st}");
}
