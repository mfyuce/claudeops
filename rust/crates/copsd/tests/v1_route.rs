//! C6c dilim 5 bağı: `/v1/chat/completions` + `/v1/models` (`copsd::v1_hook`) rota tablosunda. VARSAYILAN KAPALI (`front_v1_local` yok:
//! her şey Python'a; kapalıyken davranış aynı); açıkken Rust cevaplar (planlayıcının OpenAI zarflı hataları dahil: çalışan oturum
//! olmadığından `model not found` türü 404'ler); yetkisiz istek Python'a düşer (OpenAI 401 zarfı Python'da kalır), nesne olmayan
//! gövde / imzalı iletim / çok kullanıcı / `--dist` yok Python'a. Gerçek tmux turu `cops-ep-v1/tests/dry_run.rs`te.
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "v1-tok-NOT-REAL";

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

async fn world(active: bool, multi_user: bool, wired: bool) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.multi_user = multi_user;
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    // canlı `cops` soketi değil: süreç taraması gerçek `/proc`u okur, tmux'lu gerçek oturumlar `/v1/models`e girmesin
    ctx.tmux =
        cops_tmux::Tmux::with_socket(format!("cv1r-{}", std::process::id())).tmpdir(env.root());
    if active {
        std::fs::write(root.join(copsd::v1_hook::ACTIVATION_FILE), "on\n").unwrap();
    }
    let py = python().await;
    if wired {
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

async fn call(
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
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut out)).await;
    let i = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    (
        String::from_utf8_lossy(&out[..i]).to_lowercase(),
        String::from_utf8_lossy(&out[i + 4..]).into_owned(),
    )
}

const CHAT: &str = "/v1/chat/completions";
const MODELS: &str = "/v1/models";
const OK_BODY: &str = r#"{"model":"nope","messages":[{"role":"user","content":"hi"}]}"#;

#[tokio::test]
async fn off_without_file_or_wiring_everything_goes_to_python() {
    for (active, wired) in [(false, true), (true, false)] {
        let w = world(active, false, wired).await;
        let a = serve(&w).await;
        assert_eq!(call(a, "POST", CHAT, OK_BODY, true, "").await.1, "PYTHON");
        assert_eq!(call(a, "GET", MODELS, "", true, "").await.1, "PYTHON");
    }
    let w = world(true, true, true).await; // çok kullanıcı
    let a = serve(&w).await;
    assert_eq!(call(a, "POST", CHAT, OK_BODY, true, "").await.1, "PYTHON");
    assert_eq!(call(a, "GET", MODELS, "", true, "").await.1, "PYTHON");
}

#[tokio::test]
async fn on_answers_in_rust_with_openai_envelopes() {
    let w = world(true, false, true).await;
    let a = serve(&w).await;
    // çalışan oturum yok: boş liste
    let (h, b) = call(a, "GET", MODELS, "", true, "").await;
    assert!(h.contains(" 200"), "{h}");
    assert_eq!(b, r#"{"object": "list", "data": []}"#);
    // bilinmeyen model: planlayıcının OpenAI hata zarfı (404 türü), Python'a gitmez
    let (h, b) = call(a, "POST", CHAT, OK_BODY, true, "").await;
    assert_ne!(b, "PYTHON", "{h}");
    assert!(b.starts_with(r#"{"error": {"message""#), "{b}");
    assert!(h.contains(" 404") || h.contains(" 400"), "{h}");
    // geçersiz istek (messages yok): zarflı 400, Rust
    let (h, b) = call(a, "POST", CHAT, r#"{"model":"x"}"#, true, "").await;
    assert!(h.contains(" 400"), "{h} {b}");
    assert!(b.contains(r#""error""#), "{b}");
}

#[tokio::test]
async fn unauthorized_malformed_and_signed_requests_stay_with_python() {
    let w = world(true, false, true).await;
    let a = serve(&w).await;
    // kimliksiz: vekil KENDİ 401'ini üretmez, Python'un OpenAI zarflı 401'i için aktarılır
    assert_eq!(call(a, "POST", CHAT, OK_BODY, false, "").await.1, "PYTHON");
    assert_eq!(call(a, "GET", MODELS, "", false, "").await.1, "PYTHON");
    // nesne olmayan / bozuk gövde: Python `_v1_error` 400
    for body in ["[]", "null", "not json", "3"] {
        assert_eq!(
            call(a, "POST", CHAT, body, true, "").await.1,
            "PYTHON",
            "{body}"
        );
    }
    // imzalı iletim
    assert_eq!(
        call(a, "POST", CHAT, OK_BODY, true, "X-Cops-Fwd-Sig: x\r\n")
            .await
            .1,
        "PYTHON"
    );
    assert_eq!(
        call(a, "GET", MODELS, "", true, "X-Cops-Fwd-Sig: x\r\n")
            .await
            .1,
        "PYTHON"
    );
}

/// Aşırı büyük gövde (yalnız bildirilen uzunluk; gövde yollanmaz): Python `do_POST` gibi 400, vekilin 413'ü değil.
#[tokio::test]
async fn an_oversized_body_gets_pythons_400() {
    let w = world(true, false, true).await;
    let a = serve(&w).await;
    let mut s = TcpStream::connect(a).await.unwrap();
    let head = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 3000000\r\nConnection: close\r\n\r\n"
    );
    s.write_all(head.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut out)).await;
    let out = String::from_utf8_lossy(&out);
    assert!(out.starts_with("HTTP/1.1 400"), "{out}");
    assert!(
        out.contains(r#"{"error": {"message": "missing/invalid/oversized Content-Length""#),
        "{out}"
    );
}
