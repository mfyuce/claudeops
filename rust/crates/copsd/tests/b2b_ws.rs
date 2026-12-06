//! B2b (`docs/rs-ep-term.md` "B2b"): copsd ikilisinde `/ws/term` + `POST /api/ws-ticket` yerel; `front_force_proxy` önekleri
//! `/ws/term` ve `/api/ws-ticket` + SIGHUP ile uç bazında Python'a döner ve geri gelir (restart yok), `/api/front/stats` iki
//! yönü sayar. Kayıt kuralı: yerel uç yetki kancası takılıyken (çok kullanıcı) ikisi de KAYDEDİLMEZ (tek sahip Python).
//! Her şey geçici dizinde, boş portlarda, kapalı upstream'le; tmux soketi var olmayan özel soket (canlı `cops`a dokunulmaz).
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{spawn_listening, CLOSED_PORT};

const TOKEN: &str = "b2b-tok-NOT-REAL";
const HANDSHAKE: &str =
    "Connection: Upgrade, close\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
                         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";

struct TmpDir(PathBuf);

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// İstek; WS el sıkışmasında 101 ise ilk çerçeve gelene dek okunur ve bağlantı bırakılır.
fn req(port: u16, method: &str, path: &str, extra: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let conn = if extra.contains("Upgrade: websocket") {
        ""
    } else {
        "Connection: close\r\n"
    };
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: x\r\nX-Cops-Parity: 1\r\n{extra}{conn}Content-Length: 0\r\n\r\n"
    )
    .unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        match s.read(&mut tmp) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
        if buf.starts_with(b"HTTP/1.1 101") {
            // ilk metin çerçevesi (0x81) geldi mi
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                if buf.len() > i + 4 && buf[i + 4] == 0x81 {
                    break;
                }
            }
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn ticket(port: u16) -> String {
    let r = req(
        port,
        "POST",
        "/api/ws-ticket",
        &format!("Authorization: Bearer {TOKEN}\r\n"),
    );
    let body = r.split("\r\n\r\n").nth(1).unwrap_or("");
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    v["ticket"].as_str().map(str::to_string).unwrap_or_default()
}

#[test]
fn ws_routes_are_local_and_sighup_hands_them_back_to_python() {
    let dir = TmpDir(std::env::temp_dir().join(format!("copsd-b2b-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(dir.0.join("home")).unwrap();
    let tok = dir.0.join("web.token");
    std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    let (mut p, port) = spawn_listening(|port| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_copsd"));
        c.args([
            "--listen",
            &format!("127.0.0.1:{port}"),
            "--upstream",
            &format!("127.0.0.1:{CLOSED_PORT}"),
            "--tmux-socket",
            &format!("cxb2b-{}", std::process::id()),
        ])
        .arg("--state-dir")
        .arg(&dir.0)
        .env("HOME", dir.0.join("home"))
        .env("TMUX_TMPDIR", &dir.0)
        .env_remove("TMUX")
        .env_remove("CLAUDEOPS_DIR")
        .env_remove("CLAUDEOPS_FRONT_SECRET")
        .stderr(Stdio::piped());
        c
    });
    let ws = |t: &str| {
        req(
            port,
            "GET",
            &format!("/ws/term?name=qqb2byok&ticket={t}"),
            HANDSHAKE,
        )
    };
    let hup = || {
        assert!(Command::new("kill")
            .args(["-HUP", &p.0.id().to_string()])
            .status()
            .unwrap()
            .success());
    };

    // Yerel: bilet Rust'ta doğar, WS Rust'ta 101 + ilk kare (olmayan oturum: not_running).
    let t = ticket(port);
    assert_eq!(t.len(), 32, "bilet yok");
    let r = ws(&t);
    assert!(r.starts_with("HTTP/1.1 101"), "{r}");
    assert!(r.contains("x-cops-served: local"), "{r}");
    assert!(
        r.contains(r#""type": "term""#) && r.contains("not_running"),
        "{r}"
    );
    // ikinci kullanım: 401 (Rust'ta yok, Python iç ucu kapalı upstream: bilet tanınmaz)
    assert!(ws(&t).starts_with("HTTP/1.1 401"));

    // force_proxy + SIGHUP: iki uç da Python'a (kapalı upstream: 502), süreç yaşar.
    let list = dir.0.join("front_force_proxy");
    std::fs::write(&list, "/ws/term\n/api/ws-ticket\n").unwrap();
    hup();
    until("force_proxy uygulanmadı", || {
        req(
            port,
            "POST",
            "/api/ws-ticket",
            &format!("Authorization: Bearer {TOKEN}\r\n"),
        )
        .starts_with("HTTP/1.1 502")
    });
    let r = ws("x");
    assert!(
        r.starts_with("HTTP/1.1 502") && r.contains("x-cops-served: python"),
        "{r}"
    );
    // Dosya silinip sinyal: yerel geri gelir.
    std::fs::remove_file(&list).unwrap();
    hup();
    until("force_proxy geri alınmadı", || ticket(port).len() == 32);
    assert!(ws(&ticket(port)).starts_with("HTTP/1.1 101"));
    assert!(
        p.0.try_wait().unwrap().is_none(),
        "SIGHUP süreci öldürmemeli"
    );

    let r = req(
        port,
        "GET",
        "/api/front/stats",
        &format!("Authorization: Bearer {TOKEN}\r\n"),
    );
    let body: serde_json::Value =
        serde_json::from_str(r.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let row = |m: &str, path: &str| {
        body["endpoints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["method"] == m && e["path"] == path)
            .cloned()
            .unwrap_or_else(|| panic!("{m} {path} yok: {body}"))
    };
    let w = row("GET", "/ws/term");
    assert!(w["local"].as_u64().unwrap() >= 3, "{w}");
    assert!(w["forced"].as_u64().unwrap() >= 1, "{w}");
    let t = row("POST", "/api/ws-ticket");
    assert!(t["local"].as_u64().unwrap() >= 3, "{t}");
    assert!(t["forced"].as_u64().unwrap() >= 1, "{t}");
    assert!(
        body["routes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["method"] == "GET" && r["pattern"] == "/ws/term"),
        "{body}"
    );
}

fn ctx(multi_user: bool) -> (cops_state::TestEnv, copsd::routes::RouteCtx) {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = copsd::routes::RouteCtx::new(root, env.dir().db(), env.dir().instances_json());
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    ctx.tmux =
        cops_tmux::Tmux::with_socket(format!("cxb2b-{}", std::process::id())).tmpdir(env.root());
    ctx.multi_user = multi_user;
    (env, ctx)
}

fn routes(multi_user: bool) -> Vec<(&'static str, &'static str)> {
    let (_env, ctx) = ctx(multi_user);
    let mut t = cops_proxy::routes::RouteTable::new();
    copsd::routes::register(&mut t, &ctx);
    t.routes().collect()
}

#[test]
fn ws_routes_only_when_rust_owns_tickets() {
    let single = routes(false);
    assert!(single.contains(&("GET", "/ws/term")), "{single:?}");
    assert!(single.contains(&("POST", "/api/ws-ticket")), "{single:?}");
    let multi = routes(true);
    assert!(
        !multi
            .iter()
            .any(|(_, p)| *p == "/ws/term" || *p == "/api/ws-ticket"),
        "çok kullanıcıda bilet ve WS Python'da kalmalı: {multi:?}"
    );
    let (_e, c) = ctx(true);
    assert!(!copsd::routes::ws_tickets_owned(&c));
    let (_e, c) = ctx(false);
    assert!(copsd::routes::ws_tickets_owned(&c));
}

/// `HOME` yoksa terminal okuma uçları yok; bilet ucu yine Rust'ta (Python'a aktarılan `/ws/term` köprüden geçer).
#[test]
fn without_home_only_the_ticket_endpoint_is_local() {
    let (_env, mut ctx) = ctx(false);
    ctx.env.home = None;
    let mut t = cops_proxy::routes::RouteTable::new();
    copsd::routes::register(&mut t, &ctx);
    let r: Vec<_> = t.routes().collect();
    assert!(r.contains(&("POST", "/api/ws-ticket")), "{r:?}");
    assert!(!r.iter().any(|(_, p)| p.starts_with("/ws/")), "{r:?}");
}
