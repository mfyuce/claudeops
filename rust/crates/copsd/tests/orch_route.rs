//! C6c dilim 6: `/api/orch/*` (`copsd::orch_hook`) rota tablosunda. VARSAYILAN KAPALI (`front_orch` yok ya da gölge yoklayıcı yok:
//! her şey Python'a); açıkken Rust cevaplar; JSON nesnesi olmayan gövde, imzalı iletim, çok kullanıcı ve yetkisiz istek
//! Python'a/401'e. Koşu başlatan yol YOK (gerçek süreç taraması/tmux gerekir; `cops-ep-orch` kuru koşusunda): yalnız erken redler.
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "c6c-tok-NOT-REAL";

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
    _env: cops_state::TestEnv,
    ctx: RouteCtx,
    py: SocketAddr,
}

async fn world(active: bool, shadow: bool, multi_user: bool) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.multi_user = multi_user;
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    if active {
        std::fs::write(root.join(copsd::orch_hook::ACTIVATION_FILE), "on\n").unwrap();
    }
    if shadow {
        std::fs::write(root.join(cops_ep_hosts::shadow::SHADOW_FILE), "on\n").unwrap();
    }
    if shadow {
        std::fs::write(root.join(cops_ep_status::ACTIVATION_FILE), "on\n").unwrap();
    }
    let py = python().await;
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
    World { _env: env, ctx, py }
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

async fn get(addr: SocketAddr, path: &str, auth: bool, extra: &str) -> (String, String) {
    let a = if auth {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: x\r\n{a}{extra}Connection: close\r\n\r\n").as_bytes(),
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

async fn post(
    addr: SocketAddr,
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
            "POST {path} HTTP/1.1\r\nHost: x\r\n{a}{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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

const GETS: [&str; 2] = ["/api/orch/runs", "/api/orch/run?id=nope"];
const POSTS: [&str; 4] = [
    "/api/orch/start",
    "/api/orch/cancel",
    "/api/orch/draft",
    "/api/orch/result",
];

#[tokio::test(flavor = "multi_thread")]
async fn off_without_file_or_shadow_everything_goes_to_python() {
    for (active, shadow) in [(false, true), (true, false)] {
        let w = world(active, shadow, false).await;
        let a = serve(&w).await;
        for p in GETS {
            assert_eq!(get(a, p, true, "").await.1, "PYTHON", "{p}");
        }
        for p in POSTS {
            assert_eq!(post(a, p, "{}", true, "").await.1, "PYTHON", "{p}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_answers_in_rust() {
    let w = world(true, true, false).await;
    let a = serve(&w).await;
    let (h, b) = get(a, "/api/orch/runs", true, "").await;
    assert!(h.contains("200 ok"), "{h}");
    assert_eq!(b, r#"{"ok": true, "runs": []}"#);
    let (_, b) = get(a, "/api/orch/run?id=nope", true, "").await;
    assert_eq!(b, r#"{"ok": false, "error": "no such run"}"#);
    // boş görev: süreç taramasından ÖNCE red
    let (_, b) = post(a, "/api/orch/start", r#"{"participants":[{}]}"#, true, "").await;
    assert_eq!(b, r#"{"ok": false, "error": "task is required"}"#);
    let (_, b) = post(a, "/api/orch/cancel", r#"{"run_id":"nope"}"#, true, "").await;
    assert!(b.contains(r#""ok": false"#), "{b}");
    for p in ["/api/orch/draft", "/api/orch/result"] {
        let (_, b) = post(a, p, "{}", true, "").await;
        assert!(b.starts_with('{'), "{p}: {b}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_body_signed_forward_multi_user_and_unauthorized_stay_with_python() {
    let w = world(true, true, false).await;
    let a = serve(&w).await;
    for body in ["[1]", "not json"] {
        for p in POSTS {
            assert_eq!(post(a, p, body, true, "").await.1, "PYTHON", "{p} {body}");
        }
    }
    let sig = "X-Cops-Fwd-Sig: x\r\n";
    assert_eq!(get(a, "/api/orch/runs", true, sig).await.1, "PYTHON");
    assert_eq!(
        post(a, "/api/orch/start", "{}", true, sig).await.1,
        "PYTHON"
    );
    let (h, b) = get(a, "/api/orch/runs", false, "").await;
    assert!(h.contains(" 401"), "{h}");
    assert_ne!(b, "PYTHON");
    let w = world(true, true, true).await;
    let a = serve(&w).await;
    assert_eq!(get(a, "/api/orch/runs", true, "").await.1, "PYTHON");
}

#[tokio::test(flavor = "multi_thread")]
async fn boot_recovery_closes_only_runs_started_by_copsd() {
    // anahtar kapalı, gölge yok ya da çok kullanıcı da olsa: işaretli koşuyu Python kapatmaz
    for (active, shadow, multi_user) in [
        (true, true, false),
        (false, true, false),
        (true, false, false),
        (false, false, true),
    ] {
        let w = world(active, shadow, multi_user).await;
        let runs = w.ctx.state_dir.join("orchestration/runs");
        std::fs::create_dir_all(runs.join("r1")).unwrap();
        for id in ["r1", "r2"] {
            let doc = format!(r#"{{"id": "{id}", "status": "working", "results": []}}"#);
            std::fs::write(runs.join(format!("{id}.json")), doc).unwrap();
        }
        std::fs::write(runs.join("r1").join(cops_ep_orch::recover::OWNER_FILE), "").unwrap();
        copsd::orch_hook::recover_at_boot(&w.ctx);
        let text = |id: &str| std::fs::read_to_string(runs.join(format!("{id}.json"))).unwrap();
        let r1 = text("r1");
        assert!(r1.contains("interrupted by restart"), "{r1}");
        assert!(!r1.contains(r#""working""#), "{r1}");
        assert!(text("r2").contains(r#""working""#), "Python'un koşusu");
    }
}

/// Python'da süren koşunun iptali/sonucu orada karşılık bulur; copsd'nin ya da bitmiş koşununki Rust'ta kalır.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_and_result_of_a_python_run_go_to_python() {
    let w = world(true, true, false).await;
    let runs = w.ctx.state_dir.join("orchestration/runs");
    std::fs::create_dir_all(runs.join("ours")).unwrap();
    for (id, status) in [("py", "working"), ("ours", "working"), ("old", "done")] {
        let doc = format!(r#"{{"id": "{id}", "status": "{status}", "results": []}}"#);
        std::fs::write(runs.join(format!("{id}.json")), doc).unwrap();
    }
    let marker = runs.join("ours").join(cops_ep_orch::recover::OWNER_FILE);
    std::fs::write(marker, "").unwrap();
    let a = serve(&w).await;
    for p in ["/api/orch/cancel", "/api/orch/result"] {
        for (id, python) in [("py", true), ("ours", false), ("old", false)] {
            let body = format!(r#"{{"run_id": "{id}", "name": "a", "verdict": "v"}}"#);
            let (_, b) = post(a, p, &body, true, "").await;
            assert_eq!(b == "PYTHON", python, "{p} {id}: {b}");
        }
    }
}
