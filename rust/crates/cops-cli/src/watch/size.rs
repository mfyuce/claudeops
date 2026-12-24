//! `watch.SizeFollower`: mirror penceresi elle büyütülünce uzak pane'i de o boyuta getirir. Durum makinesi + yanıt yorumu.
//! Python sözleşmesi birebir (docs: watch.py `SizeFollower`); iş parçacığı Rust'ta çağıranın işidir: `observe` ateşlenecek
//! boyutu döndürür, çağıran (arka plan iş parçacığı) `send`i çalıştırır.
use std::sync::Mutex;

/// HTTP hatası sınıfları (Python `urllib.error`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetErr {
    /// `HTTPError.code`
    Http(u16),
    /// `URLError.reason` / `OSError` / `TimeoutError` metni
    Other(String),
}

/// Panelle konuşan kapı (gerçek uygulama `sys::LoopbackPanel`).
pub trait Panel: Send + Sync {
    /// Token dosyasını okur; hata = `TransportError.detail`.
    fn token(&self) -> Result<String, String>;
    /// `POST http://127.0.0.1:<port>/api/term/resize`; başarıda yanıt gövdesi.
    fn post_resize(&self, token: &str, body: &str) -> Result<Vec<u8>, NetErr>;
}

/// Gönderilecek gövde ek alanları.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    Size { cols: i64, rows: i64 },
    Release,
}

/// Python `json.dumps` (ensure_ascii) dize biçimi.
pub fn py_json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\u{8}' => o.push_str("\\b"),
            '\u{c}' => o.push_str("\\f"),
            c if (0x20..=0x7e).contains(&(c as u32)) => o.push(c),
            c => {
                let mut b = [0u16; 2];
                for u in c.encode_utf16(&mut b) {
                    o.push_str(&format!("\\u{u:04x}"));
                }
            }
        }
    }
    o.push('"');
    o
}

/// Python `json.dumps({"name", "host", "lang": "en", **extra})`.
pub fn body_json(name: &str, host: &str, extra: Extra) -> String {
    let tail = match extra {
        Extra::Size { cols, rows } => format!("\"cols\": {cols}, \"rows\": {rows}"),
        Extra::Release => "\"release\": true".to_string(),
    };
    format!(
        "{{\"name\": {}, \"host\": {}, \"lang\": \"en\", {tail}}}",
        py_json_str(name),
        py_json_str(host)
    )
}

fn truthy(v: &serde_json::Value) -> bool {
    use serde_json::Value::*;
    match v {
        Null => false,
        Bool(b) => *b,
        Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        String(s) => !s.is_empty(),
        Array(a) => !a.is_empty(),
        Object(o) => !o.is_empty(),
    }
}

/// `SizeFollower._post` yanıt yorumu (Python ile aynı metinler).
pub fn interpret(reply: Result<Vec<u8>, NetErr>) -> (bool, String) {
    let raw = match reply {
        Ok(r) => r,
        Err(NetErr::Http(c)) => return (false, format!("http {c}")),
        Err(NetErr::Other(m)) => return (false, m),
    };
    let data: serde_json::Value = match serde_json::from_slice(&raw) {
        Ok(d) => d,
        Err(_) => return (false, "panel JSON olmayan yanıt verdi".into()),
    };
    if let Some(o) = data.as_object() {
        if o.get("ok").is_some_and(truthy) {
            return (true, String::new());
        }
        if let Some(e) = o.get("error").filter(|e| truthy(e)) {
            return (
                false,
                match e {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                },
            );
        }
    }
    (false, "panel reddetti".into())
}

/// Geçici arızada yeniden deneme beklemesi (sn) ve art arda arıza tavanı (Python `SizeFollower`).
const RETRY_AFTER_SECONDS: f64 = 5.0;
const MAX_TRANSIENT_FAILURES: u32 = 5;

/// Geçici arıza mı (taşıma, 5xx, bozuk yanıt); kesin ret (bağlı istemci, 4xx) değil.
fn transient(reply: &Result<Vec<u8>, NetErr>) -> bool {
    match reply {
        Ok(raw) => serde_json::from_slice::<serde_json::Value>(raw).is_err(),
        Err(NetErr::Http(c)) => *c >= 500,
        Err(NetErr::Other(_)) => true,
    }
}

#[derive(Default)]
struct State {
    /// art arda geçici başarısızlık
    fails: u32,
    retry_at: f64,
    candidate: Option<(i64, i64)>,
    since: f64,
    last_sent: Option<(i64, i64)>,
    inflight: bool,
    disabled: bool,
    sent_any: bool,
    last_error: String,
}

/// Bkz. modül belgesi.
pub struct SizeFollower<'a> {
    host: String,
    session: String,
    delay: f64,
    panel: &'a dyn Panel,
    clock: &'a (dyn Fn() -> f64 + Sync),
    st: Mutex<State>,
}

/// Dışarıdan okunan durum görüntüsü (testler).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub disabled: bool,
    pub sent_any: bool,
    pub last_error: String,
    pub candidate: Option<(i64, i64)>,
    pub last_sent: Option<(i64, i64)>,
    pub inflight: bool,
}

impl<'a> SizeFollower<'a> {
    pub fn new(
        host: &str,
        session: &str,
        delay: f64,
        panel: &'a dyn Panel,
        clock: &'a (dyn Fn() -> f64 + Sync),
    ) -> Self {
        Self {
            host: host.into(),
            session: session.into(),
            delay,
            panel,
            clock,
            st: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `window`: (sütun, satır); `expected`: pane boyutu + 1 çubuk satırı (None = henüz kare yok).
    /// Ateşlenecek boyutu döndürür: çağıran `send(want)` çalıştırmalı.
    pub fn observe(&self, window: (i64, i64), expected: Option<(i64, i64)>) -> Option<(i64, i64)> {
        let mut s = self.lock();
        if s.disabled {
            return None;
        }
        let expected = expected?;
        if (self.clock)() < s.retry_at {
            return None;
        }
        let want = (window.0, window.1 - 1);
        if window == expected || Some(want) == s.last_sent {
            s.candidate = None;
            return None;
        }
        if Some(want) != s.candidate {
            s.candidate = Some(want);
            s.since = (self.clock)();
            return None;
        }
        if (self.clock)() - s.since >= self.delay && !s.inflight {
            s.inflight = true;
            return Some(want);
        }
        None
    }

    /// (başarı, hata metni, geçici arıza mı). Token okunamaması geçici sayılmaz.
    fn post(&self, extra: Extra) -> (bool, String, bool) {
        let token = match self.panel.token() {
            Ok(t) => t,
            Err(d) => return (false, d, false),
        };
        let body = body_json(&self.session, &self.host, extra);
        let reply = self.panel.post_resize(&token, &body);
        let temporary = transient(&reply);
        let (ok, err) = interpret(reply);
        (ok, err, !ok && temporary)
    }

    /// `_send`: arka plan iş parçacığında çalışır.
    pub fn send(&self, want: (i64, i64)) {
        let (ok, err, temporary) = self.post(Extra::Size {
            cols: want.0,
            rows: want.1,
        });
        let mut s = self.lock();
        s.inflight = false;
        if ok {
            s.last_sent = Some(want);
            s.sent_any = true;
            s.candidate = None;
            s.fails = 0;
        } else {
            s.last_error = err;
            s.fails += 1;
            if temporary && s.fails < MAX_TRANSIENT_FAILURES {
                // pencere ömrü boyunca kapatma: bir süre sonra aynı boyutu yeniden dene
                s.retry_at = (self.clock)() + RETRY_AFTER_SECONDS;
                s.candidate = None;
            } else {
                s.disabled = true;
            }
        }
    }

    /// Çıkışta elle boyutu geri alır (yalnız bir kez boyut yollandıysa); hata yutulur.
    pub fn release(&self) {
        if !self.lock().sent_any {
            return;
        }
        let _ = self.post(Extra::Release);
    }

    pub fn view(&self) -> View {
        let s = self.lock();
        View {
            disabled: s.disabled,
            sent_any: s.sent_any,
            last_error: s.last_error.clone(),
            candidate: s.candidate,
            last_sent: s.last_sent,
            inflight: s.inflight,
        }
    }
}
