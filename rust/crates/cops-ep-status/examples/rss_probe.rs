//! Ölçüm aracı (D2a RSS): gerçek durum dizinini SALT OKUR, sahte Python dilimiyle `StatusHook`u koşar,
//! her istekten sonra RssAnon/VmRSS yazar. Canlı sürece dokunmaz.
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_status::{SliceSource, StatusConfig, StatusHook};
use cops_proxy::gate::RouteHook;
use cops_state::{StateDir, StateDocs};
use std::sync::Arc;

fn rss(tag: &str) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let get = |k: &str| {
        s.lines()
            .find(|l| l.starts_with(k))
            .unwrap_or("")
            .split_whitespace()
            .nth(1)
            .unwrap_or("?")
            .to_string()
    };
    println!(
        "{tag:34} VmRSS {:>8} kB  RssAnon {:>8} kB  VmHWM {:>8} kB",
        get("VmRSS:"),
        get("RssAnon:"),
        get("VmHWM:")
    );
}

struct Fake(Vec<u8>);
impl SliceSource for Fake {
    fn fetch(&self, _: String) -> BoxFut<'_, Option<Vec<u8>>> {
        let b = self.0.clone();
        Box::pin(async move { Some(b) })
    }
}

fn main() {
    // copsd ile aynı ayar: ham ölçüm için COPS_PROBE_RAW_MALLOC=1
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
    let home = std::env::var("HOME").unwrap();
    let state_dir = std::path::PathBuf::from(format!("{home}/.claude/claudeops"));
    let slice = r#"{"ok":true,"server_started_at":1.0,"ext_routes":[],"extras":{},"build":{},"orch_active":null,"steward":{},"stewards":[],"diag":{"skipped":{},"web_pid":1,"web_uptime_seconds":1},"remote":{"sessions":[],"closed":[],"retired":[],"hosts":[]}}"#;
    let docs = Arc::new(StateDocs::new(StateDir::at(&state_dir)).into_read_only());
    rss("start");
    let hook = StatusHook::new(StatusConfig {
        docs,
        home: home.clone(),
        state_dir: state_dir.clone(),
        dist: std::path::PathBuf::from(std::env::var("DIST").unwrap()),
        procs: cops_procscan::Config::for_dirs(std::path::Path::new(&home), &state_dir),
        tmux: cops_tmux::Tmux::cops(),
        token: cops_auth::Token::new("probe"),
        env: Default::default(),
        path_env: std::env::var_os("PATH"),
        diag_log: std::path::PathBuf::from("/dev/null"),
        slice: Arc::new(Fake(slice.as_bytes().to_vec())),
        remote: None,
    })
    .map_err(|e| e.to_string())
    .unwrap();
    rss("hook built");
    let view = || RequestView {
        method: "GET".into(),
        path: "/api/status".into(),
        raw_query: "token=probe".into(),
        headers: vec![],
        client_ip: "127.0.0.1".parse().unwrap(),
        peer_loopback: true,
    };
    for i in 1..=4 {
        let r = hook.handle_or_pass(view()).await;
        rss(&format!(
            "request {i} ({} B)",
            r.map_or(0, |r| r.body.len())
        ));
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
    rss("settled");
}
