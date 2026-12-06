//! C0 (dalga 3): POST kancası. Sıra: kimlik (vekil) -> gövde (sınırlı, süreli) -> `LocalAuth::decide_body` -> kanca; kimliksiz
//! istek gövde okunmadan kesilir; `may_pass_body` gövdeyi bayt bayt Python'a yeniden iletir; panik/süre aşımı Python'a DÜŞMEZ
//! (yazan uç); K5 olayı yanıttan ÖNCE alıcıya gider ve yalnız başarılı yanıtta.
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{
    BodyError, EventSink, LocalAuth, LocalVerdict, RouteEvent, RouteHook, RouteRequest,
    RouteResponse,
};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "tok-NOT-REAL";

/// İstek başı + gövdeyi `UPSTREAM:` önekiyle döner (gövdeyi Content-Length kadar okur).
async fn upstream() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut c, _) = ln.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let head_end = loop {
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).to_lowercase();
                let want: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                while buf.len() < head_end + want {
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let mut out = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\nUPSTREAM:",
                    buf.len() + 9
                )
                .into_bytes();
                out.extend_from_slice(&buf);
                let _ = c.write_all(&out).await;
            });
        }
    });
    addr
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct Seen {
    path: String,
    body: Result<Vec<u8>, BodyError>,
}

/// `/api/w/*` yolunu üstlenir (sınır 32 bayt). Gövde `pass` ise Python'a bırakır; `panik`/`yavas` davranışı gövdeden.
struct Writer {
    seen: Mutex<Vec<Seen>>,
    pass: bool,
}

impl Writer {
    fn new(pass: bool) -> Arc<Writer> {
        Arc::new(Writer {
            seen: Mutex::new(vec![]),
            pass,
        })
    }
    fn record(&self, req: &RouteRequest) {
        self.seen.lock().unwrap().push(Seen {
            path: req.view.path.clone(),
            body: req.body.clone().map(|b| b.to_vec()),
        });
    }
}

impl RouteHook for Writer {
    fn route(&self, view: &RequestView) -> Option<usize> {
        view.path.starts_with("/api/w/").then_some(32)
    }
    fn handle(&self, req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        self.record(&req);
        Box::pin(async move {
            match req.body.as_deref() {
                Ok(b"panik") => panic!("kanca paniği (beklenen)"),
                Ok(b"yavas") => tokio::time::sleep(Duration::from_secs(5)).await,
                _ => {}
            }
            RouteResponse {
                status: if req.body.is_err() { 413 } else { 200 },
                headers: vec![],
                body: format!(
                    "RUST:{}",
                    req.body
                        .as_ref()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .unwrap_or_else(|e| format!("{e:?}"))
                )
                .into_bytes(),
            }
        })
    }
    fn timeout(&self) -> Duration {
        Duration::from_millis(500)
    }
    fn may_pass_body(&self) -> bool {
        self.pass
    }
    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        self.record(&req);
        Box::pin(async move {
            match req.body.as_deref() {
                Ok(b"panik") => panic!("kanca paniği (beklenen)"),
                Ok(b"ok") => Some(RouteResponse {
                    status: 200,
                    headers: vec![],
                    body: b"RUST".to_vec(),
                }),
                _ => None,
            }
        })
    }
    fn event_for(&self, view: &RequestView, resp: &RouteResponse) -> Option<RouteEvent> {
        (view.path == "/api/w/event" && resp.status == 200).then(|| RouteEvent {
            name: "register".into(),
            payload: serde_json::json!({"path": view.path}),
        })
    }
}

struct Sink(Mutex<Vec<RouteEvent>>);
impl EventSink for Sink {
    fn emit(&self, ev: &RouteEvent) {
        self.0.lock().unwrap().push(ev.clone());
    }
}

struct Panicky;
impl EventSink for Panicky {
    fn emit(&self, _ev: &RouteEvent) {
        panic!("alıcı paniği (beklenen)");
    }
}

/// `decide` hep Allow; `decide_body` gövde `yasak` ise Forbidden.
struct BodyGate(LocalVerdict, Mutex<u32>);
impl LocalAuth for BodyGate {
    fn decide<'a>(&'a self, _v: &'a RequestView) -> BoxFut<'a, LocalVerdict> {
        let v = self.0;
        Box::pin(async move { v })
    }
    fn decide_body<'a>(&'a self, _v: &'a RequestView, body: &'a [u8]) -> BoxFut<'a, LocalVerdict> {
        *self.1.lock().unwrap() += 1;
        let v = if body == b"yasak" {
            LocalVerdict::Forbidden
        } else {
            LocalVerdict::Default
        };
        Box::pin(async move { v })
    }
}

async fn serve(px: Arc<Proxy>) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(l, px));
    addr
}

fn proxy(up: SocketAddr, hook: Arc<Writer>) -> Arc<Proxy> {
    let mut t = RouteTable::new();
    t.post("/api/w/*", hook);
    Proxy::with_secret(up, "onkapi").with_route_table(t, cops_auth::Token::new(TOKEN))
}

async fn post(addr: SocketAddr, path: &str, extra: &str, body: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: x\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).to_string()
}

fn auth() -> String {
    format!("Authorization: Bearer {TOKEN}\r\n")
}

fn body(r: &str) -> &str {
    r.split_once("\r\n\r\n").map_or("", |x| x.1)
}

#[tokio::test]
async fn post_needs_panel_identity_and_body_is_not_read_for_anonymous() {
    let w = Writer::new(false);
    let addr = serve(proxy(upstream().await, w.clone())).await;
    let r = post(addr, "/api/w/a", "", "x").await;
    assert!(r.starts_with("HTTP/1.1 401"), "{r}");
    assert!(
        w.seen.lock().unwrap().is_empty(),
        "kimliksiz istek kancaya ulaştı"
    );
    let r = post(addr, "/api/w/a", &auth(), "merhaba").await;
    assert_eq!(body(&r), "RUST:merhaba", "{r}");
    assert_eq!(w.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn oversized_body_reaches_hook_as_too_large() {
    let w = Writer::new(false);
    let addr = serve(proxy(upstream().await, w.clone())).await;
    let big = "x".repeat(64);
    let r = post(addr, "/api/w/a", &auth(), &big).await;
    assert!(r.starts_with("HTTP/1.1 413"), "{r}");
    assert_eq!(w.seen.lock().unwrap()[0].body, Err(BodyError::TooLarge));
}

#[tokio::test]
async fn body_gate_runs_after_body_and_can_only_narrow() {
    let w = Writer::new(false);
    let gate = Arc::new(BodyGate(LocalVerdict::Allow, Mutex::new(0)));
    let px = proxy(upstream().await, w.clone()).with_local_auth(gate.clone());
    let addr = serve(px).await;
    // LocalAuth `Allow` dedi: panel token'ı gerekmez; gövde kapısı yasak gövdeyi keser
    let r = post(addr, "/api/w/a", "", "yasak").await;
    assert!(r.starts_with("HTTP/1.1 403"), "{r}");
    assert!(
        w.seen.lock().unwrap().is_empty(),
        "yasak gövde kancaya ulaştı"
    );
    let r = post(addr, "/api/w/a", "", "serbest").await;
    assert_eq!(body(&r), "RUST:serbest", "{r}");
    assert_eq!(*gate.1.lock().unwrap(), 2);
    // `decide` reddederse gövde kapısına hiç gelinmez
    let gate = Arc::new(BodyGate(LocalVerdict::Unauthorized, Mutex::new(0)));
    let px = proxy(upstream().await, Writer::new(false)).with_local_auth(gate.clone());
    let r = post(serve(px).await, "/api/w/a", &auth(), "x").await;
    assert!(r.starts_with("HTTP/1.1 401"), "{r}");
    assert_eq!(*gate.1.lock().unwrap(), 0);
}

#[tokio::test]
async fn pass_body_forwards_the_same_bytes_to_python() {
    let w = Writer::new(true);
    let addr = serve(proxy(upstream().await, w.clone())).await;
    let r = post(addr, "/api/w/a", &auth(), "ok").await;
    assert_eq!(body(&r), "RUST", "{r}");
    let r = post(addr, "/api/w/a?q=1", &auth(), "{\"a\": 1}").await;
    let b = body(&r);
    assert!(b.starts_with("UPSTREAM:POST /api/w/a?q=1 "), "{r}");
    assert!(
        b.ends_with("{\"a\": 1}"),
        "gövde bayt bayt aynı gitmedi: {r}"
    );
    assert!(b.to_lowercase().contains("content-length: 8"), "{r}");
    assert!(b.to_lowercase().contains("x-cops-front: onkapi"), "{r}");
    // gövde sınırı aşılırsa kanca `Err` görür ve `None` derse Python'a gider (gövde kesik OLMADAN yeniden iletilemez: 413)
    let r = post(addr, "/api/w/a", &auth(), &"y".repeat(64)).await;
    assert!(r.starts_with("HTTP/1.1 413"), "{r}");
}

#[tokio::test]
async fn writer_panic_and_timeout_never_fall_through_to_python() {
    for pass in [false, true] {
        let w = Writer::new(pass);
        let addr = serve(proxy(upstream().await, w)).await;
        let r = post(addr, "/api/w/a", &auth(), "panik").await;
        assert!(r.starts_with("HTTP/1.1 500"), "pass={pass}: {r}");
        assert!(!r.contains("UPSTREAM"), "{r}");
    }
    let addr = serve(proxy(upstream().await, Writer::new(false))).await;
    let r = post(addr, "/api/w/a", &auth(), "yavas").await;
    assert!(r.starts_with("HTTP/1.1 503"), "{r}");
}

#[tokio::test]
async fn event_goes_to_sink_before_response_only_on_success() {
    let sink = Arc::new(Sink(Mutex::new(vec![])));
    let px = proxy(upstream().await, Writer::new(false)).with_event_sink(sink.clone());
    let addr = serve(px).await;
    let r = post(addr, "/api/w/event", &auth(), "a").await;
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    let evs = sink.0.lock().unwrap().clone();
    assert_eq!(evs.len(), 1, "{evs:?}");
    assert_eq!(evs[0].name, "register");
    // başarısız yanıt (kanca 413 döner) olay üretmez
    let r = post(addr, "/api/w/event", &auth(), &"z".repeat(64)).await;
    assert!(r.starts_with("HTTP/1.1 413"), "{r}");
    assert_eq!(sink.0.lock().unwrap().len(), 1);
    // alıcı panikleyince yanıt yine döner
    let px = proxy(upstream().await, Writer::new(false)).with_event_sink(Arc::new(Panicky));
    let r = post(serve(px).await, "/api/w/event", &auth(), "a").await;
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
}

#[tokio::test]
async fn unread_body_does_not_poison_keep_alive() {
    // Kimliksiz 401 sonrası aynı bağlantıda ikinci istek: ya doğru yanıt ya kapanmış bağlantı; ASLA önceki gövdenin kalıntısıyla
    // bozulmuş yanıt.
    let addr = serve(proxy(upstream().await, Writer::new(false))).await;
    let mut s = TcpStream::connect(addr).await.unwrap();
    let first = "POST /api/w/a HTTP/1.1\r\nHost: x\r\nContent-Length: 40\r\n\r\nGET /api/w/zz HTTP/1.1\r\nHost: x\r\n\r\n";
    s.write_all(first.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), s.read_to_end(&mut out)).await;
    let text = String::from_utf8_lossy(&out);
    assert!(text.starts_with("HTTP/1.1 401"), "{text}");
    assert_eq!(
        text.matches("HTTP/1.1 ").count(),
        1,
        "gövdedeki sahte istek ikinci yanıt üretti (kaçak): {text}"
    );
}
