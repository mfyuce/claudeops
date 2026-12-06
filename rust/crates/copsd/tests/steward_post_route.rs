//! C4 bağlama: D sınıfı `/api/steward/*` POST uçları copsd rota tablosunda. VARSAYILAN KAPALI (etkinleştirme dosyası yoksa her şey
//! Python'a); açıkken Rust yanıtlar, belgeyi yazar, `ctx.wake` ile `/ws` yayınını uyandırır; geçersiz gövde, D dışı yol, yetkisiz istek,
//! `front_force_proxy` girdisi ve çok kullanıcı Python'a (ya da 401'e) gider.
use cops_proxy::force::ForceProxy;
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "c4-tok-NOT-REAL";
const PATH: &str = "/api/steward/loop-reset";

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

struct World {
    env: cops_state::TestEnv,
    ctx: RouteCtx,
    py: SocketAddr,
}

async fn world(active: bool, multi_user: bool) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.multi_user = multi_user;
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    std::fs::write(root.join("settings.json"), r#"{"stewards": {"iso": {}}}"#).unwrap();
    std::fs::create_dir_all(root.join("steward")).unwrap();
    std::fs::write(
        root.join("steward/state.json"),
        r#"{"loop_guard": {"a": {"n": 1}}}"#,
    )
    .unwrap();
    if active {
        std::fs::write(
            root.join(cops_ep_steward::posthook::ACTIVATION_FILE),
            "on\n",
        )
        .unwrap();
    }
    let py = python().await;
    World { env, ctx, py }
}

async fn serve(w: &World, force: Option<Arc<ForceProxy>>) -> SocketAddr {
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &w.ctx);
    let mut px = Proxy::new(w.py).with_route_table(t, cops_auth::Token::new(TOKEN));
    if let Some(f) = force {
        px = px.with_force_proxy(f);
    }
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    addr
}

/// (başlıklar küçük harf, gövde)
async fn post(addr: SocketAddr, path: &str, body: &str, auth: bool) -> (String, String) {
    let a = if auth {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!(
            "POST {path} HTTP/1.1\r\nHost: x\r\n{a}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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

fn state(w: &World) -> String {
    std::fs::read_to_string(w.env.dir().root().join("steward/state.json")).unwrap()
}

async fn woke(w: &World) -> bool {
    tokio::time::timeout(Duration::from_millis(300), w.ctx.wake.notified())
        .await
        .is_ok()
}

#[tokio::test]
async fn off_by_default_goes_to_python() {
    let w = world(false, false).await;
    let (head, body) = post(serve(&w, None).await, PATH, "{}", true).await;
    assert_eq!(body, "PYTHON", "{head}");
    assert!(state(&w).contains("loop_guard"));
    assert!(!woke(&w).await);
}

#[tokio::test]
async fn active_rust_answers_writes_and_wakes() {
    let w = world(true, false).await;
    let (head, body) = post(serve(&w, None).await, PATH, r#"{"key": "a"}"#, true).await;
    assert!(head.starts_with("http/1.1 200"), "{head}");
    assert_eq!(body, r#"{"ok": true, "cleared": ["a"]}"#);
    assert!(!state(&w).contains("loop_guard"), "{}", state(&w));
    assert!(woke(&w).await, "yazımdan sonra /ws uyandırılmalı");
}

#[tokio::test]
async fn empty_body_is_empty_object() {
    let w = world(true, false).await;
    let (_head, body) = post(serve(&w, None).await, PATH, "", true).await;
    assert_eq!(body, r#"{"ok": true, "cleared": ["a"]}"#);
}

#[tokio::test]
async fn failure_reply_is_rust_but_does_not_wake() {
    let w = world(true, false).await;
    let (_head, body) = post(serve(&w, None).await, PATH, r#"{"key": "yok"}"#, true).await;
    assert!(body.contains(r#""ok": false"#), "{body}");
    assert!(state(&w).contains("loop_guard"));
    assert!(!woke(&w).await);
}

#[tokio::test]
async fn bad_bodies_other_paths_unauthorized_and_force_go_elsewhere() {
    let w = world(true, false).await;
    let a = serve(&w, None).await;
    for b in ["{bozuk", "[1, 2]", "\"x\""] {
        let (head, body) = post(a, PATH, b, true).await;
        assert_eq!(body, "PYTHON", "{b}: {head}");
    }
    // D dışı yol (bağlı değil)
    let (head, body) = post(a, "/api/steward/answer", r#"{"name": "n"}"#, true).await;
    assert_eq!(body, "PYTHON", "{head}");
    // yetkisiz: vekil 401 (gövde okunmaz, hiçbir şey yazılmaz)
    let (head, _) = post(a, PATH, "{}", false).await;
    assert!(head.starts_with("http/1.1 401"), "{head}");
    assert!(state(&w).contains("loop_guard"));
    // uzak kimlik iletimi başlığı: Python
    // force_proxy: uç bazında geri dönüş
    let list = w.env.root().join("front_force_proxy");
    std::fs::write(&list, "/api/steward/loop-reset\n").unwrap();
    let f = Arc::new(ForceProxy::load(&list));
    let (head, body) = post(serve(&w, Some(f)).await, PATH, "{}", true).await;
    assert_eq!(body, "PYTHON", "{head}");
    assert!(state(&w).contains("loop_guard"));
}

#[tokio::test]
async fn multi_user_goes_to_python() {
    let w = world(true, true).await;
    let (head, body) = post(serve(&w, None).await, PATH, "{}", true).await;
    assert_eq!(body, "PYTHON", "{head}");
    assert!(state(&w).contains("loop_guard"));
}

fn services(w: &World) -> String {
    std::fs::read_to_string(w.env.dir().root().join("steward/services.json")).unwrap_or_default()
}

#[tokio::test]
async fn service_add_is_answered_by_rust_and_wakes() {
    let w = world(true, false).await;
    let tok = w.env.root().join("tok");
    std::fs::write(&tok, "x").unwrap();
    std::fs::set_permissions(&tok, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let body = format!(
        r#"{{"name": "svc", "url": "http://127.0.0.1:9/", "token_file": "{}"}}"#,
        tok.display()
    );
    let a = serve(&w, None).await;
    let (_h, out) = post(a, "/api/steward/service/add", &body, true).await;
    assert_eq!(out, r#"{"ok": true, "warning": ""}"#);
    assert!(services(&w).contains(r#""svc""#), "{}", services(&w));
    assert!(woke(&w).await);
    // aynı ad ikinci kez: Rust yanıtı (ok:false), uyandırma yok
    let (_h, out) = post(a, "/api/steward/service/add", &body, true).await;
    assert!(
        out.contains(r#"\u0131tl\u0131"#) && out.contains("svc"),
        "{out}"
    );
    assert!(!woke(&w).await);
    // kalıp dışı URL: Python
    let bad = body.replace("http://127.0.0.1:9/", "ftp://x");
    let (_h, out) = post(a, "/api/steward/service/add", &bad, true).await;
    assert_eq!(out, "PYTHON");
}

#[tokio::test]
async fn skip_resolves_through_process_scan() {
    let w = world(true, false).await;
    let a = serve(&w, None).await;
    let (_h, out) = post(
        a,
        "/api/steward/skip",
        r#"{"name": "zzznoexist", "reason": "r"}"#,
        true,
    )
    .await;
    assert_eq!(out, r#"{"ok": true}"#);
    assert!(state(&w).contains("zzznoexist"), "{}", state(&w));
    assert!(woke(&w).await);
}

#[tokio::test]
async fn skip_without_home_stays_in_python() {
    let mut w = world(true, false).await;
    w.ctx.env.home = None;
    let (_h, out) = post(
        serve(&w, None).await,
        "/api/steward/skip",
        r#"{"name": "n"}"#,
        true,
    )
    .await;
    assert_eq!(out, "PYTHON");
    assert!(!state(&w).contains("last_directive_at"));
}
