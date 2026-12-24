//! C9 bağlama: reviewer HTTP yüzü (`copsd::review`) rota tablosunda, SAHTE `ReviewFront` ile. VARSAYILAN KAPALI (`front_review` yok ya da
//! front verilmedi: her şey Python'a); açıkken GET/POST yanıtlanır, yazan yanıt `/ws`i uyandırır; `review/export` üç kolu; `pool`
//! ep-steward kancasından Python'a bırakılan kolda Rust koşucu koluna düşer; çok kullanıcı / `X-Cops-Fwd` / yetkisiz istek Python'a/401'e.
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "c4-tok-NOT-REAL";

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

use cops_review_run::front::{ExportOutcome, ReviewFront};
use cops_state::json::Json;
use std::sync::Mutex;

#[derive(Debug, Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    export: Mutex<Option<ExportOutcome>>,
}

impl ReviewFront for Fake {
    fn get(&self, path: &str, qs: &[(String, String)]) -> Option<Json> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("GET {path} {qs:?}"));
        Json::parse(r#"{"ok": true, "from": "rust"}"#).ok()
    }
    fn post(&self, path: &str, body: &Json, _qs: &[(String, String)]) -> Option<Json> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("POST {path} {}", body.to_compact()));
        if body
            .as_object()
            .and_then(|m| m.get("action"))
            .and_then(Json::as_str)
            == Some("add")
        {
            return None; // gerçek `Http::post`: `add|enable|focus|unfocus` bu modülün DEĞİL
        }
        if body.as_object().and_then(|m| m.get("fail")).is_some() {
            return Json::parse(r#"{"ok": false, "error": "x"}"#).ok();
        }
        Json::parse(r#"{"ok": true}"#).ok()
    }
    fn export(&self, _b: &Json, _q: &[(String, String)]) -> ExportOutcome {
        self.calls.lock().unwrap().push("EXPORT".into());
        self.export
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(ExportOutcome::Python)
    }
    fn open_runs(&self) -> bool {
        false
    }
}

struct World {
    _env: cops_state::TestEnv,
    ctx: RouteCtx,
    py: SocketAddr,
    fake: Arc<Fake>,
}

async fn world(active: bool, multi_user: bool, front: bool, steward_post: bool) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.multi_user = multi_user;
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    std::fs::write(
        root.join("settings.json"),
        r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(root.join("steward")).unwrap();
    if active {
        std::fs::write(root.join(copsd::review::ACTIVATION_FILE), "on\n").unwrap();
    }
    if steward_post {
        std::fs::write(
            root.join(cops_ep_steward::posthook::ACTIVATION_FILE),
            "on\n",
        )
        .unwrap();
    }
    let fake = Arc::new(Fake::default());
    if front {
        ctx.review = Some(fake.clone());
    }
    let py = python().await;
    World {
        _env: env,
        ctx,
        py,
        fake,
    }
}

async fn serve(w: &World) -> SocketAddr {
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &w.ctx);
    let px = Proxy::new(w.py).with_route_table(t, cops_auth::Token::new(TOKEN));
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

async fn woke(w: &World) -> bool {
    tokio::time::timeout(Duration::from_millis(300), w.ctx.wake.notified())
        .await
        .is_ok()
}

fn calls(w: &World) -> Vec<String> {
    w.fake.calls.lock().unwrap().clone()
}

const STATE: &str = "/api/steward/review/state";
const RUN: &str = "/api/steward/review/run";
const POOL: &str = "/api/steward/review/pool";
const EXPORT: &str = "/api/steward/review/export";

#[tokio::test]
async fn off_without_file_or_front_goes_to_python() {
    for (active, front) in [(false, true), (true, false)] {
        let w = world(active, false, front, false).await;
        let a = serve(&w).await;
        assert_eq!(req(a, "GET", STATE, "", true, "").await.1, "PYTHON");
        assert_eq!(req(a, "POST", RUN, "{}", true, "").await.1, "PYTHON");
        assert!(calls(&w).is_empty());
    }
}

#[tokio::test]
async fn get_is_answered_with_decoded_query_and_post_wakes_only_on_ok() {
    let w = world(true, false, true, false).await;
    let a = serve(&w).await;
    let (head, body) = req(
        a,
        "GET",
        &format!("{STATE}?steward=rev&x=a%20b+c&empty="),
        "",
        true,
        "",
    )
    .await;
    assert!(head.starts_with("http/1.1 200"), "{head}");
    assert_eq!(body, r#"{"ok": true, "from": "rust"}"#);
    assert_eq!(
        calls(&w),
        vec![r#"GET /api/steward/review/state [("steward", "rev"), ("x", "a b c")]"#]
    );
    assert!(!woke(&w).await, "GET uyandırmaz");
    let (_h, body) = req(a, "POST", RUN, r#"{"project": "p"}"#, true, "").await;
    assert_eq!(body, r#"{"ok": true}"#);
    assert!(woke(&w).await);
    let (_h, body) = req(a, "POST", RUN, r#"{"fail": 1}"#, true, "").await;
    assert!(body.contains(r#""ok": false"#));
    assert!(!woke(&w).await, "başarısız yanıt uyandırmaz");
}

#[tokio::test]
async fn bad_bodies_unauthorized_fwd_and_multi_user_go_elsewhere() {
    let w = world(true, false, true, false).await;
    let a = serve(&w).await;
    for b in ["{bozuk", "[1, 2]", "\"x\""] {
        assert_eq!(req(a, "POST", RUN, b, true, "").await.1, "PYTHON", "{b}");
    }
    assert_eq!(
        req(a, "GET", STATE, "", true, "X-Cops-Fwd-User: u\r\n")
            .await
            .1,
        "PYTHON"
    );
    assert_eq!(
        req(a, "GET", &format!("{STATE}?host=node_b"), "", true, "")
            .await
            .1,
        "PYTHON"
    );
    assert!(req(a, "POST", RUN, "{}", false, "")
        .await
        .0
        .starts_with("http/1.1 401"));
    assert!(calls(&w).is_empty());
    let m = world(true, true, true, false).await;
    assert_eq!(
        req(serve(&m).await, "GET", STATE, "", true, "").await.1,
        "PYTHON"
    );
}

#[tokio::test]
async fn export_three_arms() {
    let w = world(true, false, true, false).await;
    let a = serve(&w).await;
    *w.fake.export.lock().unwrap() = Some(ExportOutcome::Done(
        Json::parse(r#"{"ok": true, "n": 1}"#).unwrap(),
    ));
    let (_h, body) = req(a, "POST", EXPORT, r#"{"project": "p"}"#, true, "").await;
    assert_eq!(body, r#"{"ok": true, "n": 1}"#);
    assert!(woke(&w).await);
    // Local: ep-steward kancası yok (steward_post kapalı) -> Python
    *w.fake.export.lock().unwrap() = Some(ExportOutcome::Local);
    assert_eq!(
        req(a, "POST", EXPORT, r#"{"project": "p"}"#, true, "")
            .await
            .1,
        "PYTHON"
    );
    *w.fake.export.lock().unwrap() = Some(ExportOutcome::Python);
    assert_eq!(
        req(a, "POST", EXPORT, r#"{"project": "p"}"#, true, "")
            .await
            .1,
        "PYTHON"
    );
    assert_eq!(calls(&w).iter().filter(|c| *c == "EXPORT").count(), 3);
}

#[tokio::test]
async fn pool_inner_first_then_runner_arm() {
    let w = world(true, false, true, true).await;
    let a = serve(&w).await;
    // ep-steward kancası `disable` için Python'a bırakır -> Rust koşucu kolu (sahte front) yanıtlar
    let (_h, body) = req(
        a,
        "POST",
        POOL,
        r#"{"steward": "rev", "action": "disable", "project": "p"}"#,
        true,
        "",
    )
    .await;
    assert_eq!(body, r#"{"ok": true}"#, "disable runner koluna düşmeli");
    assert!(calls(&w)
        .iter()
        .any(|c| c.starts_with("POST /api/steward/review/pool")));
    assert!(woke(&w).await);
    // `add`: ep-steward bu istekte Python'a bıraktı, front de üstlenmedi (`None`) -> Python
    let (_h, body) = req(
        a,
        "POST",
        POOL,
        r#"{"steward": "rev", "action": "add", "project": "yok_proje"}"#,
        true,
        "",
    )
    .await;
    assert_eq!(body, "PYTHON");
    assert!(!woke(&w).await);
}
