//! C8c canlı bağ: `engine=rust` kimliğin `/api/steward/*` istekleri sahte bir `cops-stewardd`ye gider; anahtar dosyası yoksa,
//! kimlik Python motorundaysa, uzak `host`ta, stewardd "pass" derse ya da ayakta değilse Python'a.
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "c8-tok-NOT-REAL";
const SECRET: &str = "c8-secret-NOT-REAL";

/// İsteği (başlıklar + gövde) sonuna kadar okur.
async fn read_request(c: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = c.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        let text = String::from_utf8_lossy(&buf).into_owned();
        let Some(i) = text.find("\r\n\r\n") else {
            continue;
        };
        let len = text[..i]
            .to_ascii_lowercase()
            .lines()
            .find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok())
            .unwrap_or(0usize);
        if buf.len() >= i + 4 + len {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// `gizlisiz` içeren yol 401 alır (gizli uyuşmazlığı). `reply` boşsa istek okunup bağlantı yanıtsız kapatılır. `pass` içeren yol "Python'a" işareti alır.
async fn fake(reply: &'static str) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            let log = log.clone();
            tokio::spawn(async move {
                let req = read_request(&mut c).await;
                let line = req.lines().next().unwrap_or("").to_string();
                let (pass, denied) = (line.contains("pass"), line.contains("gizlisiz"));
                log.lock().unwrap().push(req);
                if reply.is_empty() {
                    return;
                }
                let (code, mark) = if pass {
                    ("404 Not Found", "x-cops-stewardd: pass\r\n")
                } else if denied {
                    ("401 Unauthorized", "")
                } else {
                    ("200 OK", "")
                };
                let _ = c
                    .write_all(
                        format!(
                            "HTTP/1.1 {code}\r\n{mark}Content-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                            reply.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    (addr, seen)
}

struct World {
    _env: cops_state::TestEnv,
    front: SocketAddr,
    engine: Arc<Mutex<Vec<String>>>,
}

/// `engine`: `None` = anahtar dosyası yok; `Some(None)` = dosya var ama stewardd ayakta değil.
async fn world(engine: Option<Option<&'static str>>) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    std::fs::write(
        root.join("settings.json"),
        r#"{"stewards": {"iso": {"engine": "rust"}, "eski": {}}}"#,
    )
    .unwrap();
    let mut seen = Arc::new(Mutex::new(Vec::new()));
    if let Some(reply) = engine {
        let addr = match reply {
            Some(r) => {
                let (a, s) = fake(r).await;
                seen = s;
                a
            }
            // Bağlanıp hemen bırakılan port: kimse dinlemiyor.
            None => TcpListener::bind("127.0.0.1:0")
                .await
                .unwrap()
                .local_addr()
                .unwrap(),
        };
        let secret = env.root().join("secret");
        std::fs::write(&secret, format!("{SECRET}\n")).unwrap();
        std::fs::set_permissions(
            &secret,
            std::os::unix::fs::PermissionsExt::from_mode(0o600),
        )
        .unwrap();
        std::fs::write(
            root.join(cops_proxy::engine_route::ACTIVATION_FILE),
            format!("{addr}\n{}\n", secret.display()),
        )
        .unwrap();
    }
    let (py, _) = fake("PYTHON").await;
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &ctx);
    let px = Proxy::new(py).with_route_table(t, cops_auth::Token::new(TOKEN));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let front = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    World {
        _env: env,
        front,
        engine: seen,
    }
}

/// (durum satırı, gövde)
async fn call(w: &World, method: &str, target: &str, body: &str, auth: bool) -> (String, String) {
    let a = if auth {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    let mut s = TcpStream::connect(w.front).await.unwrap();
    s.write_all(
        format!(
            "{method} {target} HTTP/1.1\r\nHost: x\r\n{a}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    (
        head.lines().next().unwrap_or("").to_string(),
        body.to_string(),
    )
}

fn hits(w: &World) -> usize {
    w.engine.lock().unwrap().len()
}

#[tokio::test]
async fn off_by_default_goes_to_python() {
    let w = world(None).await;
    let (_, body) = call(&w, "GET", "/api/steward/state?steward=iso", "", true).await;
    assert_eq!(body, "PYTHON");
    let (_, body) = call(
        &w,
        "POST",
        "/api/steward/answer",
        r#"{"steward":"iso"}"#,
        true,
    )
    .await;
    assert_eq!(body, "PYTHON");
}

#[tokio::test]
async fn rust_identity_goes_to_engine_without_token() {
    let w = world(Some(Some("ENGINE"))).await;
    let target = format!("/api/steward/state?steward=iso&token={TOKEN}");
    let (_, body) = call(&w, "GET", &target, "", true).await;
    assert_eq!(body, "ENGINE");
    let sent = r#"{"steward":"iso","id":"q1"}"#;
    let (_, body) = call(&w, "POST", "/api/steward/answer", sent, true).await;
    assert_eq!(body, "ENGINE");
    // bu uçta `host` projenin makinesidir, yönlendirme değil
    let project = r#"{"steward":"iso","name":"p","host":"node_b"}"#;
    let (_, body) = call(&w, "POST", "/api/steward/project", project, true).await;
    assert_eq!(body, "ENGINE");
    let seen = w.engine.lock().unwrap().clone();
    assert!(
        seen[0].starts_with("GET /api/steward/state?steward=iso HTTP/1.1"),
        "{}",
        seen[0]
    );
    assert!(
        seen[0].contains(&format!("x-cops-front-secret: {SECRET}")),
        "{}",
        seen[0]
    );
    assert!(!seen.iter().any(|r| r.contains(TOKEN)), "{seen:?}");
    assert!(seen[1].ends_with(sent), "{}", seen[1]);
}

#[tokio::test]
async fn python_identity_remote_host_and_machine_wide_stay_python() {
    let w = world(Some(Some("ENGINE"))).await;
    for t in [
        "/api/steward/state?steward=eski",
        "/api/steward/state",
        "/api/steward/state?steward=iso&host=uzak",
        "/api/steward/services?steward=iso",
    ] {
        let (_, body) = call(&w, "GET", t, "", true).await;
        assert_ne!(body, "ENGINE", "{t}");
    }
    for b in [
        r#"{"steward":"eski"}"#,
        "{}",
        r#"{"steward":"iso","host":"uzak"}"#,
        "{bozuk",
    ] {
        let (_, body) = call(&w, "POST", "/api/steward/answer", b, true).await;
        assert_eq!(body, "PYTHON", "{b}");
    }
    assert_eq!(hits(&w), 0);
}

/// R1-15: kimliksiz motor durumu, `default` Python'dayken de (iso Rust'ta) stewardd'den gelir.
#[tokio::test]
async fn engine_status_without_steward_goes_to_engine() {
    let w = world(Some(Some("ENGINE"))).await;
    for t in [
        "/api/steward/engine/status",
        "/api/steward/engine/status?steward=eski",
    ] {
        let (_, body) = call(&w, "GET", t, "", true).await;
        assert_eq!(body, "ENGINE", "{t}");
    }
}

#[tokio::test]
async fn unauthorized_never_reaches_engine() {
    let w = world(Some(Some("ENGINE"))).await;
    let (status, _) = call(&w, "GET", "/api/steward/state?steward=iso", "", false).await;
    assert!(status.contains("401"), "{status}");
    let (status, _) = call(
        &w,
        "POST",
        "/api/steward/answer",
        r#"{"steward":"iso"}"#,
        false,
    )
    .await;
    assert!(status.contains("401"), "{status}");
    assert_eq!(hits(&w), 0);
}

#[tokio::test]
async fn pass_mark_and_dead_engine_fall_back_to_python() {
    let w = world(Some(Some("ENGINE"))).await;
    let (_, body) = call(&w, "GET", "/api/steward/pass?steward=iso", "", true).await;
    assert_eq!(body, "PYTHON");
    let (_, body) = call(
        &w,
        "POST",
        "/api/steward/pass",
        r#"{"steward":"iso"}"#,
        true,
    )
    .await;
    assert_eq!(body, "PYTHON");
    assert_eq!(hits(&w), 2);

    let w = world(Some(None)).await;
    let (_, body) = call(&w, "GET", "/api/steward/state?steward=iso", "", true).await;
    assert_eq!(body, "PYTHON");
    let (_, body) = call(
        &w,
        "POST",
        "/api/steward/answer",
        r#"{"steward":"iso"}"#,
        true,
    )
    .await;
    assert_eq!(body, "PYTHON");
}

/// R1-10: stewardd'nin 401'i tarayıcıya taşınmaz (panel "token yanlış" derdi): GET Python'a, POST 502.
#[tokio::test]
async fn secret_mismatch_is_not_shown_as_a_panel_token_error() {
    let w = world(Some(Some("ENGINE"))).await;
    let (_, body) = call(&w, "GET", "/api/steward/gizlisiz?steward=iso", "", true).await;
    assert_eq!(body, "PYTHON");
    let (status, _) = call(
        &w,
        "POST",
        "/api/steward/gizlisiz",
        r#"{"steward":"iso"}"#,
        true,
    )
    .await;
    assert!(status.contains("502"), "{status}");
    assert_eq!(hits(&w), 2);
}

#[tokio::test]
async fn post_dropped_by_engine_is_503_not_replayed() {
    let w = world(Some(Some(""))).await;
    let (status, _) = call(
        &w,
        "POST",
        "/api/steward/answer",
        r#"{"steward":"iso"}"#,
        true,
    )
    .await;
    assert!(status.contains("503"), "{status}");
    assert_eq!(hits(&w), 1);
}

/// Telefondan cevap (`POST /q/<id>`): Rust kimliğininki panel token'ı OLMADAN stewardd'ye; yetkiyi sorunun anahtarı verir.
#[tokio::test]
async fn phone_answer_of_a_rust_identity_goes_to_engine() {
    let w = world(Some(Some("ENGINE"))).await;
    let (_, body) = call(&w, "POST", "/q/q1?k=a&s=iso", "answer=evet", false).await;
    assert_eq!(body, "ENGINE");
    let seen = w.engine.lock().unwrap()[0].clone();
    assert!(seen.starts_with("POST /q/q1?k=a&s=iso HTTP/1.1"), "{seen}");
    assert!(seen.ends_with("answer=evet"), "{seen}");
    // Python kimliği, `default` (burada Python'da) ve sayfanın kendisi Python'da
    for t in ["/q/q1?k=a&s=eski", "/q/q1?k=a"] {
        let (_, body) = call(&w, "POST", t, "answer=evet", false).await;
        assert_eq!(body, "PYTHON", "{t}");
    }
    let (_, body) = call(&w, "GET", "/q/q1?k=a&s=iso", "", false).await;
    assert_eq!(body, "PYTHON");
    assert_eq!(hits(&w), 1);
}

/// Cevap yazılamadıysa sayfa bunu söyler; istek yinelenmez.
#[tokio::test]
async fn unsaved_phone_answer_is_said_so() {
    let w = world(Some(Some("ENGINE"))).await;
    let (status, body) = call(&w, "POST", "/q/pass?k=a&s=iso", "answer=x", false).await;
    assert!(
        status.contains("503") && body.contains("NOT saved"),
        "{body}"
    );
    let w = world(Some(None)).await;
    let (status, body) = call(&w, "POST", "/q/q1?k=a&s=iso", "answer=x", false).await;
    assert!(
        status.contains("503") && body.contains("NOT saved"),
        "{body}"
    );
    let w = world(Some(Some(""))).await;
    let (status, body) = call(&w, "POST", "/q/q1?k=a&s=iso", "answer=x", false).await;
    assert!(
        status.contains("503") && body.contains("Could not confirm"),
        "{body}"
    );
    assert_eq!(hits(&w), 1);
}
