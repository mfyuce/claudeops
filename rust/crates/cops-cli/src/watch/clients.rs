//! `watch.py` arka plan istemcileri: `InputSender` (sıralı POST), `HistoryClient` (en son istek kazanır GET),
//! `ActionRunner` (tek eylem, kilitli). Parite `tests/watch_clients_parity.rs` (+ `py_watch_clients_oracle.py`): Python GERÇEK
//! sınıflar sahte HTTP/kilit/eylem ile, iş parçacıklı davranış (sıra, en-son-kazanır, meşgul, kapanış beklemesi) dahil.
//! Dış dünya: `HttpPost`/`HttpGet` (gerçek loopback uygulaması YAZILMADI), `ActionLockT`, eylem kapanışı (`window_actions.run_action`
//! ayrı dilim: burada enjekte edilir). Bilinçli sınırlar: iş parçacığı içi beklenmeyen panik Python'daki "iç hata: <tür>" yoluna
//! DÜŞMEZ (Rust'ta hata değer olarak taşınır; eylem kapanışı `Err(tür)` ile bunu taklit eder); `diag_log` yazımı yok.
use super::input::{by_id, ActResult, Actions, History, Sender};
use super::size::NetErr;
use super::text::{py_repr, truthy};
use super::transport::{urlencode, HttpGet, TransportError, HTTP_TIMEOUT_SECONDS};
use serde_json::Value;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// `InputSender` POST gövdesinin `Content-Type`ı (gerçek `HttpPost` uygulaması bunu gönderir).
pub const POST_CONTENT_TYPE: &str = "application/json";

pub type TokenFn = Arc<dyn Fn() -> Result<String, TransportError> + Send + Sync>;

pub trait HttpPost: Send + Sync {
    fn post(&self, url: &str, token: &str, body: &[u8], timeout: f64) -> Result<Vec<u8>, NetErr>;
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Python `json.dumps` dizesi (`ensure_ascii=True`).
fn dumps_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if (' '..='~').contains(&c) => out.push(c),
            c => {
                let mut u = [0u16; 2];
                for x in c.encode_utf16(&mut u) {
                    out.push_str(&format!("\\u{x:04x}"));
                }
            }
        }
    }
    out.push('"');
}

/// Python `json.dumps({k: str, ...})`: düz dize alanlı, sıralı gövde.
pub fn dumps_flat(fields: &[(&str, &str)]) -> String {
    let mut o = String::from("{");
    for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
            o.push_str(", ");
        }
        dumps_str(k, &mut o);
        o.push_str(": ");
        dumps_str(v, &mut o);
    }
    o.push('}');
    o
}

/// Python `str(x)` (JSON'dan gelen değerler için).
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => py_repr_value(other),
    }
}

pub fn py_repr_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => py_repr(s),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(py_repr_value).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", py_repr(k), py_repr_value(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn error_text(data: &Value) -> String {
    match data
        .as_object()
        .and_then(|o| o.get("error"))
        .filter(|e| truthy(e))
    {
        Some(e) => py_str(e),
        None => "panel reddetti".into(),
    }
}

/// Python `isinstance(x, int)` (bool dahil).
fn loose_int(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(_)) => true,
        Some(n @ Value::Number(_)) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn auth_msg(code: u16, port: u16) -> String {
    format!("http {code}: web.token {port} portundaki panelle eşleşmiyor")
}

// ── InputSender ──

pub const MAX_ATTEMPTS: u32 = 3;
pub const SEND_TIMEOUT_SECONDS: f64 = 45.0;

fn endpoint(kind: &str) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        "text" => ("/api/term/input", "text"),
        "key" => ("/api/term/key", "key"),
        "raw" => ("/api/term/raw", "data"),
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostOutcome {
    pub ok: bool,
    pub err: String,
    pub transport_failed: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn post_once(
    port: u16,
    host: &str,
    session: &str,
    token: &TokenFn,
    http: &dyn HttpPost,
    kind: &str,
    payload: &str,
    input_id: &str,
) -> PostOutcome {
    let fail = |err: String, tf: bool| PostOutcome {
        ok: false,
        err,
        transport_failed: tf,
    };
    let Some((path, field)) = endpoint(kind) else {
        return fail(format!("bilinmeyen girdi türü: {kind:?}"), false);
    };
    let tok = match token() {
        Ok(t) => t,
        Err(e) => return fail(e.detail, false),
    };
    let mut fields = vec![
        ("name", session),
        ("host", host),
        (field, payload),
        ("lang", "en"),
    ];
    if !input_id.is_empty() {
        fields.push(("input_id", input_id));
    }
    let body = dumps_flat(&fields);
    let url = format!("http://127.0.0.1:{port}{path}");
    let raw = match http.post(&url, &tok, body.as_bytes(), SEND_TIMEOUT_SECONDS) {
        Ok(r) => r,
        Err(NetErr::Http(c @ (401 | 403))) => return fail(auth_msg(c, port), false),
        Err(NetErr::Http(c)) => return fail(format!("http {c}"), false),
        Err(NetErr::Other(m)) => return fail(m, true),
    };
    let Ok(data) = serde_json::from_slice::<Value>(&raw) else {
        return fail("panel JSON olmayan yanıt verdi".into(), false);
    };
    if data.get("ok").is_some_and(truthy) && data.is_object() {
        return PostOutcome {
            ok: true,
            err: String::new(),
            transport_failed: false,
        };
    }
    fail(error_text(&data), false)
}

struct SenderState {
    results: Vec<(u64, String, bool, String)>,
    seq: u64,
    inflight: u64,
}

pub struct InputSender {
    port: u16,
    host: String,
    session: String,
    token: TokenFn,
    http: Arc<dyn HttpPost>,
    new_id: Arc<dyn Fn() -> String + Send + Sync>,
    st: Arc<Mutex<SenderState>>,
    tx: Option<mpsc::Sender<Option<(u64, String, String)>>>,
    thread: Option<JoinHandle<()>>,
    finished: Arc<(Mutex<bool>, Condvar)>,
}

impl InputSender {
    pub fn new(
        port: u16,
        host: &str,
        session: &str,
        token: TokenFn,
        http: Arc<dyn HttpPost>,
        new_id: Arc<dyn Fn() -> String + Send + Sync>,
    ) -> Self {
        Self {
            port,
            host: host.into(),
            session: session.into(),
            token,
            http,
            new_id,
            st: Arc::new(Mutex::new(SenderState {
                results: vec![],
                seq: 0,
                inflight: 0,
            })),
            tx: None,
            thread: None,
            finished: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    pub fn try_submit(&mut self, kind: &str, payload: &str) -> Result<u64, String> {
        if endpoint(kind).is_none() {
            return Err(format!("bilinmeyen girdi türü: {kind:?}"));
        }
        let seq = {
            let mut st = lock(&self.st);
            st.seq += 1;
            st.inflight += 1;
            st.seq
        };
        if self.thread.is_none() {
            let (tx, rx) = mpsc::channel::<Option<(u64, String, String)>>();
            self.tx = Some(tx);
            let (port, host, session) = (self.port, self.host.clone(), self.session.clone());
            let (token, http, new_id) =
                (self.token.clone(), self.http.clone(), self.new_id.clone());
            let (st, fin) = (self.st.clone(), self.finished.clone());
            self.thread = Some(std::thread::spawn(move || {
                while let Ok(Some((seq, kind, payload))) = rx.recv() {
                    let input_id = new_id();
                    let mut out = PostOutcome {
                        ok: false,
                        err: String::new(),
                        transport_failed: false,
                    };
                    for _ in 0..MAX_ATTEMPTS {
                        out = post_once(
                            port,
                            &host,
                            &session,
                            &token,
                            http.as_ref(),
                            &kind,
                            &payload,
                            &input_id,
                        );
                        if out.ok || !out.transport_failed {
                            break;
                        }
                    }
                    let mut s = lock(&st);
                    s.inflight -= 1;
                    s.results.push((seq, kind, out.ok, out.err));
                }
                *lock(&fin.0) = true;
                fin.1.notify_all();
            }));
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(Some((seq, kind.into(), payload.into())));
        }
        Ok(seq)
    }

    pub fn inflight(&self) -> u64 {
        lock(&self.st).inflight
    }

    /// Bekleyen gönderimleri bitirir (en çok `wait` sn).
    pub fn close_wait(&mut self, wait: f64) {
        let Some(tx) = self.tx.take() else { return };
        let _ = tx.send(None);
        let deadline = Instant::now() + Duration::from_secs_f64(wait.max(0.0));
        let (m, cv) = &*self.finished;
        let mut done = lock(m);
        while !*done {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            done = cv
                .wait_timeout(done, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

impl Sender for InputSender {
    fn submit(&mut self, kind: &str, payload: &str) -> u64 {
        self.try_submit(kind, payload).unwrap_or(0)
    }
    fn take_results(&mut self) -> Vec<(u64, String, bool, String)> {
        std::mem::take(&mut lock(&self.st).results)
    }
    fn close(&mut self) {
        self.close_wait(2.0);
    }
}

// ── HistoryClient ──

/// `HistoryClient._get`: (yanıt ya da None, hata metni).
pub fn history_get(
    port: u16,
    host: &str,
    session: &str,
    token: &TokenFn,
    http: &dyn HttpGet,
    start: i64,
    end: i64,
) -> (Option<Value>, String) {
    let tok = match token() {
        Ok(t) => t,
        Err(e) => return (None, e.detail),
    };
    let (s, e) = (start.to_string(), end.to_string());
    let q = urlencode(&[
        ("name", session),
        ("host", host),
        ("lang", "en"),
        ("start", &s),
        ("end", &e),
    ]);
    let url = format!("http://127.0.0.1:{port}/api/term/history?{q}");
    let raw = match http.get(&url, &tok, HTTP_TIMEOUT_SECONDS) {
        Ok(r) => r,
        Err(NetErr::Http(c @ (401 | 403))) => return (None, auth_msg(c, port)),
        Err(NetErr::Http(404)) => return (None, "bu host'un paneli eski, geçmiş ucu yok".into()),
        Err(NetErr::Http(c)) => return (None, format!("http {c}")),
        Err(NetErr::Other(m)) => return (None, m),
    };
    let Ok(data) = serde_json::from_slice::<Value>(&raw) else {
        return (None, "panel JSON olmayan yanıt verdi".into());
    };
    if data.is_object()
        && data.get("ok").is_some_and(truthy)
        && data.get("text").is_some_and(Value::is_string)
        && loose_int(data.get("start"))
        && loose_int(data.get("history_size"))
    {
        return (Some(data), String::new());
    }
    (None, error_text(&data))
}

type HistResult = (i64, i64, Option<Value>, String);

struct HistState {
    pending: Option<(i64, i64)>,
    inflight: bool,
    results: Vec<HistResult>,
    closed: bool,
}

pub struct HistoryClient {
    port: u16,
    host: String,
    session: String,
    token: TokenFn,
    http: Arc<dyn HttpGet + Send + Sync>,
    st: Arc<(Mutex<HistState>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl HistoryClient {
    pub fn new(
        port: u16,
        host: &str,
        session: &str,
        token: TokenFn,
        http: Arc<dyn HttpGet + Send + Sync>,
    ) -> Self {
        Self {
            port,
            host: host.into(),
            session: session.into(),
            token,
            http,
            st: Arc::new((
                Mutex::new(HistState {
                    pending: None,
                    inflight: false,
                    results: vec![],
                    closed: false,
                }),
                Condvar::new(),
            )),
            thread: None,
        }
    }

    pub fn busy(&self) -> bool {
        let s = lock(&self.st.0);
        s.pending.is_some() || s.inflight
    }
}

impl History for HistoryClient {
    fn request(&mut self, start: i64, end: i64) {
        {
            let mut s = lock(&self.st.0);
            if s.closed {
                return;
            }
            s.pending = Some((start, end));
        }
        if self.thread.is_none() {
            let st = self.st.clone();
            let (port, host, session) = (self.port, self.host.clone(), self.session.clone());
            let (token, http) = (self.token.clone(), self.http.clone());
            self.thread = Some(std::thread::spawn(move || loop {
                let (start, end) = {
                    let mut s = lock(&st.0);
                    while s.pending.is_none() && !s.closed {
                        s = st.1.wait(s).unwrap_or_else(|e| e.into_inner());
                    }
                    if s.closed {
                        return;
                    }
                    let p = s.pending.take().unwrap_or((0, 0));
                    s.inflight = true;
                    p
                };
                let (payload, err) =
                    history_get(port, &host, &session, &token, http.as_ref(), start, end);
                let mut s = lock(&st.0);
                s.inflight = false;
                s.results.push((start, end, payload, err));
            }));
        }
        self.st.1.notify_all();
    }

    fn take_results(&mut self) -> Vec<HistResult> {
        std::mem::take(&mut lock(&self.st.0).results)
    }

    fn close(&mut self) {
        let mut s = lock(&self.st.0);
        s.closed = true;
        s.pending = None;
        drop(s);
        self.st.1.notify_all();
    }
}

// ── ActionRunner ──

pub enum LockErr {
    /// `ActionBusy` (ileti çubukta görünür)
    Busy(String),
    /// diğer istisna: tür adı
    Other(String),
}

pub trait ActionLockT: Send {
    fn acquire(&mut self) -> Result<(), LockErr>;
    fn release(&mut self);
}

pub type RunFn =
    Arc<dyn Fn(&str, &str, &str, &dyn Fn(&str)) -> Result<ActResult, String> + Send + Sync>;
pub type LockFactory = Arc<dyn Fn(&str, &str) -> Box<dyn ActionLockT> + Send + Sync>;

struct ActState {
    active: Option<(String, String)>,
    done: Option<(String, ActResult)>,
}

pub struct ActionRunner {
    host: String,
    session: String,
    run: RunFn,
    locks: LockFactory,
    st: Arc<Mutex<ActState>>,
    finished: Arc<(Mutex<bool>, Condvar)>,
    started: bool,
}

impl ActionRunner {
    pub fn new(host: &str, session: &str, run: RunFn, locks: LockFactory) -> Self {
        Self {
            host: host.into(),
            session: session.into(),
            run,
            locks,
            st: Arc::new(Mutex::new(ActState {
                active: None,
                done: None,
            })),
            finished: Arc::new((Mutex::new(true), Condvar::new())),
            started: false,
        }
    }

    pub fn close_wait(&mut self, wait: f64) {
        if !self.started {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs_f64(wait.max(0.0));
        let (m, cv) = &*self.finished;
        let mut done = lock(m);
        while !*done {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            done = cv
                .wait_timeout(done, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

impl Actions for ActionRunner {
    fn busy(&self) -> bool {
        lock(&self.st).active.is_some()
    }

    fn progress(&self) -> (String, String) {
        match &lock(&self.st).active {
            None => (String::new(), String::new()),
            Some((id, step)) => (
                by_id(id)
                    .map(|a| a.label.to_string())
                    .unwrap_or_else(|| id.clone()),
                step.clone(),
            ),
        }
    }

    fn start(&mut self, action_id: &str) -> bool {
        {
            let mut s = lock(&self.st);
            if s.active.is_some() {
                return false;
            }
            s.active = Some((action_id.into(), "başlıyor…".into()));
            s.done = None;
        }
        *lock(&self.finished.0) = false;
        self.started = true;
        let (st, fin, run, locks) = (
            self.st.clone(),
            self.finished.clone(),
            self.run.clone(),
            self.locks.clone(),
        );
        let (host, session, id) = (
            self.host.clone(),
            self.session.clone(),
            action_id.to_string(),
        );
        std::thread::spawn(move || {
            let mut l = locks(&host, &session);
            let result = match l.acquire() {
                Err(LockErr::Busy(m)) => ActResult {
                    ok: false,
                    message: format!("✗ {m}"),
                },
                Err(LockErr::Other(t)) => ActResult {
                    ok: false,
                    message: format!("✗ iç hata: {t}"),
                },
                Ok(()) => {
                    let st2 = st.clone();
                    let set_step = move |text: &str| {
                        if let Some(a) = lock(&st2).active.as_mut() {
                            a.1 = text.to_string();
                        }
                    };
                    match run(&id, &host, &session, &set_step) {
                        Ok(r) => r,
                        Err(t) => ActResult {
                            ok: false,
                            message: format!("✗ iç hata: {t}"),
                        },
                    }
                }
            };
            l.release();
            {
                let mut s = lock(&st);
                s.done = Some((id, result));
                s.active = None;
            }
            *lock(&fin.0) = true;
            fin.1.notify_all();
        });
        true
    }

    fn take_result(&mut self) -> Option<(String, ActResult)> {
        lock(&self.st).done.take()
    }

    fn close(&mut self) {
        self.close_wait(60.0);
    }
}
