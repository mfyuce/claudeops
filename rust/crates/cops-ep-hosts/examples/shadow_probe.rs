//! B3b-0/1 ölçümü: gerçek `hosts.json`ı SALT okuyup gölge yoklayıcıyı `SECS` sn çalıştırır (varsayılan 25), özeti
//! (`full=1` için `FULL=1`) ve süreç RSS'ini yazar. Python poller'a ve canlı sürece dokunmaz (yalnız ek istemci bağlantısı).
use cops_ep_hosts::shadow::Shadow;
use cops_ep_hosts::StateHosts;
use cops_state::{StateDir, StateDocs};
use std::sync::Arc;

fn rss() -> String {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let g = |k: &str| {
        s.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("?")
            .to_string()
    };
    format!(
        "VmRSS {} kB RssAnon {} kB VmHWM {} kB",
        g("VmRSS:"),
        g("RssAnon:"),
        g("VmHWM:")
    )
}

#[tokio::main]
async fn main() {
    let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".claude/claudeops");
    let docs = Arc::new(StateDocs::new(StateDir::at(&dir)).into_read_only());
    let hosts = Arc::new(StateHosts {
        docs,
        path: dir.join("hosts.json"),
    });
    println!("start: {}", rss());
    let shadow = Shadow::start(hosts);
    let secs: u64 = std::env::var("SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(25);
    tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
    let v = shadow.view(std::env::var("FULL").is_ok());
    println!("{}", serde_json::to_string_pretty(&v).unwrap());
    println!("end: {}", rss());
}
