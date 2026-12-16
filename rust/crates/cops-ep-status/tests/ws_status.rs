//! D2a-5 + C3 uçtan uca: gerçek vekil (`cops_proxy::Proxy`, `RouteTable::ws`), gerçek WS istemcileri, sahte durum kaynağı ve
//! sahte Python (mutasyon POST'u). Ağ yok: hepsi loopback.
use cops_auth::authz::BoxFut;
use cops_ep_status::wsstatus::{comparable, frame, PayloadSource, WsStatusHook, WS_PATH};
use cops_ep_term::ws::WsCfg;
use cops_proxy::gate::Wake;
use cops_proxy::routes::RouteTable;
use cops_proxy::ws_ticket::TicketStore;
use cops_proxy::Proxy;
use futures_util::StreamExt;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

const TOKEN: &str = "ws-status-tok-NOT-REAL";

/// `ws_listeners()` süreç geneli bir sayaç: WS bağlayan testler sırayla koşar, yoksa sayım birbirine karışır.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Fake {
    body: Mutex<String>,
    calls: AtomicUsize,
}

impl PayloadSource for Fake {
    fn payload(&self) -> BoxFut<'_, Option<Arc<Vec<u8>>>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let b = self.body.lock().unwrap().clone();
        Box::pin(async move { Some(Arc::new(b.into_bytes())) })
    }
}

/// Sahte Python: her isteğe `{"ok": true}` JSON döner (mutasyon POST'u).
async fn fake_python() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut c, _) = ln.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let _ = c.read(&mut buf).await;
                let b = r#"{"ok": true}"#;
                let _ = c
                    .write_all(
                        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
                            .as_bytes(),
                    )
                    .await;
            });
        }
    });
    addr
}

struct Rig {
    addr: SocketAddr,
    fake: Arc<Fake>,
}

async fn rig(body: &str) -> Rig {
    let fake = Arc::new(Fake {
        body: Mutex::new(body.to_string()),
        calls: AtomicUsize::new(0),
    });
    let wake = Arc::new(Wake::default());
    let cfg = WsCfg::new(
        cops_ep_term::Term::new(
            Box::new(cops_ep_term::NoSessions),
            cops_tmux::Tmux::with_socket("ws-status-test-not-used"),
        ),
        Arc::new(TicketStore::new()),
        cops_auth::Token::new(TOKEN),
    );
    let mut t = RouteTable::new();
    t.ws(
        WS_PATH,
        Arc::new(WsStatusHook::new(Arc::new(cfg), fake.clone(), wake.clone())),
    );
    let px = Proxy::with_secret(fake_python().await, "onkapi")
        .with_route_table(t, cops_auth::Token::new(TOKEN))
        .with_waker(wake);
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(l, px));
    Rig { addr, fake }
}

async fn connect(
    addr: SocketAddr,
    query: &str,
) -> Result<tokio_tungstenite::WebSocketStream<TcpStream>, tokio_tungstenite::tungstenite::Error> {
    let s = TcpStream::connect(addr).await.unwrap();
    tokio_tungstenite::client_async(format!("ws://{addr}/ws{query}"), s)
        .await
        .map(|x| x.0)
}

async fn next_text(
    ws: &mut tokio_tungstenite::WebSocketStream<TcpStream>,
    within: Duration,
) -> Option<String> {
    let r = tokio::time::timeout(within, async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(t))) => return Some(t.to_string()),
                Some(Ok(_)) => {}
                _ => return None,
            }
        }
    })
    .await;
    r.ok().flatten()
}

async fn post(addr: SocketAddr, path: &str) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!("POST {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
}

#[test]
fn comparable_ignores_only_the_volatile_fields() {
    let a = r#"{"sessions": [{"name": "a", "cpu": 1.5}], "diag": {"web_uptime_seconds": 10, "gt": {"uptime_seconds": 5, "x": 1}}, "z": 1, "k": {"b": 1, "a": 2}}"#;
    let b = r#"{"k": {"a": 2, "b": 1}, "z": 1, "diag": {"gt": {"x": 1, "uptime_seconds": 99}, "web_uptime_seconds": 11}, "sessions": [{"cpu": 9.0, "name": "a"}]}"#;
    assert_eq!(comparable(a.as_bytes()), comparable(b.as_bytes()));
    let c = a.replace(r#""x": 1"#, r#""x": 2"#);
    assert_ne!(comparable(a.as_bytes()), comparable(c.as_bytes()));
    let d = a.replace(r#""name": "a""#, r#""name": "b""#);
    assert_ne!(comparable(a.as_bytes()), comparable(d.as_bytes()));
    assert_eq!(comparable(b"not json"), None);
    assert_eq!(
        frame(br#"{"a": 1}"#),
        r#"{"type": "status", "data": {"a": 1}}"#
    );
}

#[tokio::test]
async fn auth_initial_frame_change_and_wake() {
    let _serial = SERIAL.lock().await;
    let r = rig(r#"{"sessions": [], "v": 1}"#).await;
    // yetkisiz: 401, bağlantı kurulmaz
    assert!(connect(r.addr, "").await.is_err());
    assert!(connect(r.addr, "?token=wrong").await.is_err());

    let q = format!("?token={TOKEN}");
    let mut a = connect(r.addr, &q).await.expect("yetkili el sıkışma");
    let first = next_text(&mut a, Duration::from_secs(3)).await.unwrap();
    assert_eq!(
        first,
        r#"{"type": "status", "data": {"sessions": [], "v": 1}}"#
    );

    // Yayıncının İLK turu (`last_snapshot` yok) Python'daki gibi bir kez daha iter; sonra veri değişmedikçe sessizlik
    // (heartbeat 30 sn).
    let dup = next_text(&mut a, Duration::from_millis(2600)).await;
    assert!(dup.is_none_or(|d| d == first));
    assert!(next_text(&mut a, Duration::from_millis(2600))
        .await
        .is_none());

    // veri değişir: <= bir tick (2 sn) içinde
    *r.fake.body.lock().unwrap() = r#"{"sessions": [], "v": 2}"#.into();
    let second = next_text(&mut a, Duration::from_millis(2800))
        .await
        .unwrap();
    assert!(second.contains(r#""v": 2"#), "{second}");

    // C3: Python'a giden mutasyon POST'u yayını bir tick beklemeden uyandırır (<= 1 sn)
    *r.fake.body.lock().unwrap() = r#"{"sessions": [], "v": 3}"#.into();
    let t = std::time::Instant::now();
    post(r.addr, "/api/edit").await;
    let third = next_text(&mut a, Duration::from_millis(1000))
        .await
        .unwrap();
    assert!(third.contains(r#""v": 3"#), "{third}");
    assert!(t.elapsed() < Duration::from_millis(1000));
}

#[tokio::test]
async fn two_clients_one_leaves_other_keeps_streaming_and_no_listener_no_compute() {
    let _serial = SERIAL.lock().await;
    let r = rig(r#"{"v": 1}"#).await;
    let q = format!("?token={TOKEN}");
    let base = cops_proxy::stats::ws_listeners();
    let mut a = connect(r.addr, &q).await.unwrap();
    let mut b = connect(r.addr, &q).await.unwrap();
    assert!(next_text(&mut a, Duration::from_secs(3)).await.is_some());
    assert!(next_text(&mut b, Duration::from_secs(3)).await.is_some());
    // `/api/front/stats` ws_listeners: iki bağlı istemci sayılır, ayrılan düşer, hiçbiri kalmayınca taban
    assert_eq!(cops_proxy::stats::ws_listeners(), base + 2);
    drop(a);
    *r.fake.body.lock().unwrap() = r#"{"v": 2}"#.into();
    let got = next_text(&mut b, Duration::from_millis(2800))
        .await
        .unwrap();
    assert!(got.contains(r#""v": 2"#), "{got}");

    assert_eq!(cops_proxy::stats::ws_listeners(), base + 1);
    // hiç dinleyici kalmayınca hesap yapılmaz
    drop(b);
    tokio::time::sleep(Duration::from_millis(2600)).await; // yayıncı kapanışı fark etsin
    assert_eq!(cops_proxy::stats::ws_listeners(), base);
    let calls = r.fake.calls.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(4500)).await;
    assert_eq!(
        r.fake.calls.load(Ordering::SeqCst),
        calls,
        "dinleyicisiz yayın hesap yaptı"
    );
}
