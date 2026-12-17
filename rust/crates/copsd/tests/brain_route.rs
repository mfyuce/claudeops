//! G8e tüketici ucu: `POST /api/steward/brain` VARSAYILAN KAPALI (dosya + kapı + tek kullanıcı üçü birden); açıkken Rust
//! `BrainControl` kapısını çağırır, `None` ise gövde Python'a gider; öteki ayar uçları Python'da kalır.
use cops_ep_steward::setports::{NoSetPorts, SetPorts};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use cops_state::Json;
use copsd::brain_route::{BrainPorts, ACTIVATION_FILE, PATH};
use copsd::routes::RouteCtx;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "g8e-tok-NOT-REAL";

/// Yalnız `brain_control` gerçek (çağrıları kaydeder); `deny` sid'i için `None`.
#[derive(Default)]
struct Fake(Mutex<Vec<(String, bool)>>);

impl SetPorts for Fake {
    fn brain_control(&self, sid: &str, start: bool) -> Option<Json> {
        self.0.lock().unwrap().push((sid.into(), start));
        (sid != "deny").then(|| Json::parse(r#"{"ok": true, "brain": "x"}"#).unwrap())
    }
    fn brain_running(&self, a: &str) -> Option<bool> {
        NoSetPorts.brain_running(a)
    }
    fn running_reviews(&self, a: &str) -> Option<Vec<String>> {
        NoSetPorts.running_reviews(a)
    }
    fn host_known(&self, a: &str) -> Option<bool> {
        NoSetPorts.host_known(a)
    }
    fn remote_files_gate(&self, a: &str, b: &str) -> Option<bool> {
        NoSetPorts.remote_files_gate(a, b)
    }
    fn in_remote_roster(&self, a: &str, b: &str) -> Option<bool> {
        NoSetPorts.in_remote_roster(a, b)
    }
    fn fleet_has(&self, a: &str) -> Option<bool> {
        NoSetPorts.fleet_has(a)
    }
    fn register_project(&self, a: &str, b: &str, c: &str, d: &str, e: &str) -> Option<Json> {
        NoSetPorts.register_project(a, b, c, d, e)
    }
    fn git_init(&self, _: &str) {}
    fn reopen_models(&self, a: &str) -> Option<bool> {
        NoSetPorts.reopen_models(a)
    }
    fn remove_labels(&self, a: &str) -> Option<Vec<String>> {
        NoSetPorts.remove_labels(a)
    }
}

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

/// (vekil adresi, sahte kapı)
async fn serve(
    active: bool,
    with_ports: bool,
    multi_user: bool,
) -> (SocketAddr, Arc<Fake>, cops_state::TestEnv) {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.multi_user = multi_user;
    std::fs::write(
        root.join("settings.json"),
        r#"{"stewards": {"iso": {}, "deny": {}}}"#,
    )
    .unwrap();
    if active {
        std::fs::write(root.join(ACTIVATION_FILE), "on\n").unwrap();
    }
    let fake = Arc::new(Fake::default());
    if with_ports {
        ctx.steward_brain = Some(BrainPorts(fake.clone()));
    }
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &ctx);
    let px = Proxy::new(python().await).with_route_table(t, cops_auth::Token::new(TOKEN));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    (addr, fake, env)
}

async fn post(addr: SocketAddr, path: &str, body: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!(
            "POST {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut out)).await;
    let i = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    String::from_utf8_lossy(&out[i + 4..]).into_owned()
}

#[tokio::test]
async fn needs_file_ports_and_single_user() {
    for (active, with_ports, multi) in [
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let (addr, fake, _env) = serve(active, with_ports, multi).await;
        let body = post(addr, PATH, r#"{"steward": "iso"}"#).await;
        assert!(
            body == "PYTHON" || multi,
            "{active} {with_ports} {multi}: {body}"
        );
        assert!(fake.0.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn open_route_calls_brain_control_only() {
    let (addr, fake, _env) = serve(true, true, false).await;
    assert_eq!(
        post(addr, PATH, r#"{"steward": "iso"}"#).await,
        r#"{"ok": true, "brain": "x"}"#
    );
    post(addr, PATH, r#"{"steward": "iso", "action": "stop"}"#).await;
    assert_eq!(post(addr, PATH, r#"{"steward": "deny"}"#).await, "PYTHON");
    assert_eq!(
        *fake.0.lock().unwrap(),
        [
            ("iso".to_string(), true),
            ("iso".to_string(), false),
            ("deny".to_string(), true)
        ]
    );
    for p in ["/api/steward/enable", "/api/steward/config"] {
        assert_eq!(
            post(addr, p, r#"{"steward": "iso"}"#).await,
            "PYTHON",
            "{p}"
        );
    }
}
