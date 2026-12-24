//! B3a-2: uzak `host` akışlı yükleme kancası (`RemoteUploadHook`). Sahte uzak panel gövdeyi Content-Length kadar okur.
use bytes::Bytes;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_hosts::upload::{RemoteUploadHook, UPLOAD_PATH};
use cops_ep_hosts::{FixedHosts, RemoteCfg, ACTIVATION_FILE};
use cops_hosts::net::Connector;
use cops_hosts::{HostClient, HostRecord, Secret};
use cops_proxy::gate::{BodySink, RouteResponse, StreamHook, StreamStart};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Seen = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// Uzak: istek hedefini ve tam gövdeyi kaydeder, `reply` döner.
async fn remote(seen: Seen, reply: &'static str) -> SocketAddr {
    let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = ln.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut c, _)) = ln.accept().await else {
                return;
            };
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 8192];
                let head_end = loop {
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let target = head.split(' ').nth(1).unwrap_or("").to_string();
                let len: usize = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                while buf.len() < head_end + len {
                    let n = c.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                let auth = head
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
                    .unwrap_or("");
                seen.lock()
                    .unwrap()
                    .push((format!("{target} {auth}"), buf[head_end..].to_vec()));
                let out = format!(
                    "HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = c.write_all(out.as_bytes()).await;
            });
        }
    });
    addr
}

fn view(query: &str, len: usize) -> RequestView {
    RequestView {
        method: "POST".into(),
        path: UPLOAD_PATH.into(),
        raw_query: query.into(),
        headers: vec![
            ("content-length".into(), len.to_string()),
            ("content-type".into(), "text/plain".into()),
        ],
        client_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        peer_loopback: true,
    }
}

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn hook(addr: SocketAddr, tag: &str, active: bool) -> (RemoteUploadHook, Dir) {
    let p = std::env::temp_dir().join(format!("cops-ep-hosts-up-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    if active {
        std::fs::write(p.join(ACTIVATION_FILE), "").unwrap();
    }
    let rec = HostRecord {
        name: "uz".into(),
        base_url: format!("http://{addr}"),
        token: Secret::new("tok-NOT-REAL"),
        ..HostRecord::default()
    };
    let cfg = Arc::new(RemoteCfg {
        client: Arc::new(HostClient::new(Connector::default())),
        hosts: Arc::new(FixedHosts(vec![rec])),
        state_dir: p.clone(),
    });
    (RemoteUploadHook::new(cfg, None), Dir(p))
}

async fn sink(h: &RemoteUploadHook, v: RequestView) -> Option<Box<dyn BodySink>> {
    match h.start(v).await {
        StreamStart::Sink(s) => Some(s),
        _ => None,
    }
}

fn body(r: &RouteResponse) -> String {
    String::from_utf8_lossy(&r.body).to_string()
}

#[tokio::test]
async fn streams_body_to_remote_with_normalised_query() {
    let seen: Seen = Arc::default();
    let addr = remote(seen.clone(), r#"{"ok": true, "path": "/r/a.txt"}"#).await;
    let (h, _d) = hook(addr, "ok", true);
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let v = view(
        "host=uz&name=p&filename=a.txt&path=%2Fr&overwrite=yes&lang=en",
        data.len(),
    );
    assert!(h.route(&v));
    let mut s = sink(&h, v).await.expect("sink");
    for c in data.chunks(65_536) {
        s.write(Bytes::copy_from_slice(c))
            .await
            .map_err(|_| ())
            .unwrap();
    }
    let r = s.finish(true).await;
    assert_eq!(r.status, 200, "{}", body(&r));
    assert!(body(&r).contains("/r/a.txt"));
    let got = seen.lock().unwrap();
    assert_eq!(got.len(), 1);
    let (target, b) = &got[0];
    assert!(target.starts_with("/api/files/upload?"), "{target}");
    for want in [
        "name=p",
        "lang=en",
        "filename=a.txt",
        "overwrite=0",
        "path=%2Fr",
        "Bearer tok-NOT-REAL",
    ] {
        assert!(target.contains(want), "{target} lacks {want}");
    }
    assert!(!target.contains("token="), "{target}");
    assert_eq!(b, &data);
}

#[tokio::test]
async fn passes_to_python_when_it_should() {
    let addr = remote(Arc::default(), "{}").await;
    // etkinleştirme dosyası yok
    let (h, _d) = hook(addr, "off", false);
    assert!(sink(&h, view("host=uz&name=p&filename=a", 3))
        .await
        .is_none());
    let (h, _d2) = hook(addr, "on", true);
    // eksik ad / boş gövde / çok büyük / bilinmeyen host
    for (q, len) in [
        ("host=uz&filename=a", 3),
        ("host=uz&name=p", 3),
        ("host=uz&name=p&filename=a", 0),
        ("host=uz&name=p&filename=a", 201 * 1024 * 1024),
        ("host=yok&name=p&filename=a", 3),
    ] {
        assert!(
            matches!(h.start(view(q, len)).await, StreamStart::Pass),
            "{q} {len}"
        );
    }
    // yerel host, yerel kanca yok: sahiplenmez
    assert!(!h.route(&view("name=p&filename=a", 3)));
    // imzalı iletim başlığı
    let mut v = view("host=uz&name=p&filename=a", 3);
    v.headers.push(("x-cops-fwd".into(), "1".into()));
    assert!(!h.route(&v));
}

#[tokio::test]
async fn incomplete_body_does_not_complete_remote_request() {
    let seen: Seen = Arc::default();
    let addr = remote(seen.clone(), r#"{"ok": true}"#).await;
    let (h, _d) = hook(addr, "inc", true);
    let mut s = sink(&h, view("host=uz&name=p&filename=a", 1000))
        .await
        .unwrap();
    s.write(Bytes::from_static(b"short"))
        .await
        .map_err(|_| ())
        .unwrap();
    let r = s.finish(false).await;
    assert_eq!(r.status, 400);
}

#[allow(dead_code)]
fn _unused(_: BoxFut<'static, ()>) {}
