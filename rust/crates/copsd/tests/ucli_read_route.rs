//! C6c dilim 1: `/api/ucli/*` + `/api/io/*` okuma uçları (`copsd::ucli_hook`) rota tablosunda. VARSAYILAN KAPALI (`front_ucli_read`
//! yok: her şey Python'a, kapalıyken davranış aynı); açıkken Rust cevaplar; `host=` uzak, imzalı iletim, çok kullanıcı, `--dist`
//! yok ve yetkisiz istek Python'a/401'e. Planlayıcıların Python paritesi `cops-ep-ucli` testlerindedir (burada yalnız bağ).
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

async fn world(active: bool, multi_user: bool, wired: bool) -> World {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.multi_user = multi_user;
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    if active {
        std::fs::write(root.join(copsd::ucli_hook::ACTIVATION_FILE), "on\n").unwrap();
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

const ALL: [&str; 11] = [
    "/api/ucli/metrics",
    "/api/ucli/metrics/sessions",
    "/api/ucli/compare",
    "/api/ucli/service-models?service=x",
    "/api/ucli/approvals",
    "/api/ucli/checks",
    "/api/ucli/checks-mode?name=zz",
    "/api/ucli/instructions-check?cwd=/nonexistent",
    "/api/io/providers",
    "/api/io/sessions?provider=ucli&cwd=/nonexistent",
    "/api/io/history?provider=ucli&cwd=/nonexistent&session=a",
];

#[tokio::test]
async fn off_without_file_everything_goes_to_python() {
    // dosya yok (kapalıyken davranış aynı) ve dosya var ama `--dist` bağı yok: ikisi de Python
    for (active, wired) in [(false, true), (true, false)] {
        let w = world(active, false, wired).await;
        let a = serve(&w).await;
        for p in ALL {
            assert_eq!(get(a, p, true, "").await.1, "PYTHON", "{p}");
        }
    }
}

#[tokio::test]
async fn on_answers_reads_in_rust() {
    let w = world(true, false, true).await;
    let a = serve(&w).await;
    for p in ALL {
        let (h, b) = get(a, p, true, "").await;
        assert_ne!(b, "PYTHON", "{p} Rust'ta olmalı");
        assert!(h.starts_with("http/1.1 "), "{p}: {h}");
        assert!(b.starts_with('{'), "{p}: {b}");
    }
    let (h, b) = get(a, "/api/ucli/approvals", true, "").await;
    assert!(h.contains("200 ok"), "{h}");
    assert_eq!(b, r#"{"ok": true, "runs": []}"#);
    let (_, b) = get(a, "/api/io/providers", true, "").await;
    assert!(b.contains(r#""ok": true"#), "{b}");
}

#[tokio::test]
async fn remote_host_signed_forward_multi_user_and_unauthorized_stay_with_python() {
    let w = world(true, false, true).await;
    let a = serve(&w).await;
    // Python `web_hosts.proxy_get` yapan yollar: `host=` uzaksa Python
    for p in [
        "/api/ucli/checks?host=node_b",
        "/api/ucli/checks-mode?name=a&host=node_b",
        "/api/ucli/metrics?host=node_b",
        "/api/ucli/metrics/sessions?host=node_b",
        "/api/ucli/compare?host=node_b",
    ] {
        assert_eq!(get(a, p, true, "").await.1, "PYTHON", "{p}");
    }
    // `host=local` ve `host`u okumayan yol yerelde kalır
    assert_ne!(
        get(a, "/api/ucli/checks?host=local", true, "").await.1,
        "PYTHON"
    );
    assert_ne!(
        get(a, "/api/io/providers?host=node_b", true, "").await.1,
        "PYTHON"
    );
    // imzalı iletim Python'a
    assert_eq!(
        get(a, "/api/io/providers", true, "X-Cops-Fwd-Sig: x\r\n")
            .await
            .1,
        "PYTHON"
    );
    // kimliksiz: vekil 401 (kanca görmez)
    let (h, b) = get(a, "/api/io/providers", false, "").await;
    assert!(h.contains(" 401"), "{h}");
    assert_ne!(b, "PYTHON");
    // çok kullanıcı: kayıtlı değil
    let w = world(true, true, true).await;
    let a = serve(&w).await;
    assert_eq!(get(a, "/api/ucli/approvals", true, "").await.1, "PYTHON");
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

const WRITES: [&str; 3] = ["/api/ucli/ask", "/api/ucli/checks-mode", "/api/ucli/checks"];

#[tokio::test]
async fn post_off_without_file_goes_to_python() {
    for (active, wired) in [(false, true), (true, false)] {
        let w = world(active, false, wired).await;
        let a = serve(&w).await;
        for p in WRITES {
            assert_eq!(
                post(a, p, r#"{"name":"zz"}"#, true, "").await.1,
                "PYTHON",
                "{p}"
            );
        }
    }
}

#[tokio::test]
async fn post_on_answers_in_rust_and_defers_what_python_must_decide() {
    let w = world(true, false, true).await;
    let a = serve(&w).await;
    // bekleyen soru yok: `{ok, question: null}` (Python `ucli_ask.pending`)
    let (h, b) = post(a, "/api/ucli/ask", r#"{"name":"zz"}"#, true, "").await;
    assert!(h.contains(" 200"), "{h}");
    assert_eq!(b, r#"{"ok": true, "question": null}"#);
    // kayıtsız oturum: 409 (Python `oturum kontrollerle açılmadı`)
    let (h, b) = post(
        a,
        "/api/ucli/checks-mode",
        r#"{"name":"zz","mode":"x"}"#,
        true,
        "",
    )
    .await;
    assert!(h.contains(" 409"), "{h} {b}");
    assert!(b.contains(r#""ok": false"#), "{b}");
    // uzak host (gövdede): Python proxy'ler; yerel `host` Rust'ta
    for p in ["/api/ucli/checks", "/api/ucli/checks-mode"] {
        assert_eq!(
            post(a, p, r#"{"name":"zz","host":"node_b"}"#, true, "")
                .await
                .1,
            "PYTHON",
            "{p}"
        );
        assert_eq!(
            post(a, p, r#"{"name":"zz","host":123}"#, true, "").await.1,
            "PYTHON",
            "{p}"
        );
    }
    assert_ne!(
        post(
            a,
            "/api/ucli/checks-mode",
            r#"{"name":"zz","host":"local"}"#,
            true,
            ""
        )
        .await
        .1,
        "PYTHON"
    );
    // nesne olmayan / bozuk gövde: Python 400 verir
    for body in ["[]", "not json", "null"] {
        assert_eq!(
            post(a, "/api/ucli/ask", body, true, "").await.1,
            "PYTHON",
            "{body}"
        );
    }
    // imzalı iletim Python'a; kimliksiz 401
    assert_eq!(
        post(
            a,
            "/api/ucli/ask",
            r#"{"name":"zz"}"#,
            true,
            "X-Cops-Fwd-Sig: x\r\n"
        )
        .await
        .1,
        "PYTHON"
    );
    assert!(post(a, "/api/ucli/ask", r#"{"name":"zz"}"#, false, "")
        .await
        .0
        .contains(" 401"));
    // henüz bağlanmayan yazanlar Python'da
    assert_eq!(
        post(a, "/api/ucli/approvals", "{}", true, "").await.1,
        "PYTHON"
    );
    assert_eq!(post(a, "/api/io/ask", "{}", true, "").await.1, "PYTHON");
    // çok kullanıcı: kayıtlı değil
    let w = world(true, true, true).await;
    let a = serve(&w).await;
    assert_eq!(
        post(a, "/api/ucli/ask", r#"{"name":"zz"}"#, true, "")
            .await
            .1,
        "PYTHON"
    );
}

fn approvals_on(w: &World) {
    std::fs::write(
        w.ctx
            .state_dir
            .join(copsd::ucli_hook::APPROVALS_ACTIVATION_FILE),
        "on\n",
    )
    .unwrap();
}

#[tokio::test]
async fn approvals_post_is_off_by_default_and_independent_of_the_read_key() {
    // okuma anahtarı AÇIK, approvals anahtarı yok: approvals Python'da
    let w = world(true, false, true).await;
    let a = serve(&w).await;
    assert_eq!(
        post(a, "/api/ucli/approvals", "{}", true, "").await.1,
        "PYTHON"
    );
    // hiç anahtar yok
    let w = world(false, false, true).await;
    let a = serve(&w).await;
    assert_eq!(
        post(a, "/api/ucli/approvals", "{}", true, "").await.1,
        "PYTHON"
    );
    // approvals anahtarı tek başına: okuma ve ask Python'da
    let w = world(false, false, true).await;
    approvals_on(&w);
    let a = serve(&w).await;
    assert_eq!(
        post(a, "/api/ucli/ask", r#"{"name":"zz"}"#, true, "")
            .await
            .1,
        "PYTHON"
    );
    assert_eq!(get(a, "/api/io/providers", true, "").await.1, "PYTHON");
}

#[tokio::test]
async fn approvals_post_answers_in_rust_when_on() {
    let w = world(false, false, true).await;
    approvals_on(&w);
    let a = serve(&w).await;
    // kayıt yok: 409 (Python `run is not suspended`), sürdürme BAŞLAMAZ
    let (h, b) = post(
        a,
        "/api/ucli/approvals",
        r#"{"run_key":"nope","id":"x","decision":"approve"}"#,
        true,
        "",
    )
    .await;
    assert!(h.contains(" 409"), "{h} {b}");
    assert_eq!(b, r#"{"ok": false, "error": "run is not suspended"}"#);
    // nesne olmayan gövde Python'a; imzalı iletim Python'a; kimliksiz 401
    assert_eq!(
        post(a, "/api/ucli/approvals", "[]", true, "").await.1,
        "PYTHON"
    );
    assert_eq!(
        post(
            a,
            "/api/ucli/approvals",
            "{}",
            true,
            "X-Cops-Fwd-Sig: x\r\n"
        )
        .await
        .1,
        "PYTHON"
    );
    assert!(post(a, "/api/ucli/approvals", "{}", false, "")
        .await
        .0
        .contains(" 401"));
    // sürdürme sahipliği tutuluyor: aynı durum dizininde ikinci kayıt (başka süreç taklidi) Python'da kalır
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &w.ctx);
    let px = Proxy::new(w.py).with_route_table(t, cops_auth::Token::new(TOKEN));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a2 = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    assert_eq!(
        post(a2, "/api/ucli/approvals", "{}", true, "").await.1,
        "PYTHON"
    );
    // çok kullanıcı: kayıtlı değil
    let w = world(false, true, true).await;
    approvals_on(&w);
    let a = serve(&w).await;
    assert_eq!(
        post(a, "/api/ucli/approvals", "{}", true, "").await.1,
        "PYTHON"
    );
}

fn ask_on(w: &World) {
    std::fs::write(
        w.ctx.state_dir.join(copsd::ucli_hook::ASK_ACTIVATION_FILE),
        "on\n",
    )
    .unwrap();
}

#[tokio::test]
async fn io_ask_is_off_by_default_and_has_its_own_key() {
    // başka iki anahtar açık, `front_ucli_ask` yok: Python
    let w = world(true, false, true).await;
    approvals_on(&w);
    let a = serve(&w).await;
    assert_eq!(post(a, "/api/io/ask", "{}", true, "").await.1, "PYTHON");
    // yalnız ask anahtarı: okuma ve ask/approvals Python'da
    let w = world(false, false, true).await;
    ask_on(&w);
    let a = serve(&w).await;
    assert_eq!(get(a, "/api/io/providers", true, "").await.1, "PYTHON");
    assert_eq!(
        post(a, "/api/ucli/approvals", "{}", true, "").await.1,
        "PYTHON"
    );
    // çok kullanıcı ve `--dist` yok: Python
    let w = world(false, true, true).await;
    ask_on(&w);
    let a = serve(&w).await;
    assert_eq!(post(a, "/api/io/ask", "{}", true, "").await.1, "PYTHON");
    let w = world(false, false, false).await;
    ask_on(&w);
    let a = serve(&w).await;
    assert_eq!(post(a, "/api/io/ask", "{}", true, "").await.1, "PYTHON");
}

#[tokio::test]
async fn io_ask_validates_in_rust_without_running_anything_and_never_echoes_the_key() {
    let w = world(false, false, true).await;
    ask_on(&w);
    let a = serve(&w).await;
    // bilinmeyen provider / geçersiz dizin / boş prompt: alt süreç AÇILMAZ, 200 + ok:false (Python `_io_ask`)
    let (h, b) = post(
        a,
        "/api/io/ask",
        r#"{"provider":"nope","cwd":"/tmp","prompt":"x"}"#,
        true,
        "",
    )
    .await;
    assert!(h.contains(" 200"), "{h}");
    assert!(
        b.contains(r#""ok": false"#) && b.contains("bilinmeyen provider"),
        "{b}"
    );
    let dir = w._env.root().to_string_lossy().into_owned();
    let (_, b) = post(
        a,
        "/api/io/ask",
        &format!(r#"{{"provider":"ucli","cwd":"{dir}","prompt":"  ","fields":{{"api_key":"sk-SECRET-123"}}}}"#),
        true,
        "",
    )
    .await;
    assert!(b.contains(r"prompt bo\u015f olamaz"), "{b}");
    assert!(!b.contains("sk-SECRET-123"), "{b}");
    let (_, b) = post(
        a,
        "/api/io/ask",
        r#"{"provider":"ucli","cwd":"/yok/yok","prompt":"x","fields":{"api_key":"sk-SECRET-123"}}"#,
        true,
        "",
    )
    .await;
    assert!(
        b.contains(r"ge\u00e7ersiz dizin") && !b.contains("sk-SECRET-123"),
        "{b}"
    );
    // nesne olmayan gövde / imzalı iletim Python'a; kimliksiz 401
    assert_eq!(post(a, "/api/io/ask", "[]", true, "").await.1, "PYTHON");
    assert_eq!(
        post(a, "/api/io/ask", "{}", true, "X-Cops-Fwd-Sig: x\r\n")
            .await
            .1,
        "PYTHON"
    );
    assert!(post(a, "/api/io/ask", "{}", false, "")
        .await
        .0
        .contains(" 401"));
}

/// Aşırı büyük gövde (yalnız bildirilen uzunluk; gövde yollanmaz): Python `do_POST` gibi 400, vekilin 413'ü değil.
#[tokio::test]
async fn an_oversized_body_gets_pythons_400() {
    let w = world(true, false, true).await;
    let a = serve(&w).await;
    let mut s = TcpStream::connect(a).await.unwrap();
    let head = format!(
        "POST /api/ucli/checks HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 3000000\r\nConnection: close\r\n\r\n"
    );
    s.write_all(head.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut out)).await;
    let out = String::from_utf8_lossy(&out);
    assert!(out.starts_with("HTTP/1.1 400"), "{out}");
    assert!(out.contains(r#"{"ok": false, "error": "ge"#), "{out}");
}
