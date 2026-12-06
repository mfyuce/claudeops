//! Ölçüm aracı (D2a-5 `/ws` yükü): YALITILMIŞ sunucu (gerçek vekil + gerçek `WsStatusHook` + gerçek `StatusHook` yükü, gerçek durum
//! dizinini SALT okur, sahte Python dilimi) ve ayrı süreçte N WS istemcisi. Canlı copsd'ye dokunmaz.
//!   ws_load serve <saniye>            -> port basar, her 10 sn CPU/RSS yazar, süre bitince çıkar
//!   ws_load client <port> <n> <sn>    -> n istemci, kare/bayt sayar
use cops_auth::authz::BoxFut;
use cops_ep_status::wsstatus::WsStatusHook;
use cops_ep_status::{SliceSource, StatusConfig, StatusHook};
use cops_proxy::gate::Wake;
use cops_proxy::routes::RouteTable;
use cops_proxy::ws_ticket::TicketStore;
use cops_proxy::Proxy;
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

const TOKEN: &str = "ws-load-probe";

fn status_field(k: &str) -> String {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with(k))
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("?")
        .to_string()
}

fn cpu_secs() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let rest = s.rsplit(')').next().unwrap_or("");
    let f: Vec<&str> = rest.split_whitespace().collect();
    let t = |i: usize| f.get(i).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
    (t(11) + t(12)) / 100.0
}

struct Fake(Vec<u8>);
impl SliceSource for Fake {
    fn fetch(&self, _: String) -> BoxFut<'_, Option<Vec<u8>>> {
        let b = self.0.clone();
        Box::pin(async move { Some(b) })
    }
}

fn main() {
    if std::env::var_os("COPS_PROBE_RAW_MALLOC").is_none() {
        copsd::tune_malloc();
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(run());
}

async fn run() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("serve") => serve(a[2].parse().unwrap()).await,
        Some("client") => {
            client(
                a[2].parse().unwrap(),
                a[3].parse().unwrap(),
                a[4].parse().unwrap(),
            )
            .await
        }
        _ => eprintln!("kullanim: serve <sn> | client <port> <n> <sn>"),
    }
}

async fn serve(secs: u64) {
    let home = std::env::var("HOME").unwrap();
    let state_dir = std::path::PathBuf::from(format!("{home}/.claude/claudeops"));
    let slice = r#"{"ok":true,"server_started_at":1.0,"ext_routes":[],"extras":{},"build":{},"orch_active":null,"steward":{},"stewards":[],"diag":{"skipped":{},"web_pid":1,"web_uptime_seconds":1},"remote":{"sessions":[],"closed":[],"retired":[],"hosts":[]}}"#;
    let docs =
        Arc::new(cops_state::StateDocs::new(cops_state::StateDir::at(&state_dir)).into_read_only());
    let hook = Arc::new(
        StatusHook::new(StatusConfig {
            docs,
            home: home.clone(),
            state_dir: state_dir.clone(),
            dist: std::path::PathBuf::from(std::env::var("DIST").unwrap()),
            procs: cops_procscan::Config::for_dirs(std::path::Path::new(&home), &state_dir),
            tmux: cops_tmux::Tmux::cops(),
            token: cops_auth::Token::new(TOKEN),
            env: Default::default(),
            path_env: std::env::var_os("PATH"),
            diag_log: std::path::PathBuf::from("/dev/null"),
            slice: Arc::new(Fake(slice.as_bytes().to_vec())),
            remote: None,
        })
        .map_err(|e| e.to_string())
        .unwrap(),
    );
    let wake = Arc::new(Wake::default());
    let cfg = cops_ep_term::ws::WsCfg::new(
        cops_ep_term::Term::new(
            Box::new(cops_ep_term::NoSessions),
            cops_tmux::Tmux::with_socket("ws-load-unused"),
        ),
        Arc::new(TicketStore::new()),
        cops_auth::Token::new(TOKEN),
    );
    let mut t = RouteTable::new();
    t.ws(
        cops_ep_status::wsstatus::WS_PATH,
        Arc::new(WsStatusHook::new(Arc::new(cfg), hook, wake.clone())),
    );
    // Python yukarı akışı yok: kullanılmayan adres.
    let px = Proxy::with_secret(
        std::env::var("UPSTREAM")
            .unwrap_or("127.0.0.1:9".into())
            .parse()
            .unwrap(),
        "onkapi",
    )
    .with_route_table(t, cops_auth::Token::new(TOKEN))
    .with_waker(wake);
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("PORT {}", l.local_addr().unwrap().port());
    tokio::spawn(cops_proxy::serve_on(l, px));
    let t0 = Instant::now();
    let c0 = cpu_secs();
    let mut last = (t0, c0);
    while t0.elapsed() < Duration::from_secs(secs) {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let now = (Instant::now(), cpu_secs());
        let pct = (now.1 - last.1) / (now.0 - last.0).as_secs_f64() * 100.0;
        println!(
            "t={:>4}s cpu10s={pct:5.2}%  VmRSS {:>7} kB RssAnon {:>7} kB VmHWM {:>7} kB",
            t0.elapsed().as_secs(),
            status_field("VmRSS:"),
            status_field("RssAnon:"),
            status_field("VmHWM:")
        );
        last = now;
    }
    let tot = (cpu_secs() - c0) / t0.elapsed().as_secs_f64() * 100.0;
    println!("ORTALAMA cpu {tot:.2}%");
}

async fn client(port: u16, n: usize, secs: u64) {
    let mut hs = Vec::new();
    for _ in 0..n {
        hs.push(tokio::spawn(async move {
            let s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let (mut ws, _) = tokio_tungstenite::client_async(
                format!("ws://127.0.0.1:{port}/ws?token={TOKEN}"),
                s,
            )
            .await
            .unwrap();
            let (mut frames, mut bytes) = (0u64, 0u64);
            let _ = tokio::time::timeout(Duration::from_secs(secs), async {
                while let Some(Ok(m)) = ws.next().await {
                    if let Message::Text(t) = m {
                        if frames == 0 {
                            if let Ok(p) = std::env::var("DUMP_FIRST") {
                                let _ = std::fs::write(p, t.as_bytes());
                            }
                        }
                        frames += 1;
                        bytes += t.len() as u64;
                    }
                }
            })
            .await;
            (frames, bytes)
        }));
    }
    let (mut f, mut b) = (0, 0);
    for h in hs {
        let (x, y) = h.await.unwrap();
        f += x;
        b += y;
    }
    println!(
        "istemci {n}: kare {f} bayt {b} ({} kare/istemci)",
        f / n.max(1) as u64
    );
}
