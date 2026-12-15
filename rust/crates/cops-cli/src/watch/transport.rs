//! `watch.py` taşıyıcıları: `read_token`, sorgu dizeleri, `/ws/term` zarfı, `WsTransport` ve `RestTransport` mantığı.
//! Dış dünya (HTTP GET, WS bağlantısı, saat, uyku) trait/closure arkasında; Python ile birebir (tests/watch_transport_parity.rs).
//! Gerçek `tungstenite` bağlayıcısı bu dilimde YOK (`WsConnect` gerçek uygulaması sonraki dilim).
use super::size::NetErr;
use serde_json::Value;
use std::path::Path;

pub const HTTP_TIMEOUT_SECONDS: f64 = 20.0;
pub const REST_LIVE_INTERVAL_SECONDS: f64 = 1.0;
pub const REST_WAITING_INTERVAL_SECONDS: f64 = 5.0;
pub const WS_SILENCE_SECONDS: f64 = 75.0;
pub const WS_MAX_MESSAGE_BYTES: u64 = 16 * 1024 * 1024;
pub const WS_POLL_INTERVAL_SECONDS: f64 = 1.0;
pub const WS_CLOSE_TIMEOUT_SECONDS: f64 = 1.0;

/// Python `TransportError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportError {
    pub detail: String,
    pub auth: bool,
}

impl TransportError {
    pub fn new(detail: impl Into<String>, auth: bool) -> Self {
        Self {
            detail: detail.into(),
            auth,
        }
    }
}

/// `read_token(path)`.
pub fn read_token(path: &Path) -> Result<String, TransportError> {
    let p = path.display();
    match std::fs::read_to_string(path) {
        Err(e) => {
            let msg = match e.raw_os_error() {
                Some(n) => {
                    let s = std::io::Error::from_raw_os_error(n).to_string();
                    s.split(" (os error").next().unwrap_or(&s).to_string()
                }
                None => e.to_string(),
            };
            Err(TransportError::new(
                format!("{p} okunamadı: {msg} (panel bu kullanıcıyla hiç çalıştı mı?)"),
                true,
            ))
        }
        Ok(t) if t.trim_matches(super::text::py_space).is_empty() => {
            Err(TransportError::new(format!("{p} boş"), true))
        }
        Ok(t) => Ok(t.trim_matches(super::text::py_space).to_string()),
    }
}

/// `urllib.parse.urlencode` (quote_plus): harf/rakam/`_.-~` aynen, boşluk `+`, gerisi %XX (UTF-8).
fn quote_plus(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                o.push(b as char)
            }
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub(super) fn urlencode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn query(host: &str, name: &str) -> String {
    urlencode(&[
        ("name", name),
        ("host", host),
        ("lang", "en"),
        ("lite", "1"),
        ("viewport", "1"),
    ])
}

/// Python `f"{x:g}"` (yalnız bu sabit için yeterli: tam sayı değerli ondalık).
fn fmt_g(x: f64) -> String {
    if x == x.trunc() {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

pub fn ws_query(host: &str, name: &str) -> String {
    let iv = fmt_g(WS_POLL_INTERVAL_SECONDS);
    urlencode(&[
        ("name", name),
        ("host", host),
        ("lang", "en"),
        ("lite", "1"),
        ("viewport", "1"),
        ("interval", &iv),
    ])
}

/// `_parse_term_message`: `{"type":"term","data":{...}}` -> data.
pub fn parse_term_message(raw: &[u8]) -> Option<Value> {
    let msg: Value = serde_json::from_slice(raw).ok()?;
    let o = msg.as_object()?;
    if o.get("type").and_then(Value::as_str) == Some("term") {
        if let Some(d) = o.get("data").filter(|d| d.is_object()) {
            return Some(d.clone());
        }
    }
    None
}

/// WS istisnası (Python istisna nesnesinin ilgili alanları).
#[derive(Debug, Clone)]
pub struct WsExc {
    /// `response.status_code` ya da `status_code` (0/None = yok)
    pub status: Option<i64>,
    pub type_name: String,
    pub msg: String,
}

pub fn ws_error(e: &WsExc) -> TransportError {
    match e.status.filter(|s| *s != 0) {
        Some(s @ (401 | 403)) => {
            TransportError::new(format!("http {s}: web.token bu panelle eşleşmiyor"), true)
        }
        Some(s) => TransportError::new(format!("ws el sıkışması http {s}"), false),
        None if e.msg.is_empty() => TransportError::new(e.type_name.clone(), false),
        None => TransportError::new(format!("{}: {}", e.type_name, e.msg), false),
    }
}

/// `recv` sonucu: mesaj, `TimeoutError` ya da hata.
pub enum Recv {
    Msg(Vec<u8>),
    Timeout,
    Err(WsExc),
}

pub trait WsConn {
    fn recv(&mut self, timeout: f64) -> Recv;
    fn close(&mut self);
}

/// Bağlantı kurucu: Python `connect(url, additional_headers, open_timeout, close_timeout, max_size, ping_interval)`.
pub trait WsConnect {
    fn connect(&self, url: &str, auth_header: &str) -> Result<Box<dyn WsConn>, WsExc>;
}

pub struct WsTransport<'a> {
    pub url: String,
    connect: &'a dyn WsConnect,
    token: &'a dyn Fn() -> Result<String, TransportError>,
    clock: &'a dyn Fn() -> f64,
}

impl<'a> WsTransport<'a> {
    pub fn new(
        port: u16,
        host: &str,
        session: &str,
        connect: &'a dyn WsConnect,
        token: &'a dyn Fn() -> Result<String, TransportError>,
        clock: &'a dyn Fn() -> f64,
    ) -> Self {
        Self {
            url: format!("ws://127.0.0.1:{port}/ws/term?{}", ws_query(host, session)),
            connect,
            token,
            clock,
        }
    }

    /// `frames()` üreteci: her öğe `on_item`e verilir (kare ya da sessiz tick = None). `stop` her döngü başında okunur.
    pub fn run(
        &self,
        stop: &dyn Fn() -> bool,
        tick: &dyn Fn() -> f64,
        on_item: &mut dyn FnMut(Option<Value>),
    ) -> Result<(), TransportError> {
        let tok = (self.token)()?;
        let mut conn = self
            .connect
            .connect(&self.url, &format!("Bearer {tok}"))
            .map_err(|e| ws_error(&e))?;
        let mut last_rx = (self.clock)();
        let res = (|| {
            while !stop() {
                match conn.recv(tick()) {
                    Recv::Timeout => {
                        if (self.clock)() - last_rx > WS_SILENCE_SECONDS {
                            return Err(TransportError::new(
                                format!("sunucudan {WS_SILENCE_SECONDS:.0} sn ses yok"),
                                false,
                            ));
                        }
                        on_item(None);
                    }
                    Recv::Err(e) => return Err(ws_error(&e)),
                    Recv::Msg(raw) => {
                        last_rx = (self.clock)();
                        on_item(parse_term_message(&raw));
                    }
                }
            }
            Ok(())
        })();
        conn.close();
        res
    }
}

/// REST yanıtı için kapı: GET + Bearer; başarıda gövde.
pub trait HttpGet {
    fn get(&self, url: &str, token: &str, timeout: f64) -> Result<Vec<u8>, NetErr>;
}

pub struct RestTransport<'a> {
    pub url: String,
    port: u16,
    http: &'a dyn HttpGet,
    token: &'a dyn Fn() -> Result<String, TransportError>,
    clock: &'a dyn Fn() -> f64,
    sleep: &'a dyn Fn(f64),
}

impl<'a> RestTransport<'a> {
    pub fn new(
        port: u16,
        host: &str,
        session: &str,
        http: &'a dyn HttpGet,
        token: &'a dyn Fn() -> Result<String, TransportError>,
        clock: &'a dyn Fn() -> f64,
        sleep: &'a dyn Fn(f64),
    ) -> Self {
        Self {
            url: format!(
                "http://127.0.0.1:{port}/api/term/output?{}",
                query(host, session)
            ),
            port,
            http,
            token,
            clock,
            sleep,
        }
    }

    pub fn fetch(&self) -> Result<Value, TransportError> {
        let tok = (self.token)()?;
        let body = match self.http.get(&self.url, &tok, HTTP_TIMEOUT_SECONDS) {
            Ok(b) => b,
            Err(NetErr::Http(c @ (401 | 403))) => {
                return Err(TransportError::new(
                    format!(
                        "http {c}: web.token {} portundaki panelle eşleşmiyor",
                        self.port
                    ),
                    true,
                ))
            }
            Err(NetErr::Http(c)) => return Err(TransportError::new(format!("http {c}"), false)),
            Err(NetErr::Other(m)) => return Err(TransportError::new(m, false)),
        };
        let frame: Value = serde_json::from_slice(&body)
            .map_err(|_| TransportError::new("panel JSON olmayan yanıt verdi", false))?;
        if !frame.is_object() {
            return Err(TransportError::new("panel beklenmeyen yanıt verdi", false));
        }
        Ok(frame)
    }

    pub fn run(
        &self,
        stop: &dyn Fn() -> bool,
        tick: &dyn Fn() -> f64,
        on_item: &mut dyn FnMut(Option<Value>),
    ) -> Result<(), TransportError> {
        while !stop() {
            let started = (self.clock)();
            let frame = self.fetch()?;
            let interval = if frame.get("ok").is_some_and(super::text::truthy) {
                REST_LIVE_INTERVAL_SECONDS
            } else {
                REST_WAITING_INTERVAL_SECONDS
            };
            on_item(Some(frame));
            while !stop() && (self.clock)() - started < interval {
                (self.sleep)(tick());
                on_item(None);
            }
        }
        Ok(())
    }
}
