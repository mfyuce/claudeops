//! C1 (dalga 3): `GET /` (panel index.html) yerel dalı. Yetkili istek dist/index.html'i Python ile aynı başlıklarla alır;
//! yetkisiz istek, index yok/okunamaz, çok kullanıcı ve `=/` force_proxy girdisi Python'a gider (Python'un 401 sayfası vb.).
use cops_proxy::force::ForceProxy;
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "c1-tok-NOT-REAL";
const INDEX: &str = "<!doctype html><html><head><title>ç</title></head><body>panel</body></html>\n";

async fn python() -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut tmp = [0u8; 4096];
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

async fn world(index: Option<&[u8]>) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    let dist = env.root().join("repo/py/webui/dist");
    std::fs::create_dir_all(dist.join("assets")).unwrap();
    if let Some(b) = index {
        std::fs::write(dist.join("index.html"), b).unwrap();
    }
    let token_file = root.join("web.token");
    std::fs::write(&token_file, TOKEN).unwrap();
    std::fs::set_permissions(
        &token_file,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    let py = python().await;
    ctx.status = Some(copsd::routes::StatusWiring {
        upstream: py,
        front: Arc::new(cops_proxy::front::FrontSecret::fixed(Some("s"))),
        token_file,
        dist,
        env: cops_providers::real::Env::fixed([("PATH", root.to_string_lossy())]),
    });
    World { env, ctx, py }
}

fn table(ctx: &RouteCtx) -> RouteTable {
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, ctx);
    t
}

async fn serve(w: &World, force: Option<Arc<ForceProxy>>) -> SocketAddr {
    let mut px = Proxy::new(w.py).with_route_table(table(&w.ctx), cops_auth::Token::new(TOKEN));
    if let Some(f) = force {
        px = px.with_force_proxy(f);
    }
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    addr
}

/// (başlıklar küçük harf, gövde baytları)
async fn get(addr: SocketAddr, path: &str, extra: &str) -> (String, Vec<u8>) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: x\r\nX-Cops-Parity: 1\r\n{extra}Connection: close\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    let i = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    (
        String::from_utf8_lossy(&out[..i]).to_lowercase(),
        out[i + 4..].to_vec(),
    )
}

fn bearer() -> String {
    format!("Authorization: Bearer {TOKEN}\r\n")
}

#[tokio::test]
async fn authorized_root_serves_index_with_python_headers() {
    let w = world(Some(INDEX.as_bytes())).await;
    let a = serve(&w, None).await;
    for (path, extra) in [
        ("/", bearer()),
        (&format!("/?token={TOKEN}"), String::new()),
    ] {
        let (head, body) = get(a, path, &extra).await;
        assert!(head.starts_with("http/1.1 200"), "{head}");
        assert!(head.contains("x-cops-served: local"), "{head}");
        assert_eq!(body, INDEX.as_bytes());
        assert!(
            head.contains("content-type: text/html; charset=utf-8"),
            "{head}"
        );
        assert!(head.contains("cache-control: no-cache"), "{head}");
        assert!(
            head.contains(&format!("content-length: {}", INDEX.len())),
            "{head}"
        );
        for h in [
            "x-content-type-options: nosniff",
            "referrer-policy: no-referrer",
            "x-frame-options: deny",
            "content-security-policy: default-src 'self'",
        ] {
            assert!(head.contains(h), "{h}: {head}");
        }
    }
}

#[tokio::test]
async fn everything_else_goes_to_python() {
    let w = world(Some(INDEX.as_bytes())).await;
    let a = serve(&w, None).await;
    // yetkisiz: Python'un 401 sayfası (JSON 401 DEĞİL)
    for extra in [
        String::new(),
        "Authorization: Bearer yanlis\r\n".to_string(),
    ] {
        let (head, body) = get(a, "/", &extra).await;
        assert!(head.contains("x-cops-served: python"), "{head}");
        assert_eq!(body, b"PYTHON");
    }
    // kök başka yolları yutmaz
    for p in ["/q/abc", "/readfile/x", "/index.html", "/x"] {
        let (head, body) = get(a, p, &bearer()).await;
        assert!(head.contains("x-cops-served: python"), "{p}: {head}");
        assert_eq!(body, b"PYTHON", "{p}");
    }
}

#[tokio::test]
async fn missing_or_unreadable_index_goes_to_python() {
    let w = world(None).await;
    let (head, body) = get(serve(&w, None).await, "/", &bearer()).await;
    assert!(
        head.contains("x-cops-served: python") && body == b"PYTHON",
        "{head}"
    );
    // dizin: dosya değil
    let w = world(None).await;
    let dist = w.ctx.status.as_ref().unwrap().dist.clone();
    std::fs::create_dir(dist.join("index.html")).unwrap();
    let (head, _) = get(serve(&w, None).await, "/", &bearer()).await;
    assert!(head.contains("x-cops-served: python"), "{head}");
}

#[tokio::test]
async fn index_symlink_escaping_dist_goes_to_python() {
    let w = world(None).await;
    let dist = w.ctx.status.as_ref().unwrap().dist.clone();
    let outside = w.env.root().join("outside.html");
    std::fs::write(&outside, "SIR").unwrap();
    std::os::unix::fs::symlink(&outside, dist.join("index.html")).unwrap();
    let (head, body) = get(serve(&w, None).await, "/", &bearer()).await;
    assert!(
        head.contains("x-cops-served: python") && body == b"PYTHON",
        "{head}"
    );
}

#[tokio::test]
async fn index_is_read_fresh_each_request() {
    let w = world(Some(INDEX.as_bytes())).await;
    let a = serve(&w, None).await;
    let dist = w.ctx.status.as_ref().unwrap().dist.clone();
    std::fs::write(dist.join("index.html"), "YENI").unwrap();
    assert_eq!(get(a, "/", &bearer()).await.1, b"YENI");
}

#[tokio::test]
async fn multi_user_does_not_register_root() {
    let mut w = world(Some(INDEX.as_bytes())).await;
    w.ctx.multi_user = true;
    assert!(!table(&w.ctx).routes().any(|(_, p)| p == "/"));
}

#[tokio::test]
async fn force_proxy_exact_root_rolls_back() {
    let w = world(Some(INDEX.as_bytes())).await;
    let list = w.env.root().join("front_force_proxy");
    std::fs::write(&list, "=/\n").unwrap();
    let f = Arc::new(ForceProxy::load(&list));
    let a = serve(&w, Some(f.clone())).await;
    let (head, body) = get(a, "/", &bearer()).await;
    assert!(
        head.contains("x-cops-served: python") && body == b"PYTHON",
        "{head}"
    );
    std::fs::remove_file(&list).unwrap();
    f.reload().unwrap();
    assert_eq!(get(a, "/", &bearer()).await.1, INDEX.as_bytes());
}
