//! B2b: `GET /ws/term` yerel dalı (web.py `/ws/term` + `web_ws.handle_ws_term`, `_term_poll_loop`, `_reader_loop`) ve
//! `POST /api/ws-ticket` (web.py `do_POST` dalı + `ws_ticket.issue`). Tasarım ve Python eşlemesi: `docs/rs-ep-term.md` "B2b".
//!
//! Kapsam: YALNIZ yerel pane, varsayılan sıklık (`interval` yok), geçerli WS el sıkışması. Uzak `host`, imzalı iletim
//! (`X-Cops-Fwd*`), `interval`li (mirror) bağlantı ve el sıkışması geçersiz istek Python'a gider. Bağlantı SALT OKUR: istemciden
//! gelen mesajlar Python'daki gibi işlenmez (yalnız canlılık sayılır); tuş/girdi REST uçlarında (Python).
//!
//! Kimlik (Python `_authorized_ws`): `?ticket=` önce Rust deposunda, yoksa Python deposunda (iç uç
//! `/api/_internal/ws-ticket/consume`) tüketilir; geçersizse `web.token` (`?token=` / Bearer). YALNIZ tek kullanıcı kipinde
//! kaydedilir (copsd `routes::register`): çok kullanıcıda bilet de WS de Python'da (tek sahip).
use crate::err::{err, Key};
use crate::lite::LiteMemo;
use crate::Term;
use cops_auth::authz::{BoxFut, RequestView};
use cops_auth::Token;
use cops_ep_state::pyjson;
use cops_proxy::front::FrontSecret;
use cops_proxy::gate::{
    RouteHook, RouteRequest, RouteResponse, Upgrade, UpgradeHook, WsIo, WsSession,
};
use cops_proxy::ws_ticket::{Consumed, TicketStore, TTL};
use cops_state::Json;
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

pub const WS_TERM_PATH: &str = "/ws/term";
pub const WS_TICKET_PATH: &str = "/api/ws-ticket";
/// Python iç tüketim ucu (`front.ws_ticket_consume`).
pub const PY_CONSUME_PATH: &str = "/api/_internal/ws-ticket/consume";

/// `web_ws._TERM_POLL_SECONDS`.
pub const POLL: Duration = Duration::from_millis(200);
/// `web_ws._TERM_MAX_INTERVAL_SECONDS`.
pub const MAX_INTERVAL: f64 = 5.0;
/// `web_ws._TERM_WAKE_BURST_SECONDS`: girdi yazılınca bu kadar süre varsayılan sıklıkta yoklanır.
pub const WAKE_BURST: Duration = Duration::from_secs(3);
/// `web_ws._READER_IDLE_TIMEOUT_SECONDS`: bu kadar sessizlikte Ping, bir o kadar daha sessizlikte bağlantı ölü.
pub const IDLE: Duration = Duration::from_secs(30);
/// `web_ws._HEARTBEAT_SECONDS`: kare değişmese de bu sürede bir yeniden yollanır.
pub const HEARTBEAT: Duration = Duration::from_secs(30);
/// websockets `max_size` varsayılanı (gelen mesaj sınırı).
pub const MAX_IN: usize = 1 << 20;

/// web.py `UNAUTHORIZED_HTML` (bayt bayt).
pub const UNAUTHORIZED_HTML: &str =
    "<!doctype html><meta charset=utf-8><body style='font:14px monospace;padding:2rem'>\
401 &mdash; token eksik/yanlis. URL'ye <code>?token=...</code> ekleyin.<br>\
401 &mdash; token missing/invalid. Add <code>?token=...</code> to the URL.</body>";

/// web.py `_unauthorized()` (tek kullanıcı, `/v1/` dışı): 401 HTML.
pub fn unauthorized() -> RouteResponse {
    RouteResponse {
        status: 401,
        headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
        body: UNAUTHORIZED_HTML.as_bytes().to_vec(),
    }
}

/// Bilet ve WS uçlarının ortak bağlamı.
pub struct WsCfg {
    pub term: Arc<Term>,
    pub tickets: Arc<TicketStore>,
    /// `web.token` (dosyalı: her istekte yeniden okunur).
    pub token: Token,
    /// Python iç portu + ön kapı gizlisi: Python'un verdiği biletler (ör. `/api/ws-ticket` `force_proxy`deyken) buradan tüketilir.
    /// `None` ya da gizli yoksa Python biletleri tanınmaz (token yolu kalır).
    pub python: Option<(SocketAddr, Arc<FrontSecret>)>,
    pub poll: Duration,
    pub idle: Duration,
    pub heartbeat: Duration,
}

impl WsCfg {
    pub fn new(term: Arc<Term>, tickets: Arc<TicketStore>, token: Token) -> WsCfg {
        WsCfg {
            term,
            tickets,
            token,
            python: None,
            poll: POLL,
            idle: IDLE,
            heartbeat: HEARTBEAT,
        }
    }
}

fn q(raw: &str, k: &str) -> String {
    cops_auth::query_param(raw, k).unwrap_or_default()
}

/// Tek kullanıcı kimliği: bilet bu değere bağlanır (token'ın çerez özeti; token'ın kendisi depoda tutulmaz).
fn identity(t: &Token) -> Option<String> {
    t.cookie_value()
}

/// `secrets.token_urlsafe(24)`: 32 karakter base64url.
fn ticket_shaped(t: &str) -> bool {
    t.len() == 32
        && t.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Python'un iç ucunda tüketir: geçerli ve kimliksiz (tek kullanıcı) ya da `legacy` kimlikli bilet.
async fn python_consume(py: &(SocketAddr, Arc<FrontSecret>), ticket: &str) -> bool {
    let body = format!(
        "{{\"ticket\": {}}}",
        pyjson::dumps(&Json::Str(ticket.to_string()))
    );
    let Some(out) = cops_proxy::internal_post(
        py.0,
        &py.1,
        PY_CONSUME_PATH,
        body.into_bytes(),
        64 * 1024,
        Duration::from_secs(3),
    )
    .await
    else {
        return false;
    };
    let Ok(v) = Json::parse(&String::from_utf8_lossy(&out)) else {
        return false;
    };
    let valid = matches!(v.get("valid"), Some(Json::Bool(true)));
    let legacy = match v.get("principal") {
        None | Some(Json::Null) => true,
        Some(p) => matches!(p.get("kind"), Some(Json::Str(k)) if k == "legacy"),
    };
    if valid && !legacy {
        eprintln!("copsd: /ws/term: Python bileti kişiye bağlı (çok kullanıcı?): reddedildi");
    }
    valid && legacy
}

/// web.py `_authorized_ws`: bilet (Rust deposu, yoksa Python deposu) YA DA `web.token`. Bilet her durumda tüketilir.
pub async fn ws_authorized(cfg: &WsCfg, raw_query: &str, authorization: Option<&str>) -> bool {
    let snap = cfg.token.snapshot();
    if let Some(t) = cops_auth::query_param(raw_query, "ticket") {
        match cfg.tickets.consume(&t, Instant::now()) {
            Consumed::Valid(id) if identity(&snap).as_deref() == Some(id.as_str()) => return true,
            Consumed::Valid(_) | Consumed::Expired => {}
            Consumed::Missing => {
                // Kimlik denetiminden önceki tek iç çağrı: yalnız bilet biçimindeki değer Python'u meşgul edebilir.
                if let Some(py) = cfg.python.as_ref().filter(|_| ticket_shaped(&t)) {
                    if python_consume(py, &t).await {
                        return true;
                    }
                }
            }
        }
    }
    snap.authorized(raw_query, authorization)
}

/// websockets `ServerProtocol.accept` el sıkışma denetimi (GET varsayılır): `Connection` içinde `upgrade`, tek `Upgrade:
/// websocket`, tek `Sec-WebSocket-Key` (katı base64, 16 bayt), tek `Sec-WebSocket-Version: 13`. Geçerliyse anahtar.
pub fn handshake_key(view: &RequestView) -> Option<String> {
    let all = |n: &str| -> Vec<&str> {
        view.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(n))
            .map(|(_, v)| v.as_str())
            .collect()
    };
    let tokens = |n: &str| -> Vec<String> {
        all(n)
            .into_iter()
            .flat_map(|v| v.split(','))
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect()
    };
    if !tokens("connection").iter().any(|t| t == "upgrade") {
        return None;
    }
    if tokens("upgrade") != ["websocket"] {
        return None;
    }
    let one = |n: &str| {
        let v: Vec<&str> = all(n);
        (v.len() == 1).then(|| v[0].to_string())
    };
    if one("sec-websocket-version").as_deref() != Some("13") {
        return None;
    }
    let key = one("sec-websocket-key")?;
    let b = key.as_bytes();
    let b64 = |c: u8| c.is_ascii_alphanumeric() || c == b'+' || c == b'/';
    (b.len() == 24 && b[..22].iter().all(|c| b64(*c)) && &b[22..] == b"==").then_some(key)
}

/// web.py `_host_from_qs` yerel mi + imzalı iletim başlığı yok mu.
fn local_and_unsigned(view: &RequestView) -> bool {
    cops_ep_state::local_host(&view.raw_query)
        && !view
            .headers
            .iter()
            .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

/// `GET /ws/term` (yerel, varsayılan sıklık).
pub struct WsTermHook(pub Arc<WsCfg>);

impl UpgradeHook for WsTermHook {
    fn route(&self, view: &RequestView) -> bool {
        view.method == "GET"
            && view.path == WS_TERM_PATH
            && local_and_unsigned(view)
            && handshake_key(view).is_some()
    }

    fn prepare(&self, view: RequestView) -> BoxFut<'_, Upgrade> {
        Box::pin(async move {
            let cfg = &self.0;
            if !ws_authorized(cfg, &view.raw_query, view.header("authorization")).await {
                return Upgrade::Respond(unauthorized());
            }
            let raw = view.raw_query.clone();
            let name = cops_state::pycompat::strip(&q(&raw, "name")).to_string();
            let en = q(&raw, "lang") == "en";
            if name.is_empty() {
                let mut r = cops_ep_state::json_response(&err(en, Key::NameRequired, "", ""));
                r.status = 400;
                return Upgrade::Respond(r);
            }
            let Some(key) = handshake_key(&view) else {
                // `route` denetledi; buraya düşmez.
                return Upgrade::Respond(RouteResponse::error(400, "bad handshake"));
            };
            let accept =
                tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
            Upgrade::Accept {
                headers: vec![
                    ("Upgrade".into(), "websocket".into()),
                    ("Connection".into(), "Upgrade".into()),
                    ("Sec-WebSocket-Accept".into(), accept),
                ],
                session: Box::new(TermSession {
                    cfg: cfg.clone(),
                    name,
                    en,
                    lite: q(&raw, "lite") == "1",
                    viewport: q(&raw, "viewport") == "1",
                    interval: cops_auth::query_param(&raw, "interval")
                        .and_then(|v| parse_interval(&v)),
                }),
            }
        })
    }
}

struct TermSession {
    cfg: Arc<WsCfg>,
    name: String,
    en: bool,
    lite: bool,
    viewport: bool,
    /// `?interval=` (mirror): varsayılandan seyrek yoklama aralığı; yoksa `cfg.poll`.
    interval: Option<Duration>,
}

/// Python `float()` metni: kenar boşlukları, `_` yalnız iki rakam arasında, `inf`/`nan` dahil (sonlu değilse reddedilir).
fn py_float(raw: &str) -> Option<f64> {
    let t = raw.trim_matches(|c: char| c.is_whitespace());
    let b = t.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'_'
            && !(i > 0
                && b[i - 1].is_ascii_digit()
                && b.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            return None;
        }
    }
    let t = t.replace('_', "");
    // Rust `f64::from_str` "infinity"/"nan"i de kabul eder: sonlu denetimi aşağıda; ek yazımlar sonlu olmadığından fark etmez.
    t.parse::<f64>().ok()
}

/// `web_ws.parse_term_interval`: 0,1'e yuvarlanır (çift yuvarlama, Python `round`), en çok 5 sn; 0,2 sn ve altı/geçersiz = yok.
pub fn parse_interval(raw: &str) -> Option<Duration> {
    let v = py_float(raw)?;
    if !v.is_finite() {
        return None;
    }
    let v = ((v * 10.0).round_ties_even() / 10.0).min(MAX_INTERVAL);
    (v > 0.2).then(|| Duration::from_secs_f64(v))
}

/// `_term_poll_loop` tekilleştirme anahtarı: ok, text, cols, rows, error, history_size, alternate_screen, masked, mode,
/// urls, paths (yoksa/boşsa boş dizi).
fn dedup_key(p: &Json) -> String {
    let g = |k: &str| p.get(k).cloned().unwrap_or(Json::Null);
    let list = |k: &str| match p.get(k) {
        Some(Json::Array(a)) => Json::Array(a.clone()),
        _ => Json::Array(vec![]),
    };
    pyjson::dumps(&Json::Array(vec![
        g("ok"),
        g("text"),
        g("cols"),
        g("rows"),
        g("error"),
        g("history_size"),
        g("alternate_screen"),
        g("masked"),
        g("mode"),
        list("urls"),
        list("paths"),
    ]))
}

/// `_encode_term`: `{"type": "term", "data": payload}`.
pub fn encode_term(payload: Json) -> String {
    let mut m = cops_state::Map::new();
    m.insert("type".into(), Json::Str("term".into()));
    m.insert("data".into(), payload);
    pyjson::dumps(&Json::Object(m))
}

/// Okuma tarafının son durumu (Python `_reader_loop`: `pinged` + son bayt anı).
struct Liveness {
    last_rx: Instant,
    pinged: bool,
}

enum Rx {
    Alive,
    Closed,
}

async fn read_one(ws: &mut WebSocketStream<WsIo>, live: &mut Liveness) -> Rx {
    match ws.next().await {
        None | Some(Err(_)) => Rx::Closed,
        Some(Ok(_)) => {
            // İçerik işlenmez (Python da yalnız tüketir); Ping'e Pong ve Close'a yanıtı kütüphane üretir.
            live.last_rx = Instant::now();
            live.pinged = false;
            Rx::Alive
        }
    }
}

impl WsSession for TermSession {
    fn run(self: Box<Self>, io: WsIo) -> BoxFut<'static, ()> {
        Box::pin(async move {
            let conf = WebSocketConfig::default()
                .max_message_size(Some(MAX_IN))
                .max_frame_size(Some(MAX_IN));
            let mut ws = WebSocketStream::from_raw_socket(io, Role::Server, Some(conf)).await;
            let cfg = self.cfg.clone();
            let mut memo = LiteMemo::default();
            let mut last_key: Option<String> = None;
            let mut last_sent = Instant::now();
            let mut live = Liveness {
                last_rx: Instant::now(),
                pinged: false,
            };
            let mut warned = false;
            let mut burst_until = Instant::now();
            loop {
                let started = Instant::now();
                let (t, name, en, vp) =
                    (cfg.term.clone(), self.name.clone(), self.en, self.viewport);
                let fetched = tokio::task::spawn_blocking(move || {
                    crate::frame::term_output(&*t.probe, &t.tmux, &t.cache, &name, en, vp)
                })
                .await;
                let payload = match fetched.map_err(|e| e.to_string()).and_then(|r| r) {
                    Ok(p) => Some(p),
                    // Python: `fetch_fn` istisnası bu tick'i atlar, döngü sürer (bağlantı başına bir kez günlüğe).
                    Err(e) => {
                        if !warned {
                            warned = true;
                            eprintln!("copsd: /ws/term: kare alınamadı (tick atlandı): {e}");
                        }
                        None
                    }
                };
                if let Some(p) = payload {
                    let p = if self.lite {
                        crate::lite::to_lite_memo(p, &mut memo)
                    } else {
                        p
                    };
                    let key = dedup_key(&p);
                    let now = Instant::now();
                    if last_key.as_deref() != Some(key.as_str())
                        || now.duration_since(last_sent) >= cfg.heartbeat
                    {
                        if ws.send(Message::text(encode_term(p))).await.is_err() {
                            return;
                        }
                        last_key = Some(key);
                        last_sent = now;
                    }
                }
                let period = match self.interval {
                    Some(i) if Instant::now() >= burst_until => i,
                    _ => cfg.poll,
                };
                let deadline = tokio::time::Instant::from_std(started + period);
                loop {
                    let idle_at = tokio::time::Instant::from_std(live.last_rx + cfg.idle);
                    tokio::select! {
                        rx = read_one(&mut ws, &mut live) => {
                            if let Rx::Closed = rx {
                                return;
                            }
                        }
                        _ = tokio::time::sleep_until(idle_at) => {
                            if live.pinged {
                                return; // ping'den sonra da tam bir süre sessiz: yarı açık TCP
                            }
                            if ws.send(Message::Ping(Vec::new().into())).await.is_err() {
                                return;
                            }
                            live.pinged = true;
                            live.last_rx = Instant::now();
                        }
                        _ = tokio::time::sleep_until(deadline) => break,
                        // C2: yazma ucu girdiyi pane'e iletti: bekleme süresini doldurmadan hemen yokla
                        _ = cfg.term.activity().notified() => {
                            burst_until = Instant::now() + WAKE_BURST;
                            break;
                        }
                    }
                }
            }
        })
    }
}

/// `POST /api/ws-ticket` (tek kullanıcı): `web.token` ister; `{"ok": true, "ticket": ..., "ttl": 30}`.
pub struct TicketHook(pub Arc<WsCfg>);

/// Python gövdeyi okumaz; Rust en çok bu kadarını okuyup atar.
const TICKET_BODY_LIMIT: usize = 64 * 1024;

impl RouteHook for TicketHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == WS_TICKET_PATH && local_and_unsigned_headers(view))
            .then_some(TICKET_BODY_LIMIT)
    }

    fn handle(&self, req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async move {
            let snap = self.0.token.snapshot();
            if !snap.authorized(&req.view.raw_query, req.view.header("authorization")) {
                return unauthorized();
            }
            let issued = identity(&snap).and_then(|id| self.0.tickets.issue(&id, Instant::now()));
            let Some(t) = issued else {
                eprintln!("copsd: /api/ws-ticket: bilet üretilemedi");
                return RouteResponse::error(500, "internal error");
            };
            let mut m = cops_state::Map::new();
            m.insert("ok".into(), Json::Bool(true));
            m.insert("ticket".into(), Json::Str(t));
            m.insert("ttl".into(), Json::Int(TTL.as_secs() as i64));
            cops_ep_state::json_response(&Json::Object(m))
        })
    }
}

/// İmzalı iletim başlığı yok (`/api/ws-ticket`te `host` sorgusu anlamsız: Python yok sayar).
fn local_and_unsigned_headers(view: &RequestView) -> bool {
    !view
        .headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(q: &str, h: &[(&str, &str)]) -> RequestView {
        RequestView {
            method: "GET".into(),
            path: WS_TERM_PATH.into(),
            raw_query: q.into(),
            headers: h
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            client_ip: std::net::IpAddr::from([127, 0, 0, 1]),
            peer_loopback: true,
        }
    }

    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

    fn hs() -> Vec<(&'static str, &'static str)> {
        vec![
            ("connection", "keep-alive, Upgrade"),
            ("upgrade", "WebSocket"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", KEY),
        ]
    }

    #[test]
    fn handshake_validation_like_websockets() {
        assert_eq!(handshake_key(&view("", &hs())).as_deref(), Some(KEY));
        let without = |drop: &str| {
            let h: Vec<_> = hs().into_iter().filter(|(k, _)| *k != drop).collect();
            handshake_key(&view("", &h))
        };
        for k in [
            "connection",
            "upgrade",
            "sec-websocket-version",
            "sec-websocket-key",
        ] {
            assert_eq!(without(k), None, "{k}");
        }
        let with = |k: &'static str, v: &'static str| {
            let mut h: Vec<_> = hs().into_iter().filter(|(n, _)| *n != k).collect();
            h.push((k, v));
            handshake_key(&view("", &h))
        };
        assert_eq!(with("sec-websocket-version", "8"), None);
        assert_eq!(with("upgrade", "websocket, h2c"), None);
        assert_eq!(with("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ"), None);
        assert_eq!(with("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZ*=="), None);
        let mut two = hs();
        two.push(("sec-websocket-key", KEY));
        assert_eq!(handshake_key(&view("", &two)), None, "iki anahtar");
    }

    #[test]
    fn remote_signed_interval_and_plain_get_go_to_python() {
        let term = Term::new(
            Box::new(crate::NoSessions),
            cops_tmux::Tmux::with_socket("cxws-unused"),
        );
        let tickets = Arc::new(TicketStore::new());
        let h = WsTermHook(Arc::new(WsCfg::new(term, tickets, Token::new("t"))));
        assert!(h.route(&view("name=a", &hs())));
        assert!(h.route(&view("name=a&host=local&interval=", &hs())));
        assert!(
            h.route(&view("name=a&interval=1", &hs())),
            "mirror artık Rust'ta (C2b)"
        );
        assert!(!h.route(&view("name=a&host=node_b", &hs())));
        assert!(h.route(&view("name=a&interval=0.1", &hs())));
        let mut signed = hs();
        signed.push(("x-cops-fwd-sig", "1"));
        assert!(!h.route(&view("name=a", &signed)));
        assert!(!h.route(&view("name=a", &[])), "yükseltmesiz GET");
    }

    #[test]
    fn interval_parsing_like_python() {
        let ms = |s: &str| parse_interval(s).map(|d| d.as_millis());
        assert_eq!(ms("1"), Some(1000));
        assert_eq!(ms(" 2.54 "), Some(2500));
        assert_eq!(ms("0.2"), None);
        assert_eq!(ms("0.15"), None, "0,1'e yuvarlanır: 0,2 = varsayılan");
        assert_eq!(ms("0.35"), Some(400), "3.5 -> çift yuvarlama 4");
        assert_eq!(ms("0.25"), None, "2.5 -> 2 (Python round): 0,2");
        assert_eq!(ms("99"), Some(5000));
        assert_eq!(ms("1_0"), Some(5000));
        assert_eq!(ms("1e0"), Some(1000));
        for bad in ["", "x", "nan", "inf", "-1", "1__0", "_1", "1_", "1_.5"] {
            assert_eq!(ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn frame_encoding_and_dedup_key() {
        let p = crate::lite::obj(vec![
            ("ok", Json::Bool(true)),
            ("text", Json::Str("ç".into())),
        ]);
        assert_eq!(
            encode_term(p.clone()),
            "{\"type\": \"term\", \"data\": {\"ok\": true, \"text\": \"\\u00e7\"}}"
        );
        let with_urls = crate::lite::obj(vec![
            ("ok", Json::Bool(true)),
            ("text", Json::Str("ç".into())),
            ("urls", Json::Array(vec![])),
        ]);
        assert_eq!(dedup_key(&p), dedup_key(&with_urls), "boş liste = yok");
        assert_eq!(
            dedup_key(&p),
            "[true, \"\\u00e7\", null, null, null, null, null, null, null, [], []]"
        );
    }
}
