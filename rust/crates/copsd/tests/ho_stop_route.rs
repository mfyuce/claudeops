//! B15 bağlama: `POST /api/stop` `ho:true` + `GET /api/stop/status` (`copsd::ho_stop`) rota tablosunda, SAHTE `HoStopFront` ile.
//! VARSAYILAN KAPALI (`front_ho_stop_local` yok ya da front verilmedi: her şey Python'a); açıkken `ho:true` yerel istek front'a gider;
//! `ho` olmayan / `force`/`exact` kolu `session_hook`a (`front_session_close`) ya da Python'a; uzak `host`, `x-cops-fwd`, geçersiz gövde,
//! çok kullanıcı Python'a. KAYIT SIRASI: `/api/stop` tabloda TEK kayıt (yinelenen kayıt açılışta panikler).
use cops_proxy::gate::{RouteEvent, RouteHook, RouteRequest, RouteResponse};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::ho_stop::{HoStopFront, HoStopPostHook};
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "b15-tok-NOT-REAL";

async fn python() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut tmp = [0u8; 8192];
                let _ = c.read(&mut tmp).await;
                let _ = c
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nPYTHON",
                    )
                    .await;
            });
        }
    });
    addr
}

use cops_state::Json;

#[derive(Debug, Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
}

impl HoStopFront for Fake {
    fn post_stop(&self, body: &Json, principal: Option<&str>) -> Option<(u16, Json)> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("POST {} {principal:?}", body.to_compact()));
        let name = body.get("name").and_then(Json::as_str).unwrap_or("");
        match name {
            "python" => None,
            "conflict" => Some((
                400,
                Json::parse(r#"{"ok": false, "code": "ho_force_conflict"}"#).unwrap(),
            )),
            _ => Some((
                200,
                Json::parse(&format!(
                    r#"{{"ok": true, "pending": true, "name": "{name}", "host": "local"}}"#
                ))
                .unwrap(),
            )),
        }
    }
    fn get_status(&self, query: &str) -> (u16, Json) {
        self.calls.lock().unwrap().push(format!("GET {query}"));
        // `name=rust*` = Rust tablosunda iş var; öbürleri iş yok (`HoStopJobs::status` biçimi).
        let body = if query.starts_with("name=rust") {
            RUST_JOB
        } else {
            r#"{"ok": true, "state": "none"}"#
        };
        (200, Json::parse(body).unwrap())
    }
}

const RUST_JOB: &str = r#"{"ok": true, "state": "pending", "started": 1700000000.0}"#;

struct World {
    _env: cops_state::TestEnv,
    ctx: RouteCtx,
    py: SocketAddr,
    fake: Arc<Fake>,
}

struct Opt {
    /// `front_ho_stop_local` dosyası.
    file: bool,
    /// `Hooks::ho_stop` verildi.
    front: bool,
    multi_user: bool,
    /// `front_session_close` dosyası + `ctx.status` (SessionHook kurulabilsin).
    session_close: bool,
}

async fn world(o: Opt) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.multi_user = o.multi_user;
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    if o.file {
        std::fs::write(root.join(copsd::ho_stop::ACTIVATION_FILE), "on\n").unwrap();
    }
    let fake = Arc::new(Fake::default());
    if o.front {
        ctx.ho_stop = Some(fake.clone());
    }
    let py = python().await;
    if o.session_close {
        std::fs::write(
            root.join(copsd::session_hook::CLOSE_ACTIVATION_FILE),
            "on\n",
        )
        .unwrap();
        let dist = env.root().join("repo/py/webui/dist");
        std::fs::create_dir_all(&dist).unwrap();
        let token_file = root.join("web.token");
        std::fs::write(&token_file, TOKEN).unwrap();
        ctx.status = Some(copsd::routes::StatusWiring {
            upstream: py,
            front: Arc::new(cops_proxy::front::FrontSecret::fixed(Some("s"))),
            token_file,
            dist,
            env: cops_providers::real::Env::fixed([("PATH", root.to_string_lossy())]),
        });
    }
    World {
        _env: env,
        ctx,
        py,
        fake,
    }
}

fn table(w: &World) -> RouteTable {
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &w.ctx);
    t
}

async fn serve(w: &World) -> SocketAddr {
    let px = Proxy::new(w.py).with_route_table(table(w), cops_auth::Token::new(TOKEN));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    addr
}

async fn req(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: &str,
    auth: bool,
    extra: &str,
) -> (String, String) {
    let a = if auth {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!(
            "{method} {path} HTTP/1.1\r\nHost: x\r\n{a}{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    let i = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    (
        String::from_utf8_lossy(&out[..i]).to_lowercase(),
        String::from_utf8_lossy(&out[i + 4..]).into_owned(),
    )
}

fn calls(w: &World) -> Vec<String> {
    w.fake.calls.lock().unwrap().clone()
}

const STOP: &str = "/api/stop";
const STATUS: &str = "/api/stop/status";

fn opt(file: bool, front: bool) -> Opt {
    Opt {
        file,
        front,
        multi_user: false,
        session_close: false,
    }
}

fn stop_posts(t: &RouteTable) -> usize {
    t.routes().filter(|r| *r == ("POST", STOP)).count()
}

#[tokio::test]
async fn off_without_file_or_front_goes_to_python() {
    for (file, front) in [(false, true), (true, false), (false, false)] {
        let w = world(opt(file, front)).await;
        assert_eq!(stop_posts(&table(&w)), 0, "kayıt olmamalı");
        assert!(!table(&w).routes().any(|r| r == ("GET", STATUS)));
        let a = serve(&w).await;
        assert_eq!(
            req(a, "POST", STOP, r#"{"ho":true,"name":"a"}"#, true, "")
                .await
                .1,
            "PYTHON"
        );
        assert_eq!(req(a, "GET", STATUS, "", true, "").await.1, "PYTHON");
        assert!(calls(&w).is_empty());
    }
}

#[tokio::test]
async fn ho_true_local_request_goes_to_front_with_no_principal() {
    let w = world(opt(true, true)).await;
    let a = serve(&w).await;
    let (head, body) = req(a, "POST", STOP, r#"{"ho":true,"name":"abc"}"#, true, "").await;
    assert!(head.starts_with("http/1.1 200"), "{head}");
    assert!(head.contains("application/json"), "{head}");
    assert_eq!(
        body,
        r#"{"ok": true, "pending": true, "name": "abc", "host": "local"}"#
    );
    assert_eq!(
        calls(&w),
        vec![r#"POST {"ho": true, "name": "abc"} None"#.to_string()]
    );
    // `host:"local"` ve boş `host` de yerel; `exact`/`lang` front'a aynen geçer
    let (_h, body) = req(
        a,
        "POST",
        STOP,
        r#"{"ho":true,"name":"b","host":"local","exact":true}"#,
        true,
        "",
    )
    .await;
    assert!(body.contains(r#""name": "b""#), "{body}");
    let (_h, body) = req(
        a,
        "POST",
        STOP,
        r#"{"ho":true,"name":"c","host":""}"#,
        true,
        "",
    )
    .await;
    assert!(body.contains(r#""name": "c""#), "{body}");
    // boş gövde `{}` gibi okunur ama `ho` yok: Python
    assert_eq!(req(a, "POST", STOP, "", true, "").await.1, "PYTHON");
    assert_eq!(calls(&w).len(), 3);
}

#[tokio::test]
async fn front_none_and_error_status_are_relayed() {
    let w = world(opt(true, true)).await;
    let a = serve(&w).await;
    // front `None` (ön kapı reddetti vb.) = Python
    assert_eq!(
        req(a, "POST", STOP, r#"{"ho":true,"name":"python"}"#, true, "")
            .await
            .1,
        "PYTHON"
    );
    // front'un 400'ü aynen iletilir
    let (head, body) = req(
        a,
        "POST",
        STOP,
        r#"{"ho":true,"force":true,"name":"conflict"}"#,
        true,
        "",
    )
    .await;
    assert!(head.starts_with("http/1.1 400"), "{head}");
    assert!(body.contains("ho_force_conflict"), "{body}");
    assert_eq!(calls(&w).len(), 2);
}

#[tokio::test]
async fn only_exact_ho_true_reaches_front() {
    let w = world(opt(true, true)).await;
    let a = serve(&w).await;
    for b in [
        r#"{"name":"a"}"#,
        r#"{"ho":false,"name":"a"}"#,
        r#"{"ho":"true","name":"a"}"#,
        r#"{"ho":1,"name":"a"}"#,
        r#"{"ho":null,"name":"a"}"#,
        r#"{"force":true,"name":"a"}"#,
        r#"{"exact":true,"name":"a"}"#,
    ] {
        assert_eq!(req(a, "POST", STOP, b, true, "").await.1, "PYTHON", "{b}");
    }
    assert!(calls(&w).is_empty(), "{:?}", calls(&w));
}

#[tokio::test]
async fn remote_host_fwd_bad_body_unauthorized_and_multi_user_go_elsewhere() {
    let w = world(opt(true, true)).await;
    let a = serve(&w).await;
    for b in [
        r#"{"ho":true,"name":"a","host":"node_b"}"#,
        r#"{"ho":true,"name":"a","host":7}"#,
        "{bozuk",
        "[1, 2]",
        "\"x\"",
    ] {
        assert_eq!(req(a, "POST", STOP, b, true, "").await.1, "PYTHON", "{b}");
    }
    assert_eq!(
        req(
            a,
            "POST",
            STOP,
            r#"{"ho":true,"name":"a"}"#,
            true,
            "X-Cops-Fwd-User: u\r\n"
        )
        .await
        .1,
        "PYTHON"
    );
    assert!(req(a, "POST", STOP, r#"{"ho":true,"name":"a"}"#, false, "")
        .await
        .0
        .starts_with("http/1.1 401"));
    assert!(calls(&w).is_empty(), "{:?}", calls(&w));
    // çok kullanıcı: ne POST ne GET kaydedilir
    let m = world(Opt {
        multi_user: true,
        ..opt(true, true)
    })
    .await;
    assert_eq!(stop_posts(&table(&m)), 0);
    let ma = serve(&m).await;
    assert_eq!(
        req(ma, "POST", STOP, r#"{"ho":true,"name":"a"}"#, true, "")
            .await
            .1,
        "PYTHON"
    );
    assert_eq!(req(ma, "GET", STATUS, "", true, "").await.1, "PYTHON");
    assert!(calls(&m).is_empty());
}

#[tokio::test]
async fn status_with_a_rust_job_is_answered_locally_not_host_routed() {
    let w = world(opt(true, true)).await;
    let a = serve(&w).await;
    // `host` sorguda iş anahtarıdır, yönlendirme DEĞİL: uzak ad bile tabloda iş varsa yerelde cevaplanır
    for host in ["local", "node_b"] {
        let (head, body) = req(
            a,
            "GET",
            &format!("{STATUS}?name=rust&host={host}"),
            "",
            true,
            "",
        )
        .await;
        assert!(head.starts_with("http/1.1 200"), "{head}");
        assert!(head.contains("application/json"), "{head}");
        assert_eq!(body, RUST_JOB);
    }
    assert_eq!(
        calls(&w),
        vec![
            "GET name=rust&host=local".to_string(),
            "GET name=rust&host=node_b".to_string()
        ]
    );
    // vekilli istek ve kimliksiz istek
    assert_eq!(
        req(
            a,
            "GET",
            &format!("{STATUS}?name=rust"),
            "",
            true,
            "X-Cops-Fwd-User: u\r\n"
        )
        .await
        .1,
        "PYTHON"
    );
    assert!(req(a, "GET", &format!("{STATUS}?name=rust"), "", false, "")
        .await
        .0
        .starts_with("http/1.1 401"));
    assert_eq!(calls(&w).len(), 2);
}

#[tokio::test]
async fn status_without_a_rust_job_goes_to_python() {
    let w = world(opt(true, true)).await;
    let a = serve(&w).await;
    // yerel (anahtar açılmadan başlamış iş), uzak host, ucli alt ajan adı, sorgusuz
    for q in [
        "?name=a&host=local",
        "?name=a&host=node_b",
        "?name=proj_aj1&host=local",
        "",
    ] {
        assert_eq!(
            req(a, "GET", &format!("{STATUS}{q}"), "", true, "").await.1,
            "PYTHON",
            "{q}"
        );
    }
    // Rust tablosuna SORULDU, sonra Python'a bırakıldı
    assert_eq!(calls(&w).len(), 4, "{:?}", calls(&w));
    // kimliksiz istek Python'a da tabloya da ulaşmaz
    assert!(req(a, "GET", STATUS, "", false, "")
        .await
        .0
        .starts_with("http/1.1 401"));
    assert_eq!(calls(&w).len(), 4);
}

#[tokio::test]
async fn other_paths_and_methods_are_untouched() {
    let w = world(opt(true, true)).await;
    let a = serve(&w).await;
    for (m, p) in [
        ("POST", "/api/start"),
        ("POST", "/api/stop/status"),
        ("GET", "/api/stop"),
        ("POST", "/api/stopx"),
        ("GET", "/api/stop/other"),
    ] {
        assert_eq!(
            req(a, m, p, r#"{"ho":true,"name":"a"}"#, true, "").await.1,
            "PYTHON",
            "{m} {p}"
        );
    }
    assert!(calls(&w).is_empty());
}

#[tokio::test]
async fn stop_is_a_single_registration_shared_with_session_close() {
    // `front_session_close` + `front_ho_stop_local` birlikte: `/api/stop` TEK POST kaydı (yinelenen kayıt `register`de panikler).
    let w = world(Opt {
        session_close: true,
        ..opt(true, true)
    })
    .await;
    let t = table(&w);
    assert_eq!(stop_posts(&t), 1, "{:?}", t.routes().collect::<Vec<_>>());
    let a = serve(&w).await;
    // `ho:true` front'a gider
    let (_h, body) = req(a, "POST", STOP, r#"{"ho":true,"name":"abc"}"#, true, "").await;
    assert!(body.contains(r#""pending": true"#), "{body}");
    // `force` + boş ad: `session_hook`un kendi 400'ü (yan etkisiz); front çağrılmaz
    let (head, body) = req(a, "POST", STOP, r#"{"force":true,"name":""}"#, true, "").await;
    assert!(head.starts_with("http/1.1 400"), "{head} {body}");
    assert_ne!(body, "PYTHON");
    // `ho` olmayan düz kol (ne force ne exact): session_hook Python'a bırakır
    assert_eq!(
        req(a, "POST", STOP, r#"{"name":"x"}"#, true, "").await.1,
        "PYTHON"
    );
    // bozuk gövde: session_hook'un 400'ü (ho kancası karar vermez)
    let (head, _b) = req(a, "POST", STOP, "{bozuk", true, "").await;
    assert!(head.starts_with("http/1.1 400"), "{head}");
    // vekilli (`x-cops-fwd`) istek: `session_hook` önceki gibi üstlenir (ho kancası eklenince davranış DEĞİŞMEZ)
    let (head, _b) = req(
        a,
        "POST",
        STOP,
        r#"{"force":true,"name":""}"#,
        true,
        "X-Cops-Fwd-User: u\r\n",
    )
    .await;
    assert!(head.starts_with("http/1.1 400"), "{head}");
    // ... ama `ho:true` vekilli istek Python'a (ho kancası vekilsizdir, session_hook `ho:true`yu bırakır)
    assert_eq!(
        req(
            a,
            "POST",
            STOP,
            r#"{"ho":true,"name":"a"}"#,
            true,
            "X-Cops-Fwd-User: u\r\n"
        )
        .await
        .1,
        "PYTHON"
    );
    // uzak host + `ho:true`: ho kancası üstlenmez, session_hook da `ho:true`da Python'a bırakır
    assert_eq!(
        req(
            a,
            "POST",
            STOP,
            r#"{"ho":true,"name":"a","host":"node_b"}"#,
            true,
            ""
        )
        .await
        .1,
        "PYTHON"
    );
    assert_eq!(calls(&w).len(), 1, "{:?}", calls(&w));
}

#[tokio::test]
async fn session_close_alone_still_registers_its_own_stop() {
    // ho dosyası yok: `/api/stop` yine `session_hook`un kaydı (geriye dönük davranış aynı)
    let w = world(Opt {
        session_close: true,
        ..opt(false, true)
    })
    .await;
    assert_eq!(stop_posts(&table(&w)), 1);
    let a = serve(&w).await;
    let (head, _b) = req(a, "POST", STOP, r#"{"force":true,"name":""}"#, true, "").await;
    assert!(head.starts_with("http/1.1 400"), "{head}");
    assert_eq!(
        req(a, "POST", STOP, r#"{"ho":true,"name":"a"}"#, true, "")
            .await
            .1,
        "PYTHON"
    );
    assert!(calls(&w).is_empty());
    // ho açık, session_close kapalı: yalnız ho kolu; `force` Python
    let w = world(opt(true, true)).await;
    let a = serve(&w).await;
    assert_eq!(
        req(a, "POST", STOP, r#"{"force":true,"name":"a"}"#, true, "")
            .await
            .1,
        "PYTHON"
    );
}

// ---- K5 olay süzgeci (birim; `RouteHook::event_for` doğrudan) ----

struct EventSession;
impl RouteHook for EventSession {
    fn route(&self, _v: &cops_auth::authz::RequestView) -> Option<usize> {
        Some(1024)
    }
    fn handle(
        &self,
        _r: RouteRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RouteResponse> + Send + '_>> {
        Box::pin(async { RouteResponse::error(500, "x") })
    }
    fn event_for(
        &self,
        view: &cops_auth::authz::RequestView,
        _resp: &RouteResponse,
    ) -> Option<RouteEvent> {
        Some(RouteEvent {
            name: "closed".into(),
            payload: serde_json::json!({"path": view.path}),
        })
    }
}

fn view() -> cops_auth::authz::RequestView {
    cops_auth::authz::RequestView {
        method: "POST".into(),
        path: STOP.into(),
        raw_query: String::new(),
        headers: vec![],
        client_ip: "127.0.0.1".parse().unwrap(),
        peer_loopback: true,
    }
}

fn resp(body: &str) -> RouteResponse {
    RouteResponse {
        status: 200,
        headers: vec![],
        body: body.as_bytes().to_vec(),
    }
}

#[test]
fn k5_event_only_for_session_replies_never_for_ho_replies() {
    let session: Arc<dyn RouteHook> = Arc::new(EventSession);
    let h = HoStopPostHook::new(Arc::new(Fake::default()), Some(session), false);
    // `ho` başlatma yanıtları (pending / aynı oturuma ikinci istek / ad yok): olay YOK (`closed` olayını iş gerçek kapanışta yollar)
    for b in [
        r#"{"ok": true, "pending": true, "name": "a", "host": "local"}"#,
        r#"{"ok": true, "pending": true, "name": "a", "host": "local", "already": true}"#,
        r#"{"ok": false, "error": "name required"}"#,
    ] {
        assert_eq!(h.event_for(&view(), &resp(b)), None, "{b}");
    }
    // `session_hook` kapatma yanıtı: olay geçer
    let ev = h.event_for(&view(), &resp(r#"{"ok": true, "closed": ["a"]}"#));
    assert_eq!(ev.map(|e| e.name), Some("closed".to_string()));
    // oturum kancası yoksa olay yok
    let h = HoStopPostHook::new(Arc::new(Fake::default()), None, false);
    assert_eq!(
        h.event_for(&view(), &resp(r#"{"ok": true, "closed": ["a"]}"#)),
        None
    );
}

#[test]
fn route_claims_only_post_stop() {
    let h = HoStopPostHook::new(Arc::new(Fake::default()), None, false);
    assert!(h.route(&view()).is_some());
    let mut v = view();
    v.method = "GET".into();
    assert!(h.route(&v).is_none());
    let mut v = view();
    v.path = "/api/stop/status".into();
    assert!(h.route(&v).is_none());
    let mut v = view();
    v.headers.push(("x-cops-fwd-user".into(), "u".into()));
    assert!(
        h.route(&v).is_none(),
        "oturum kancası yokken vekilli istek Python'a"
    );
    // çok kullanıcı: kanca hiç üstlenmez
    let h = HoStopPostHook::new(Arc::new(Fake::default()), None, true);
    assert!(h.route(&view()).is_none());
}

/// Fabrika: `session_hook` ile AYNI `SessionSvc` örneği (tek örnek) ve çalışan `/ws` uyandırması verilir.
#[tokio::test]
async fn factory_gets_the_shared_session_svc_and_the_ws_wake() {
    let mut o = opt(true, false);
    o.session_close = true;
    let mut w = world(o).await;
    let seen: Arc<Mutex<Option<copsd::ho_stop::HoStopEnv>>> = Arc::default();
    let (s2, fake) = (seen.clone(), w.fake.clone());
    w.ctx.ho_stop_factory = Some(copsd::ho_stop::HoStopFactory(Arc::new(move |env| {
        *s2.lock().unwrap() = Some(env);
        Some(fake.clone() as Arc<dyn HoStopFront>)
    })));
    assert!(copsd::ho_stop::active(&w.ctx).is_some());
    let env = seen.lock().unwrap().take().expect("fabrika çağrıldı");
    assert!(
        Arc::ptr_eq(&env.svc, &w.ctx.shared_session_svc().unwrap()),
        "tek SessionSvc örneği"
    );
    env.wake.wake();
    tokio::time::timeout(Duration::from_secs(2), w.ctx.wake.notified())
        .await
        .expect("uyandırma ctx.wake'e ulaştı");
    // hazır front verilmişse fabrika çağrılmaz
    w.ctx.ho_stop = Some(w.fake.clone());
    *seen.lock().unwrap() = None;
    assert!(copsd::ho_stop::active(&w.ctx).is_some());
    assert!(seen.lock().unwrap().is_none());
}
