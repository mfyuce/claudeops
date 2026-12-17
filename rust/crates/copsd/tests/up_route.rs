//! `POST /api/steward/up` VARSAYILAN KAPALI (dosya + kapı + tek kullanıcı üçü birden); açıkken Rust ayarı açar, `models.tsv`deki
//! `# CLOSED` satırını geri açar ve beyin kapısını çağırır; kapı `None` ise gövde Python'a gider; öteki denetim uçları Python'da.
use cops_ep_steward::ctlports::{CtlPorts, JobSubmit, UpPorts};
use cops_proxy::routes::RouteTable;
use cops_proxy::Proxy;
use cops_state::Json;
use copsd::routes::RouteCtx;
use copsd::up_route::{UpFactory, ACTIVATION_FILE, PATH};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "up-tok-NOT-REAL";

/// Gerçek [`UpPorts`] + sahte beyin (`deny` sid'i için `None`).
struct Fake {
    inner: UpPorts,
    brain: Arc<Mutex<Vec<String>>>,
}

impl CtlPorts for Fake {
    fn tick_manual(&self, s: &str) -> Option<Json> {
        self.inner.tick_manual(s)
    }
    fn tour_forced(&self, s: &str) -> Option<Json> {
        self.inner.tour_forced(s)
    }
    fn brain_start(&self, sid: &str) -> Option<Json> {
        self.brain.lock().unwrap().push(sid.into());
        (sid != "deny").then(|| Json::parse(r#"{"ok": true}"#).unwrap())
    }
    fn reopen_models(&self, n: &str) -> Option<bool> {
        self.inner.reopen_models(n)
    }
    fn project_cwd(&self, n: &str) -> Option<String> {
        self.inner.project_cwd(n)
    }
    fn note_dry(&self, s: &str, e: &Json) {
        self.inner.note_dry(s, e)
    }
    fn submit_job(&self, r: &JobSubmit) -> Option<Json> {
        self.inner.submit_job(r)
    }
    fn notify_approvals(&self, s: &str) {
        self.inner.notify_approvals(s)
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

/// (vekil adresi, beyin çağrıları, durum dizini)
async fn serve(
    active: bool,
    with_ports: bool,
    multi_user: bool,
) -> (SocketAddr, Arc<Mutex<Vec<String>>>, cops_state::TestEnv) {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    let mut ctx = RouteCtx::new(root.clone(), env.dir().db(), env.dir().instances_json());
    ctx.multi_user = multi_user;
    std::fs::create_dir_all(root.join("steward")).unwrap();
    std::fs::write(root.join("settings.json"), r#"{"stewards": {}}"#).unwrap();
    std::fs::write(root.join("steward/projects.json"), r#"{"a": {}, "b": {}}"#).unwrap();
    std::fs::write(env.dir().models_tsv(), "#a\topus\t# CLOSED\nb\topus\n").unwrap();
    if active {
        std::fs::write(root.join(ACTIVATION_FILE), "on\n").unwrap();
    }
    let brain = Arc::new(Mutex::new(Vec::new()));
    if with_ports {
        let calls = brain.clone();
        ctx.steward_up = Some(UpFactory(Arc::new(move |docs| {
            Arc::new(Fake {
                inner: UpPorts { docs },
                brain: calls.clone(),
            })
        })));
    }
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &ctx);
    let px = Proxy::new(python().await).with_route_table(t, cops_auth::Token::new(TOKEN));
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(cops_proxy::serve_on(ln, px));
    (addr, brain, env)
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
        let (addr, brain, env) = serve(active, with_ports, multi).await;
        let body = post(addr, PATH, "{}").await;
        assert!(
            body == "PYTHON" || multi,
            "{active} {with_ports} {multi}: {body}"
        );
        assert!(brain.lock().unwrap().is_empty());
        let tsv = std::fs::read_to_string(env.dir().models_tsv()).unwrap();
        assert!(tsv.starts_with("#a"), "{tsv}");
    }
}

#[tokio::test]
async fn open_route_restores_closed_rows_and_starts_brain() {
    let (addr, brain, env) = serve(true, true, false).await;
    assert_eq!(
        post(addr, PATH, "{}").await,
        r#"{"ok": true, "restored": ["a"], "brain": {"ok": true}}"#
    );
    assert_eq!(*brain.lock().unwrap(), ["default"]);
    assert_eq!(
        std::fs::read_to_string(env.dir().models_tsv()).unwrap(),
        "a\topus\nb\topus\n"
    );
    assert_eq!(
        post(addr, PATH, r#"{"no_brain": true}"#).await,
        r#"{"ok": true, "restored": [], "brain": {}}"#
    );
    assert_eq!(brain.lock().unwrap().len(), 1);
    for p in ["/api/steward/tick", "/api/steward/shutdown"] {
        assert_eq!(post(addr, p, "{}").await, "PYTHON", "{p}");
    }
}
