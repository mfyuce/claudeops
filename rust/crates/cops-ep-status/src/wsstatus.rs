//! D2a-5: `GET /ws` (fleet durum yayını) Rust'ta. Python `web_ws.py` `_broadcaster_loop` + `handle_ws` ile aynı sözleşme:
//! - tek paylaşılan yayıncı görevi: her 2 sn (ya da C3 uyandırması, en çok 300 ms'de bir) YALNIZ dinleyici varken payload
//!   hesaplanır (sıfır dinleyicide hesap yok); `_comparable` (cpu, `diag.web_uptime_seconds`, `diag.gt.uptime_seconds` hariç,
//!   anahtar sıralı) değişmediyse ve 30 sn dolmadıysa itilmez; yeni bağlantı kendi anlık karesini alır;
//! - kare `{"type": "status", "data": <payload>}`; yavaş istemci yalnız en SON kareyi görür (watch kanalı = Python'un
//!   `maxsize=2` en-eskiyi-at kuyruğunun karşılığı); ilk sessizlikte ping, sonrakinde kapanış (`WsCfg::idle`).
//! - kimlik: bilet (Rust deposu, yoksa Python iç ucu) YA DA `web.token` (`cops_ep_term::ws::ws_authorized`).
//!
//! Çok kullanıcı kipinde (K3 süzgeci Rust'ta yok) ya da imzalı iletim başlığı varken KAYDEDİLMEZ/üstlenilmez: Python.
use crate::serve::StatusHook;
use cops_auth::authz::{BoxFut, RequestView};
use cops_ep_term::ws::{handshake_key, unauthorized, ws_authorized, WsCfg};
use cops_proxy::gate::{Upgrade, UpgradeHook, Wake, WsIo, WsSession};
use cops_state::Json;
use futures_util::{SinkExt, StreamExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

pub const WS_PATH: &str = "/ws";
/// Durum dizininde bu dosya varsa copsd `/ws`yi Rust'ta sunar (açılışta bakılır; D2a-3 `front_status_local` kalıbı) ve Python
/// yanıtlarında C3 uyandırıcısını açar. Geri dönüş: dosyayı sil + front restart (ya da `front_force_proxy` `/ws` + SIGHUP).
pub const ACTIVATION_FILE: &str = "front_ws_local";
/// Python `_BROADCAST_TICK_SECONDS`.
pub const TICK: Duration = Duration::from_secs(2);
/// Python `_HEARTBEAT_SECONDS`.
pub const HEARTBEAT: Duration = Duration::from_secs(30);
/// Uyandırmalar arası en kısa aralık (Python'da yok: orada uyandırma bedava; burada her hesap Python iç dilimini çağırır).
pub const DEBOUNCE: Duration = Duration::from_millis(300);
/// İstemciden gelen çerçeve boyu (içerik işlenmez; `/ws/term` ile aynı).
const MAX_IN: usize = 1 << 20;

/// Durum gövdesi kaynağı (üretimde [`StatusHook`]; testlerde sahte).
pub trait PayloadSource: Send + Sync {
    fn payload(&self) -> BoxFut<'_, Option<Arc<Vec<u8>>>>;
}

impl PayloadSource for StatusHook {
    fn payload(&self) -> BoxFut<'_, Option<Arc<Vec<u8>>>> {
        Box::pin(self.body())
    }
}

/// `_comparable`: cpu, `diag.web_uptime_seconds`, `diag.gt.uptime_seconds` atılır; anahtar sıralı kanonik metin.
pub fn comparable(body: &[u8]) -> Option<String> {
    let mut v = Json::parse(std::str::from_utf8(body).ok()?).ok()?;
    if let Json::Object(m) = &mut v {
        if let Some(Json::Array(rows)) = m.get_mut("sessions") {
            for r in rows {
                if let Json::Object(o) = r {
                    o.shift_remove("cpu");
                }
            }
        }
        if let Some(Json::Object(d)) = m.get_mut("diag") {
            d.shift_remove("web_uptime_seconds");
            if let Some(Json::Object(gt)) = d.get_mut("gt") {
                gt.shift_remove("uptime_seconds");
            }
        }
    }
    let mut out = String::new();
    canon(&v, &mut out);
    Some(out)
}

fn canon(v: &Json, out: &mut String) {
    match v {
        Json::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for k in keys {
                out.push_str(&cops_ep_state::pyjson::dumps(&Json::Str(k.clone())));
                out.push(':');
                canon(&m[k], out);
                out.push(',');
            }
            out.push('}');
        }
        Json::Array(a) => {
            out.push('[');
            for x in a {
                canon(x, out);
                out.push(',');
            }
            out.push(']');
        }
        other => out.push_str(&cops_ep_state::pyjson::dumps(other)),
    }
}

/// `{"type": "status", "data": <gövde>}` (gövde Python `json.dumps` biçiminde hazır JSON).
pub fn frame(body: &[u8]) -> String {
    format!(
        "{{\"type\": \"status\", \"data\": {}}}",
        String::from_utf8_lossy(body)
    )
}

struct Hub {
    source: Arc<dyn PayloadSource>,
    wake: Arc<Wake>,
    tx: watch::Sender<Option<Arc<String>>>,
    started: AtomicBool,
}

impl Hub {
    fn ensure_broadcaster(self: &Arc<Self>) {
        if !self.started.swap(true, Ordering::SeqCst) {
            tokio::spawn(self.clone().broadcaster());
        }
    }

    async fn broadcaster(self: Arc<Self>) {
        let mut last_key: Option<String> = None;
        let mut last_sent: Option<Instant> = None;
        let mut last_run = Instant::now() - DEBOUNCE;
        loop {
            tokio::select! {
                () = self.wake.notified() => {
                    let since = last_run.elapsed();
                    if since < DEBOUNCE {
                        tokio::time::sleep(DEBOUNCE - since).await;
                    }
                }
                () = tokio::time::sleep(TICK) => {}
            }
            last_run = Instant::now();
            if self.tx.receiver_count() == 0 {
                continue; // sıfır dinleyici: payload hesaplanmaz
            }
            let Some(body) = self.source.payload().await else {
                continue; // bu tick atlanır (Python: hesap hatası)
            };
            let b = body.clone();
            let key = tokio::task::spawn_blocking(move || comparable(&b))
                .await
                .ok()
                .flatten();
            let unchanged = key.is_some() && key == last_key;
            if unchanged && last_sent.is_some_and(|t| t.elapsed() < HEARTBEAT) {
                continue;
            }
            last_key = key;
            last_sent = Some(Instant::now());
            let _ = self.tx.send(Some(Arc::new(frame(&body))));
        }
    }
}

/// `GET /ws` kancası.
pub struct WsStatusHook {
    cfg: Arc<WsCfg>,
    hub: Arc<Hub>,
}

impl WsStatusHook {
    pub fn new(cfg: Arc<WsCfg>, source: Arc<dyn PayloadSource>, wake: Arc<Wake>) -> WsStatusHook {
        let (tx, _) = watch::channel(None);
        WsStatusHook {
            cfg,
            hub: Arc::new(Hub {
                source,
                wake,
                tx,
                started: AtomicBool::new(false),
            }),
        }
    }
}

fn signed(view: &RequestView) -> bool {
    view.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

impl UpgradeHook for WsStatusHook {
    fn route(&self, view: &RequestView) -> bool {
        view.method == "GET"
            && view.path == WS_PATH
            && !signed(view)
            && handshake_key(view).is_some()
    }

    fn prepare(&self, view: RequestView) -> BoxFut<'_, Upgrade> {
        Box::pin(async move {
            if !ws_authorized(&self.cfg, &view.raw_query, view.header("authorization")).await {
                return Upgrade::Respond(unauthorized());
            }
            let Some(key) = handshake_key(&view) else {
                return Upgrade::Respond(cops_proxy::gate::RouteResponse::error(
                    400,
                    "bad handshake",
                ));
            };
            self.hub.ensure_broadcaster();
            let accept =
                tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
            Upgrade::Accept {
                headers: vec![
                    ("Upgrade".into(), "websocket".into()),
                    ("Connection".into(), "Upgrade".into()),
                    ("Sec-WebSocket-Accept".into(), accept),
                ],
                session: Box::new(Session {
                    hub: self.hub.clone(),
                    idle: self.cfg.idle,
                }),
            }
        })
    }
}

struct Session {
    hub: Arc<Hub>,
    idle: Duration,
}

impl WsSession for Session {
    fn run(self: Box<Self>, io: WsIo) -> BoxFut<'static, ()> {
        Box::pin(async move {
            let conf = WebSocketConfig::default()
                .max_message_size(Some(MAX_IN))
                .max_frame_size(Some(MAX_IN));
            let mut ws = WebSocketStream::from_raw_socket(io, Role::Server, Some(conf)).await;
            // Abone ÖNCE (yayıncı bu bağlantıyı sayar), sonra kendi anlık karesi (Python `handle_ws`).
            let _counted = cops_proxy::stats::ListenerGuard::enter(); // `/api/front/stats` ws_listeners
            let mut rx = self.hub.tx.subscribe();
            rx.borrow_and_update();
            if let Some(body) = self.hub.source.payload().await {
                if ws.send(Message::text(frame(&body))).await.is_err() {
                    return;
                }
            }
            let mut last_rx = Instant::now();
            let mut pinged = false;
            loop {
                let idle_at = tokio::time::Instant::from_std(last_rx + self.idle);
                tokio::select! {
                    changed = rx.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        let f = rx.borrow_and_update().clone();
                        if let Some(f) = f {
                            if ws.send(Message::text(f.as_str().to_string())).await.is_err() {
                                return;
                            }
                        }
                    }
                    msg = ws.next() => match msg {
                        None | Some(Err(_)) => return,
                        Some(Ok(_)) => {
                            last_rx = Instant::now();
                            pinged = false;
                        }
                    },
                    () = tokio::time::sleep_until(idle_at) => {
                        if pinged {
                            return; // ping'den sonra da tam bir süre sessiz: yarı açık TCP
                        }
                        if ws.send(Message::Ping(Vec::new().into())).await.is_err() {
                            return;
                        }
                        pinged = true;
                        last_rx = Instant::now();
                    }
                }
            }
        })
    }
}
