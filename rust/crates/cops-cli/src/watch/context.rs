//! `watch.py` `context_text_from_facts` + `ContextClient` (bağlam doluluğu rozeti, 20 sn'de bir `/api/session/facts`).
//! Python GERÇEK işlevleriyle parite (`tests/watch_context_parity.rs`). Gerçek HTTP `HttpGet` kapısının arkasında (YAZILMADI).
//! Bilinçli sınır: belirteç sayıları i64/u64 aralığında (Python büyük tamsayıyı da tam böler; burada f64'e yuvarlanır).
use super::transport::{urlencode, HttpGet, TransportError, HTTP_TIMEOUT_SECONDS};
use serde_json::Value;
use std::cell::Cell;

pub const INTERVAL_SECONDS: f64 = 20.0;
pub const STALE_SECONDS: f64 = 600.0;

/// Python `isinstance(x, int) and not bool`: JSON tamsayı (ondalık/bool/null değil).
fn py_int(v: Option<&Value>) -> Option<f64> {
    let n = v?.as_number()?;
    if let Some(i) = n.as_i64() {
        Some(i as f64)
    } else {
        n.as_u64().map(|u| u as f64)
    }
}

/// Python `round(x)` (yarım çifte): `f64::round_ties_even`.
fn pround(x: f64) -> i64 {
    x.round_ties_even() as i64
}

pub fn context_text_from_facts(data: &Value, session: &str) -> String {
    let f = match data
        .get("sessions")
        .and_then(Value::as_object)
        .and_then(|s| s.get(session))
        .and_then(Value::as_object)
    {
        Some(f) => f,
        None => return String::new(),
    };
    let tokens = match py_int(f.get("context_tokens")) {
        Some(t) if t > 0.0 => t,
        _ => return String::new(),
    };
    match py_int(f.get("context_warn")) {
        Some(w) if w > 0.0 => format!(
            "ctx {}K/{}K %{}",
            pround(tokens / 1000.0),
            pround(w / 1000.0),
            pround(tokens * 100.0 / w).min(100)
        ),
        _ => format!("ctx {}K", pround(tokens / 1000.0)),
    }
}

pub struct ContextClient<'a> {
    url: String,
    session: String,
    http: &'a dyn HttpGet,
    token: &'a dyn Fn() -> Result<String, TransportError>,
    clock: &'a dyn Fn() -> f64,
    last_ok: Cell<Option<f64>>,
}

impl<'a> ContextClient<'a> {
    pub fn new(
        port: u16,
        host: &str,
        session: &str,
        http: &'a dyn HttpGet,
        token: &'a dyn Fn() -> Result<String, TransportError>,
        clock: &'a dyn Fn() -> f64,
    ) -> Self {
        Self {
            url: format!(
                "http://127.0.0.1:{port}/api/session/facts?{}",
                urlencode(&[("names", session), ("host", host)])
            ),
            session: session.into(),
            http,
            token,
            clock,
            last_ok: Cell::new(None),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// `fetch_once`: hiçbir hata yayılmaz; başarısızlıkta `context_text` dokunulmaz.
    pub fn fetch_once(&self, context_text: &mut String) {
        let Ok(tok) = (self.token)() else { return };
        let Ok(body) = self.http.get(&self.url, &tok, HTTP_TIMEOUT_SECONDS) else {
            return;
        };
        let Ok(data) = serde_json::from_slice::<Value>(&body) else {
            return;
        };
        let text = context_text_from_facts(&data, &self.session);
        let now = (self.clock)();
        if !text.is_empty() {
            *context_text = text;
            self.last_ok.set(Some(now));
            return;
        }
        let closed = data
            .get("sessions")
            .and_then(Value::as_object)
            .and_then(|s| s.get(&self.session))
            .and_then(Value::as_object)
            .and_then(|f| f.get("running"))
            == Some(&Value::Bool(false));
        let stale = match self.last_ok.get() {
            None => true,
            Some(t) => now - t > STALE_SECONDS,
        };
        if closed || stale {
            context_text.clear();
        }
    }

    /// `run`: durdurulana dek yokla; `wait` Python `stop.wait(INTERVAL)`.
    pub fn run(&self, stop: &dyn Fn() -> bool, wait: &dyn Fn(f64), context_text: &mut String) {
        while !stop() {
            self.fetch_once(context_text);
            wait(INTERVAL_SECONDS);
        }
    }
}
