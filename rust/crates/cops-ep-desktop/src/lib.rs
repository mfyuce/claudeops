//! C6d: `remote_desktop.py` daemon bilgisi (pid dosyası + token dosyası) ve `web.py` `_serve_desktop_viewer` /
//! `_proxy_desktop_ws` karşılıkları. Daemon yalnız 127.0.0.1'e bağlıdır; panel kimliği burada denetlenir, daemon'a
//! yalnız KENDİ token'ı gider (istemcinin `token`/`ticket` sorgusu, `Authorization`, `Cookie`, `Origin` düşer).

pub mod daemon;
pub mod audio;

use cops_auth::authz::{BoxFut, RequestView};
use cops_auth::Token;
use cops_proxy::gate::{
    RouteHook, RouteRequest, RouteResponse, Upgrade, UpgradeHook, WsIo, WsSession,
};
use cops_proxy::upstream_guard::Guard;
use std::net::{Ipv4Addr, SocketAddr};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Durum dizininde bu dosya varsa (açılışta) uçlar Rust'ta kaydedilir; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_desktop_local";
pub const VIEWER_PATH: &str = "/desktop/viewer.js";
pub const GESTURES_PATH: &str = "/desktop/gestures.js";
pub const WS_PATH: &str = "/ws/desktop";
const DAEMON_NAMES: [&str; 2] = ["uzakgoz", "screenshare"];
const ASSET_MAX: usize = 2_000_000;
const NO_DAEMON_WS: &str = "remote desktop daemon calismiyor - once /api/desktop/start";

/// `(port, daemon token)`; çalışan daemon yoksa `None` (Python `current_port()`/`current_token()` yoksa).
pub type Daemon = Arc<dyn Fn() -> Option<(u16, String)> + Send + Sync>;

/// Üretim: `remote_desktop.pid` (`<pid> <port>`) + `remote_desktop.token`; pid canlı, süreç bizim (ya da root'un) VE
/// `argv[0]` tabanı uzakgoz/screenshare.
pub fn daemon_from_files(state_dir: PathBuf, proc_root: PathBuf) -> Daemon {
    Arc::new(move || read_daemon(&state_dir, &proc_root))
}

pub fn read_daemon(state_dir: &Path, proc_root: &Path) -> Option<(u16, String)> {
    read_daemon_as(state_dir, proc_root, Guard::system().uid)
}

/// Bayat pid dosyasındaki numarayı başka hesabın aynı adlı süreci almış olabilir: viewer.js panel sayfasında koşar.
fn read_daemon_as(state_dir: &Path, proc_root: &Path, me: Option<u32>) -> Option<(u16, String)> {
    let raw = std::fs::read_to_string(state_dir.join("remote_desktop.pid")).ok()?;
    let mut it = raw.split_whitespace();
    let (pid, port): (u32, u16) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    let proc_dir = proc_root.join(pid.to_string());
    let owner = std::fs::metadata(&proc_dir).ok()?.uid();
    if owner != me? && owner != 0 {
        return None;
    }
    let argv = std::fs::read(proc_dir.join("cmdline")).ok()?;
    let argv0 = String::from_utf8_lossy(argv.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
    let base = argv0.rsplit('/').next().unwrap_or("");
    if !DAEMON_NAMES.contains(&base) {
        return None;
    }
    let tok = std::fs::read_to_string(state_dir.join("remote_desktop.token")).ok()?;
    let tok = tok.trim().to_string();
    (!tok.is_empty()).then_some((port, tok))
}

fn json_err(status: u16, msg: &str) -> RouteResponse {
    // `_json({"ok": False, "error": msg}, status)`
    let mut m = cops_state::Map::new();
    m.insert("ok".into(), cops_state::Json::Bool(false));
    m.insert("error".into(), cops_state::Json::Str(msg.into()));
    let mut r = cops_ep_state::json_response(&cops_state::Json::Object(m));
    r.status = status;
    r
}

/// `urllib.request.urlopen("http://127.0.0.1:<port>/<asset>?token=<t>")` (5 sn, 200 dışı = hata, en çok 2 MB gövde).
async fn fetch_asset(port: u16, token: &str, asset: &str) -> Option<Vec<u8>> {
    let work = async {
        let mut s = Guard::system()
            .connect(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
            .await
            .ok()?;
        let req = format!("GET /{asset}?token={token} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
        s.write_all(req.as_bytes()).await.ok()?;
        let mut buf = Vec::new();
        s.take((ASSET_MAX + 16 * 1024) as u64)
            .read_to_end(&mut buf)
            .await
            .ok()?;
        let end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
        let status: u16 = head
            .lines()
            .next()?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()?;
        if status != 200 {
            return None;
        }
        let mut body = buf[end + 4..].to_vec();
        body.truncate(ASSET_MAX);
        Some(body)
    };
    tokio::time::timeout(Duration::from_secs(5), work)
        .await
        .ok()
        .flatten()
}

/// `GET /desktop/viewer.js` ve `/desktop/gestures.js` (panel kimlikli: vekil denetler).
pub struct AssetHook {
    pub daemon: Daemon,
    pub path: &'static str,
    pub asset: &'static str,
}

impl RouteHook for AssetHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path == self.path).then_some(0)
    }
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async move {
            let daemon = self.daemon.clone();
            let Some((port, token)) = tokio::task::spawn_blocking(move || daemon())
                .await
                .ok()
                .flatten()
            else {
                return json_err(503, "remote desktop daemon calismiyor");
            };
            match fetch_asset(port, &token, self.asset).await {
                None => json_err(502, &format!("{} alinamadi", self.asset)),
                Some(body) => RouteResponse {
                    status: 200,
                    headers: vec![
                        (
                            "Content-Type".into(),
                            "text/javascript; charset=utf-8".into(),
                        ),
                        ("Cache-Control".into(), "no-store".into()),
                    ],
                    body,
                },
            }
        })
    }
}

/// Çalışan [`daemon::DaemonManager`] üzerinden `(port, daemon token)` okuyucu.
pub fn daemon_from_manager(manager: Arc<daemon::DaemonManager>) -> Daemon {
    Arc::new(move || manager.current_daemon())
}

/// `GET /ws/desktop`: tarayıcı WS isteğini daemon'a AYNEN iletir (yalnız kimlik bilgisi/Origin/Host düşer, daemon token'ı eklenir),
/// daemon'un 101'ini istemciye döner, sonra iki yön ham bayt köprüsü.
pub struct WsDesktopHook {
    pub token: Token,
    pub daemon: Daemon,
}

fn rewrite_path(raw_path_query: &str, token: &str) -> String {
    // `remote_desktop.rewrite_path_with_token`: `token`/`ticket` (büyük/küçük harf fark etmez) silinir, `token=<daemon>` eklenir.
    let (path, q) = raw_path_query
        .split_once('?')
        .unwrap_or((raw_path_query, ""));
    let mut kept: Vec<&str> = q
        .split('&')
        .filter(|kv| !kv.is_empty())
        .filter(|kv| {
            let k = kv.split_once('=').map_or(*kv, |(k, _)| k);
            let k = cops_auth::unquote_plus(k).to_ascii_lowercase();
            k != "token" && k != "ticket"
        })
        .collect();
    let t = format!("token={token}");
    kept.push(&t);
    format!("{path}?{}", kept.join("&"))
}

impl UpgradeHook for WsDesktopHook {
    fn route(&self, view: &RequestView) -> bool {
        view.method == "GET"
            && view.path == WS_PATH
            && cops_ep_term::ws::handshake_key(view).is_some()
    }

    fn prepare(&self, view: RequestView) -> BoxFut<'_, Upgrade> {
        Box::pin(async move {
            if !self
                .token
                .authorized(&view.raw_query, view.header("authorization"))
            {
                return Upgrade::Respond(cops_ep_term::ws::unauthorized());
            }
            let daemon = self.daemon.clone();
            let Some((port, token)) = tokio::task::spawn_blocking(move || daemon())
                .await
                .ok()
                .flatten()
            else {
                return Upgrade::Respond(RouteResponse {
                    status: 503,
                    headers: vec![("Content-Type".into(), "text/plain; charset=utf-8".into())],
                    body: NO_DAEMON_WS.as_bytes().to_vec(),
                });
            };
            let guard = Guard::system();
            let conn = tokio::time::timeout(
                Duration::from_secs(5),
                guard.connect(SocketAddr::from((Ipv4Addr::LOCALHOST, port))),
            )
            .await;
            let Ok(Ok(mut up)) = conn else {
                return Upgrade::Respond(RouteResponse {
                    status: 502,
                    headers: vec![],
                    body: vec![],
                });
            };
            let pq = if view.raw_query.is_empty() {
                view.path.clone()
            } else {
                format!("{}?{}", view.path, view.raw_query)
            };
            let mut req = format!("GET {} HTTP/1.1\r\n", rewrite_path(&pq, &token));
            for (k, v) in &view.headers {
                if matches!(
                    k.as_str(),
                    "authorization" | "cookie" | "origin" | "host" | "x-cops-front"
                ) {
                    continue;
                }
                req.push_str(&format!("{k}: {v}\r\n"));
            }
            req.push_str(&format!("Host: 127.0.0.1:{port}\r\n\r\n"));
            if up.write_all(req.as_bytes()).await.is_err() {
                return Upgrade::Respond(RouteResponse {
                    status: 502,
                    headers: vec![],
                    body: vec![],
                });
            }
            // Daemon'un yanıt başı (101 ya da hata).
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            let end = loop {
                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break p;
                }
                match tokio::time::timeout(Duration::from_secs(5), up.read(&mut tmp)).await {
                    Ok(Ok(n)) if n > 0 && buf.len() < 64 * 1024 => buf.extend_from_slice(&tmp[..n]),
                    _ => {
                        return Upgrade::Respond(RouteResponse {
                            status: 502,
                            headers: vec![],
                            body: vec![],
                        })
                    }
                }
            };
            let head = String::from_utf8_lossy(&buf[..end]).into_owned();
            let rest = buf[end + 4..].to_vec();
            let mut lines = head.lines();
            let status: u16 = lines
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(502);
            let headers: Vec<(String, String)> = lines
                .filter_map(|l| {
                    l.split_once(':')
                        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                })
                .collect();
            if status != 101 {
                return Upgrade::Respond(RouteResponse {
                    status,
                    headers,
                    body: rest,
                });
            }
            Upgrade::Accept {
                headers,
                session: Box::new(Bridge { up, first: rest }),
            }
        })
    }
}

struct Bridge {
    up: TcpStream,
    /// Daemon'un 101 başıyla birlikte gelmiş fazla baytlar (ilk WS çerçevesi olabilir).
    first: Vec<u8>,
}

impl WsSession for Bridge {
    fn run(self: Box<Self>, mut io: WsIo) -> BoxFut<'static, ()> {
        Box::pin(async move {
            let Bridge { mut up, first } = *self;
            if !first.is_empty() && io.write_all(&first).await.is_err() {
                return;
            }
            let _ = tokio::io::copy_bidirectional(&mut io, &mut up).await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_drops_client_token_and_ticket() {
        assert_eq!(
            rewrite_path("/ws/desktop?a=1&token=PANEL&Ticket=x&b=2", "D"),
            "/ws/desktop?a=1&b=2&token=D"
        );
        assert_eq!(rewrite_path("/ws/desktop", "D"), "/ws/desktop?token=D");
    }

    #[test]
    fn daemon_files_need_live_named_pid_and_token() {
        let d = std::env::temp_dir().join(format!("c6d{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (state, proc_) = (d.join("state"), d.join("proc"));
        std::fs::create_dir_all(proc_.join("42")).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("remote_desktop.pid"), "42 8877\n").unwrap();
        std::fs::write(state.join("remote_desktop.token"), "tok\n").unwrap();
        std::fs::write(proc_.join("42/cmdline"), b"/x/bin/uzakgoz\x008877\x00").unwrap();
        assert_eq!(read_daemon(&state, &proc_), Some((8877, "tok".into())));
        let me = Guard::system().uid.unwrap();
        if me != 0 {
            assert_eq!(
                read_daemon_as(&state, &proc_, Some(me + 1)),
                None,
                "doğru ad, yanlış sahip"
            );
        }
        assert_eq!(read_daemon_as(&state, &proc_, None), None, "uid okunamadı");
        std::fs::write(proc_.join("42/cmdline"), b"/usr/bin/python3\0").unwrap();
        assert_eq!(read_daemon(&state, &proc_), None, "pid yeniden kullanılmış");
        std::fs::write(proc_.join("42/cmdline"), b"uzakgoz\0").unwrap();
        std::fs::remove_file(state.join("remote_desktop.token")).unwrap();
        assert_eq!(read_daemon(&state, &proc_), None, "token yok");
        let _ = std::fs::remove_dir_all(&d);
    }
}
