//! `window_actions.py` Rust karşılığı: `PanelClient` (yerel panel JSON API), `ActionLock` (süreçler arası `flock`),
//! hedef/satır çözümleme (`check_target`, `find_row`, `spawn_fields`, `preflight`, `check_new_name`) ve `run_action`
//! (handover / durdur / yeni chat / durdur+yeni isim / sıfırla). Parite `tests/watch_winact_parity.rs`
//! (+ `py_watch_winact_oracle.py`): Python GERÇEK işlev/sınıflar; `flock` Rust<->Python süreçleri arası denenir.
//! Gerçek loopback HTTP (`HttpGet`/`HttpPost` uygulamaları) YAZILMADI. Bilinçli sınırlar: `status` beklenen şekilde değilse
//! (`sessions` dizi değil, satır sözlük değil, `settings` sözlük değil) Python AttributeError/TypeError verir (ActionRunner'da
//! "iç hata"); burada ilgili parça boş sayılır. `levels` yalnız dizi/dize.
use super::clients::{py_str, ActionLockT, HttpPost, LockErr, RunFn, TokenFn};
use super::input::{by_id, ActResult, Action};
use super::size::NetErr;
use super::text::{py_space, truthy};
use super::transport::HttpGet;
use serde_json::{json, Map, Value};
use std::sync::Arc;

pub const LOCAL_HOST: &str = "local";
pub const DEFAULT_PERMISSION_MODE: &str = "auto";
pub const STATUS_TIMEOUT_SECONDS: f64 = 30.0;
pub const ACTION_TIMEOUT_SECONDS: f64 = 240.0;
pub const LANG: &str = "tr";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelErr {
    pub detail: String,
    pub auth: bool,
}

/// `window_actions.Result`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionResult {
    pub ok: bool,
    pub message: String,
    pub name: String,
}

impl ActionResult {
    fn new(ok: bool, message: impl Into<String>) -> Self {
        Self {
            ok,
            message: message.into(),
            name: String::new(),
        }
    }
}

/// `PanelClient` arayüzü (sahte panelle `run_action` sınanır).
pub trait PanelApi: Send + Sync {
    fn get(&self, path: &str) -> Result<Value, PanelErr>;
    fn post(&self, path: &str, payload: &Value) -> Result<Value, PanelErr>;
}

/// Python `json.dumps(v)` (`ensure_ascii=True`, `", "`/`": "`); yalnız dize/bool/sayı/null/dizi/sözlük.
pub fn py_dumps(v: &Value) -> String {
    fn s(x: &str, o: &mut String) {
        o.push('"');
        for c in x.chars() {
            match c {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                '\t' => o.push_str("\\t"),
                '\x08' => o.push_str("\\b"),
                '\x0c' => o.push_str("\\f"),
                c if (' '..='~').contains(&c) => o.push(c),
                c => {
                    let mut u = [0u16; 2];
                    for y in c.encode_utf16(&mut u) {
                        o.push_str(&format!("\\u{y:04x}"));
                    }
                }
            }
        }
        o.push('"');
    }
    fn go(v: &Value, o: &mut String) {
        match v {
            Value::Null => o.push_str("null"),
            Value::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => o.push_str(&n.to_string()),
            Value::String(x) => s(x, o),
            Value::Array(a) => {
                o.push('[');
                for (i, e) in a.iter().enumerate() {
                    if i > 0 {
                        o.push_str(", ");
                    }
                    go(e, o);
                }
                o.push(']');
            }
            Value::Object(m) => {
                o.push('{');
                for (i, (k, e)) in m.iter().enumerate() {
                    if i > 0 {
                        o.push_str(", ");
                    }
                    s(k, o);
                    o.push_str(": ");
                    go(e, o);
                }
                o.push('}');
            }
        }
    }
    let mut o = String::new();
    go(v, &mut o);
    o
}

/// Gerçek HTTP kapılarının üstünde `PanelClient`.
pub struct PanelClient {
    pub port: u16,
    token: TokenFn,
    get: Arc<dyn HttpGet + Send + Sync>,
    post: Arc<dyn HttpPost>,
}

impl PanelClient {
    pub fn new(
        port: u16,
        token: TokenFn,
        get: Arc<dyn HttpGet + Send + Sync>,
        post: Arc<dyn HttpPost>,
    ) -> Self {
        Self {
            port,
            token,
            get,
            post,
        }
    }

    fn call(&self, path: &str, payload: Option<&Value>, timeout: f64) -> Result<Value, PanelErr> {
        let tok = (self.token)().map_err(|e| PanelErr {
            detail: if e.detail.is_empty() {
                "token okunamadı".into()
            } else {
                e.detail
            },
            auth: true,
        })?;
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let raw = match payload {
            Some(p) => self.post.post(&url, &tok, py_dumps(p).as_bytes(), timeout),
            None => self.get.get(&url, &tok, timeout),
        };
        let raw = match raw {
            Ok(r) => r,
            Err(NetErr::Http(c @ (401 | 403))) => {
                return Err(PanelErr {
                    detail: format!(
                        "http {c}: web.token {} portundaki panelle eşleşmiyor",
                        self.port
                    ),
                    auth: true,
                })
            }
            Err(NetErr::Http(c)) => {
                return Err(PanelErr {
                    detail: format!("http {c}"),
                    auth: false,
                })
            }
            Err(NetErr::Other(m)) => {
                return Err(PanelErr {
                    detail: m,
                    auth: false,
                })
            }
        };
        let data: Value = serde_json::from_slice(&raw).map_err(|_| PanelErr {
            detail: "panel JSON olmayan yanıt verdi".into(),
            auth: false,
        })?;
        if !data.is_object() {
            return Err(PanelErr {
                detail: "panel beklenmeyen yanıt verdi".into(),
                auth: false,
            });
        }
        Ok(data)
    }
}

impl PanelApi for PanelClient {
    fn get(&self, path: &str) -> Result<Value, PanelErr> {
        self.call(path, None, STATUS_TIMEOUT_SECONDS)
    }
    fn post(&self, path: &str, payload: &Value) -> Result<Value, PanelErr> {
        self.call(path, Some(payload), ACTION_TIMEOUT_SECONDS)
    }
}

// ── ActionLock ──

fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// `ActionLock.path`: `<dir>/claudeops-winact.<güvenli ad>.<sha1[:10]>.lock`.
pub fn lock_path(base: &str, host: &str, name: &str) -> String {
    let digest = &sha1_hex(format!("{host}\0{name}").as_bytes())[..10];
    let safe: String = format!("{host}.{name}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    format!("{base}/claudeops-winact.{safe}.{digest}.lock")
}

/// Kilit dizini: `XDG_RUNTIME_DIR` (boş değilse) ya da `CLAUDEOPS_DIR`.
pub fn lock_base(xdg: Option<&str>, claudeops_dir: &str) -> String {
    match xdg {
        Some(x) if !x.is_empty() => x.into(),
        _ => claudeops_dir.into(),
    }
}

pub struct ActionLock {
    path: String,
    fd: Option<i32>,
}

impl ActionLock {
    pub fn new(base: &str, host: &str, name: &str) -> Self {
        Self {
            path: lock_path(base, host, name),
            fd: None,
        }
    }
    pub fn path(&self) -> &str {
        &self.path
    }
}

impl ActionLockT for ActionLock {
    fn acquire(&mut self) -> Result<(), LockErr> {
        use std::ffi::CString;
        let Ok(c) = CString::new(self.path.clone()) else {
            return Ok(());
        };
        // SAFETY: geçerli NUL'lu yol; dönen fd burada sahiplenilir/kapatılır.
        let fd = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_CREAT | libc::O_RDWR | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Ok(()); // kilitsiz sür
        }
        // SAFETY: açık fd.
        let r = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if r != 0 {
            let e = std::io::Error::last_os_error();
            // SAFETY: yukarıda açılan fd.
            unsafe { libc::close(fd) };
            if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
                return Err(LockErr::Busy(
                    "bu oturumda başka bir pencere eylemi sürüyor".into(),
                ));
            }
            return Ok(()); // ENOLCK vb.: eylemi engelleme
        }
        self.fd = Some(fd);
        Ok(())
    }

    fn release(&mut self) {
        if let Some(fd) = self.fd.take() {
            // SAFETY: acquire'da açılan fd.
            unsafe {
                libc::flock(fd, libc::LOCK_UN);
                libc::close(fd);
            }
        }
    }
}

// ── hedef ve satır çözümleme ──

pub fn check_target(host: &str, name: &str) -> Result<(), String> {
    for (label, part) in [("host", host), ("ad", name)] {
        if part.is_empty()
            || part
                .chars()
                .any(|c| py_space(c) || (c as u32) < 32 || c as u32 == 127)
        {
            return Err(format!("geçersiz {label}: {}", super::text::py_repr(part)));
        }
    }
    Ok(())
}

fn rows_of(status: &Value) -> Vec<&Map<String, Value>> {
    status
        .get("sessions")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default()
}

fn named_rows<'a>(status: &'a Value, host: &str, name: &str) -> Vec<&'a Map<String, Value>> {
    rows_of(status)
        .into_iter()
        .filter(|s| {
            s.get("name") == Some(&Value::String(name.into()))
                && match s.get("host").filter(|h| truthy(h)) {
                    Some(h) => h == &Value::String(host.into()),
                    None => host == LOCAL_HOST,
                }
        })
        .collect()
}

fn is_running(s: &Map<String, Value>) -> bool {
    s.get("running").is_some_and(truthy)
}

pub fn find_row<'a>(status: &'a Value, host: &str, name: &str) -> Option<&'a Map<String, Value>> {
    let hits = named_rows(status, host, name);
    let live: Vec<_> = hits.iter().filter(|s| is_running(s)).collect();
    if !live.is_empty() {
        return if live.len() == 1 { Some(live[0]) } else { None };
    }
    let cwds: std::collections::HashSet<String> = hits
        .iter()
        .map(|s| {
            s.get("cwd")
                .filter(|c| truthy(c))
                .map(py_str)
                .unwrap_or_default()
        })
        .collect();
    if !hits.is_empty() && cwds.len() == 1 {
        Some(hits[0])
    } else {
        None
    }
}

fn obj_or_empty(v: Option<&Value>) -> Map<String, Value> {
    v.filter(|v| truthy(v))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn cli_options(status: &Value, host: &str, cli: &str) -> Map<String, Value> {
    let pick = |holder: &Map<String, Value>| {
        obj_or_empty(obj_or_empty(holder.get("cli_options")).get(cli))
    };
    if host == LOCAL_HOST {
        return pick(status.as_object().unwrap_or(&Map::new()));
    }
    for h in status
        .get("hosts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        if let Some(h) = h.as_object() {
            if h.get("name") == Some(&Value::String(host.into())) {
                return pick(h);
            }
        }
    }
    Map::new()
}

/// `^[\w.\-:/\[\]]+$` (fullmatch): `\w` = Unicode harf/rakam + `_`.
pub fn plausible_model(model: &str) -> bool {
    !model.is_empty()
        && model
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | ':' | '/' | '[' | ']'))
}

fn str_or(v: Option<&Value>) -> String {
    v.filter(|v| truthy(v)).map(py_str).unwrap_or_default()
}

pub fn spawn_fields(status: &Value, row: &Map<String, Value>, host: &str) -> Value {
    let cli = str_or(row.get("cli"));
    let mut model = String::new();
    if host == LOCAL_HOST {
        if is_running(row) {
            model = {
                let l = str_or(row.get("live_model"));
                if l.is_empty() {
                    str_or(row.get("model"))
                } else {
                    l
                }
            };
        } else {
            let settings = obj_or_empty(status.get("settings"));
            let dm = obj_or_empty(settings.get("default_model"));
            model = str_or(dm.get(&cli));
        }
    }
    let opts = cli_options(status, host, &cli);
    let effort = match opts.get("effort_levels").filter(|v| truthy(v)) {
        Some(Value::Array(a)) => a.last().map(py_str).unwrap_or_default(),
        Some(Value::String(s)) => s.chars().last().map(String::from).unwrap_or_default(),
        _ => String::new(),
    };
    json!({
        "model": if plausible_model(&model) { model } else { String::new() },
        "permission_mode": DEFAULT_PERMISSION_MODE,
        "effort": effort,
        "cli": cli,
        "lang": LANG,
    })
}

pub fn preflight(
    action: &Action,
    row: Option<&Map<String, Value>>,
    host: &str,
    name: &str,
) -> String {
    let target = if host == LOCAL_HOST {
        name.to_string()
    } else {
        format!("{host}:{name}")
    };
    let Some(row) = row else {
        return format!("{target} panelde yok");
    };
    if matches!(action.id, "handover" | "stop") && !is_running(row) {
        return format!("{target} çalışmıyor");
    }
    if matches!(action.id, "restart" | "newchat" | "reset")
        && row.get("registered") == Some(&Value::Bool(false))
    {
        let why = if action.id == "newchat" {
            "bundan yeni chat türetilemez"
        } else {
            "yeniden başlatılamaz, bu yüzden HİÇBİR şey durdurulmadı"
        };
        return format!("{target} kayıtsız (roster/instances.json'da yok): {why}");
    }
    String::new()
}

/// `check_new_name`: yalnız küçük harf (Session.base ikinci denetimi `[a-z]+` için hep geçer).
pub fn check_new_name(new_name: &str) -> Result<(), String> {
    if new_name.is_empty() || !new_name.chars().all(|c| c.is_ascii_lowercase()) {
        return Err(format!(
            "geçersiz yeni ad {}: yalnız küçük harf (a-z), rakam/ayraç yok",
            super::text::py_repr(new_name)
        ));
    }
    Ok(())
}

// ── eylemler ──

fn post(client: &dyn PanelApi, path: &str, payload: &Value) -> (bool, String, Value) {
    match client.post(path, payload) {
        Err(e) => (false, e.detail, json!({})),
        Ok(data) => {
            if data.get("ok").is_some_and(truthy) {
                (true, String::new(), data)
            } else {
                let err = data
                    .get("error")
                    .filter(|e| truthy(e))
                    .map(py_str)
                    .unwrap_or_else(|| "panel reddetti".into());
                (false, err, data)
            }
        }
    }
}

fn merged(first: Vec<(&str, Value)>, fields: &Value) -> Value {
    let mut m = Map::new();
    for (k, v) in first {
        m.insert(k.into(), v);
    }
    if let Some(f) = fields.as_object() {
        for (k, v) in f {
            m.insert(k.clone(), v.clone());
        }
    }
    Value::Object(m)
}

pub fn run_action(
    client: &dyn PanelApi,
    action_id: &str,
    host: &str,
    name: &str,
    on_step: &dyn Fn(&str),
    new_name: &str,
) -> ActionResult {
    let Some(action) = by_id(action_id) else {
        return ActionResult::new(false, format!("✗ bilinmeyen eylem: {action_id}"));
    };
    if let Err(e) = check_target(host, name) {
        return ActionResult::new(false, format!("✗ {}: {e}", action.label));
    }
    if !new_name.is_empty() {
        if action.id != "reset" {
            return ActionResult::new(
                false,
                format!("✗ {}: yeni ad yalnız sıfırlama ile verilir", action.label),
            );
        }
        if let Err(e) = check_new_name(new_name) {
            return ActionResult::new(false, format!("✗ {}: {e}", action.label));
        }
    }
    on_step("panel durumu okunuyor…");
    let status = match client.get("/api/status") {
        Ok(s) => s,
        Err(e) => {
            return ActionResult::new(
                false,
                format!("✗ {}: panel durumu alınamadı: {}", action.label, e.detail),
            )
        }
    };
    let row = find_row(&status, host, name);
    if row.is_none() && named_rows(&status, host, name).len() > 1 {
        return ActionResult::new(
            false,
            format!(
                "✗ {}: {host}:{name} adında birden çok oturum var; hedef belirsiz, eylem yapılmadı",
                action.label
            ),
        );
    }
    let problem = preflight(action, row, host, name);
    if !problem.is_empty() {
        return ActionResult::new(false, format!("✗ {}: {problem}", action.label));
    }
    let Some(row) = row else {
        return ActionResult::new(false, "✗ iç hata: AssertionError");
    };
    let base = json!({"name": name, "host": host, "lang": LANG});

    if action.id == "handover" {
        on_step("handover gönderiliyor…");
        let (ok, err, _) = post(client, "/api/handover", &base);
        return if ok {
            ActionResult::new(true, "✓ handover mesajı yazıldı")
        } else {
            ActionResult::new(false, format!("✗ handover: {err}"))
        };
    }
    if action.id == "stop" {
        on_step("durduruluyor…");
        let (ok, err, _) = post(client, "/api/stop", &base);
        return if ok {
            ActionResult::new(true, "✓ durduruldu")
        } else {
            ActionResult::new(false, format!("✗ durdurulamadı: {err}"))
        };
    }
    let fields = spawn_fields(&status, row, host);
    let new_chat_body = merged(vec![("base", json!(name)), ("host", json!(host))], &fields);

    if action.id == "newchat" {
        on_step("yeni chat açılıyor…");
        let (ok, err, data) = post(client, "/api/new-chat", &new_chat_body);
        if !ok {
            return ActionResult::new(false, format!("✗ yeni chat açılamadı: {err}"));
        }
        let new = str_or(data.get("name"));
        let msg = if new.is_empty() {
            "✓ yeni chat açıldı".into()
        } else {
            format!("✓ yeni chat: {new}")
        };
        return ActionResult {
            ok: true,
            message: msg,
            name: new,
        };
    }

    if is_running(row) {
        on_step("durduruluyor…");
        let (ok, err, _) = post(client, "/api/stop", &base);
        if !ok {
            return ActionResult::new(
                false,
                format!("✗ durdurulamadı, yeni bir şey başlatılmadı: {err}"),
            );
        }
    }

    if action.id == "restart" {
        on_step("durduruldu · yeni chat açılıyor…");
        let (ok, err, data) = post(client, "/api/new-chat", &new_chat_body);
        if !ok {
            return ActionResult::new(
                false,
                format!("✗ durduruldu ama yeni chat açılamadı: {err}"),
            );
        }
        let new = str_or(data.get("name"));
        let msg = if new.is_empty() {
            "✓ durduruldu · yeni chat açıldı".into()
        } else {
            format!("✓ durduruldu · yeni chat: {new}")
        };
        return ActionResult {
            ok: true,
            message: msg,
            name: new,
        };
    }

    let target = if new_name.is_empty() { name } else { new_name };
    on_step("durduruldu · sıfırdan başlatılıyor…");
    let start_body = merged(
        vec![
            ("name", json!(target)),
            ("host", json!(host)),
            ("fresh", json!(true)),
        ],
        &fields,
    );
    let (ok, err, _) = post(client, "/api/start", &start_body);
    if !ok {
        return ActionResult::new(
            false,
            format!("✗ durduruldu ama sıfırdan başlatılamadı: {err}"),
        );
    }
    if !new_name.is_empty() && new_name != name {
        return ActionResult {
            ok: true,
            message: format!("✓ sıfırlandı ve yeniden adlandırıldı: {name} → {new_name}"),
            name: new_name.into(),
        };
    }
    ActionResult::new(true, "✓ sıfırlandı: aynı adla taze başlatıldı")
}

/// `ActionRunner` için eylem kapanışı: bu paneli kullanır (`new_name` boş).
pub fn make_run_fn(panel: Arc<dyn PanelApi>) -> RunFn {
    Arc::new(move |id, host, session, on_step| {
        let r = run_action(panel.as_ref(), id, host, session, on_step, "");
        Ok(ActResult {
            ok: r.ok,
            message: r.message,
        })
    })
}
