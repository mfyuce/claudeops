//! C7 kalanı: Python `metrics_push.py` (strangler köprüsü: periyodik iş koşusunu copsd `POST /api/metrics/points`e yollar; loopback +
//! `X-Cops-Front`). İNCE gönderici: fire-and-forget, her hata yutulur. Seri: `job.<ad>` key=`ms` (süre, `round(ms, 1)`), `ok` (1/0); işin
//! sonucundaki sayısal alanlar `job.<ad>` key=<alan> (en çok 12).
//!
//! Dış dünya: [`Post`] (HTTP bağlantısı) ve [`crate::usage_poll::Spawn`] (iş parçacığı). Gizli (`front.secret`/ortam) ve adres [`PushConfig`]ten
//! gelir (testte ortam değiştirilmez). Anahtar/etkinleştirme YOK: bağlama copsd'nin işi.
//!
//! Python'dan bilinçli farklar: (1) gövde bayt bayt `json.dumps(points)` (ensure_ascii, `", "`/`": "` ayraçları) biçimindedir; gerçek HTTP
//! istemcisi [`Post`] uygulamasının (copsd) işidir. (2) `port` 64 bite sığmayan bir tam sayıysa (`int(port)` Python'da geçerli, bağlanırken
//! `OverflowError` ile yutulur) Rust hiç göndermez; dış etki aynı (istek yok), yalnız Python'daki `HTTPConnection` kurucusu çağrılmış olur.
use crate::usage_poll::Spawn;
use cops_state::json::{py_float_repr, Json, Map};
use cops_state::{pycompat, StateDir};
use std::sync::Arc;

pub const DEFAULT_ADDR: &str = "127.0.0.1:8765";
pub const DEFAULT_PORT: i64 = 8765;
pub const TIMEOUT_SECS: f64 = 1.5;
pub const PATH: &str = "/api/metrics/points";
/// Bir iş sonucundan en çok bu kadar sayısal alan noktaya dönüşür.
pub const MAX_FIELDS: usize = 12;
/// Anahtar adının en çok bu kadar karakteri alınır.
pub const MAX_KEY_CHARS: usize = 60;

/// Python `round(x, 1)` (`float.__round__`): tam ikili değerin ondalık açılımı, eşitlikte çifte yuvarlama; sonlu olmayan olduğu gibi.
pub fn round1(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.1}").parse().unwrap_or(x)
}

fn point(name: &str, key: &str, unit: Option<&str>, ts: &Json, value: Json) -> Json {
    let mut m = Map::new();
    m.insert("name".into(), Json::Str(format!("job.{name}")));
    m.insert("key".into(), Json::Str(key.to_string()));
    if let Some(u) = unit {
        m.insert("unit".into(), Json::Str(u.to_string()));
    }
    m.insert("ts".into(), ts.clone());
    m.insert("value".into(), value);
    Json::Object(m)
}

/// Python `build_points(name, ms, res, ts)`. `Err` = Python'da `round(ms, 1)` istisnası (sayı olmayan `ms`).
/// `ms` `int`/`bool` ise Python gibi tam sayı kalır; `ts` olduğu gibi geçer.
pub fn build_points(name: &str, ms: &Json, res: &Map, ts: &Json) -> Result<Vec<Json>, String> {
    let ms_val = match ms {
        Json::Float(f) => Json::Float(round1(*f)),
        Json::Int(_) | Json::BigInt(_) => ms.clone(),
        Json::Bool(b) => Json::Int(i64::from(*b)),
        other => {
            return Err(format!(
                "TypeError: type {} doesn't define __round__ method",
                match other {
                    Json::Null => "NoneType",
                    Json::Str(_) => "str",
                    Json::Array(_) => "list",
                    _ => "dict",
                }
            ))
        }
    };
    let ok = res.get("ok").is_some_and(Json::truthy);
    let mut pts = vec![
        point(name, "ms", Some("ms"), ts, ms_val),
        point(name, "ok", Some("bool"), ts, Json::Int(i64::from(ok))),
    ];
    let mut n = 0;
    for (k, v) in res {
        if k == "ok" {
            continue;
        }
        let numeric = match v {
            Json::Int(_) | Json::BigInt(_) => true,
            Json::Float(f) => f.is_finite(),
            _ => false, // bool, metin, liste, nesne, null
        };
        if !numeric {
            continue;
        }
        pts.push(point(
            name,
            pycompat::prefix_chars(k, MAX_KEY_CHARS),
            None,
            ts,
            v.clone(),
        ));
        n += 1;
        if n >= MAX_FIELDS {
            break;
        }
    }
    Ok(pts)
}

fn dumps_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
        }
    }
    out.push('"');
}

fn dumps_into(out: &mut String, v: &Json) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(i) => out.push_str(&i.to_string()),
        Json::BigInt(t) => out.push_str(t),
        Json::Float(f) => out.push_str(&py_float_repr(*f)),
        Json::Str(s) => dumps_str(out, s),
        Json::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dumps_into(out, x);
            }
            out.push(']');
        }
        Json::Object(m) => {
            out.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dumps_str(out, k);
                out.push_str(": ");
                dumps_into(out, x);
            }
            out.push('}');
        }
    }
}

/// Python `json.dumps(obj)` (varsayılanlar: `ensure_ascii=True`, ayraçlar `", "` ve `": "`).
pub fn py_dumps(v: &Json) -> String {
    let mut s = String::new();
    dumps_into(&mut s, v);
    s
}

/// Gönderilecek tek istek (`HTTPConnection(host, port, timeout).request("POST", path, body, headers)`).
#[derive(Debug, Clone, PartialEq)]
pub struct PostRequest {
    pub host: String,
    pub port: i64,
    pub timeout_secs: f64,
    pub method: &'static str,
    pub path: &'static str,
    pub body: String,
    /// Sırayla: `X-Cops-Front`, `Content-Type`.
    pub headers: Vec<(String, String)>,
}

/// HTTP bağlantısı. Hatalar uygulamada yutulur (Python `except Exception: pass`); dönüş yanıt gövdesi okunup atılır.
pub trait Post: Send + Sync {
    fn post(&self, req: &PostRequest);
}

#[derive(Debug, Clone)]
pub struct PushConfig {
    /// `COPSD_METRICS_ADDR` (yoksa [`DEFAULT_ADDR`]).
    pub addr: String,
    /// `CLAUDEOPS_FRONT_SECRET` (boş = yok).
    pub secret_env: String,
    /// `front.secret` dosyasının durum dizini.
    pub dir: StateDir,
}

impl PushConfig {
    pub fn from_env(dir: StateDir) -> PushConfig {
        PushConfig {
            addr: std::env::var("COPSD_METRICS_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_string()),
            secret_env: std::env::var("CLAUDEOPS_FRONT_SECRET").unwrap_or_default(),
            dir,
        }
    }
}

/// Python `front.read_secret()`: ortam değişkeni (olduğu gibi), yoksa `front.secret` (0600, UTF-8, `strip`); kullanılamazsa boş.
pub fn read_secret(dir: &StateDir, secret_env: &str) -> String {
    if !secret_env.is_empty() {
        return secret_env.to_string();
    }
    file_secret(dir)
}

fn file_secret(dir: &StateDir) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("front.secret");
    let Ok(meta) = std::fs::metadata(&path) else {
        return String::new();
    };
    if meta.permissions().mode() & 0o077 != 0 {
        return String::new(); // grup/diğer okuyabiliyorsa güvenme
    }
    let Ok(raw) = std::fs::read(&path) else {
        return String::new();
    };
    let Ok(text) = String::from_utf8(raw) else {
        return String::new();
    };
    // Python metin kipi: evrensel satır sonu (`\r\n` ve tek `\r` -> `\n`)
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    pycompat::strip(&text).to_string()
}

/// Python `_post(points)`: gizli yoksa hiçbir şey; adres `host:port` (`partition(":")`, `int(port or 8765)`); hata yutulur.
pub fn post_points(cfg: &PushConfig, post: &dyn Post, points: &[Json]) {
    let secret = read_secret(&cfg.dir, &cfg.secret_env);
    if secret.is_empty() {
        return;
    }
    let (host, port) = match cfg.addr.split_once(':') {
        Some((h, p)) => (h, p),
        None => (cfg.addr.as_str(), ""),
    };
    let port = if port.is_empty() {
        DEFAULT_PORT
    } else {
        match pycompat::parse_int(port).and_then(|p| p.as_i64()) {
            Some(p) => p,
            None => return,
        }
    };
    let body = py_dumps(&Json::Array(points.to_vec()));
    post.post(&PostRequest {
        host: host.to_string(),
        port,
        timeout_secs: TIMEOUT_SECS,
        method: "POST",
        path: PATH,
        body,
        headers: vec![
            ("X-Cops-Front".to_string(), secret),
            ("Content-Type".to_string(), "application/json".to_string()),
        ],
    });
}

/// Python `push_job(name, ms, res, ts)`: noktaları kurar (hata = sessizce vazgeç; `res` sözlük değilse `{}`) ve arka planda yollar.
pub fn push_job(
    cfg: &PushConfig,
    post: Arc<dyn Post>,
    spawn: &dyn Spawn,
    name: &str,
    ms: &Json,
    res: &Json,
    ts: &Json,
) {
    let empty = Map::new();
    let res = match res {
        Json::Object(m) => m,
        _ => &empty,
    };
    let Ok(pts) = build_points(name, ms, res, ts) else {
        return;
    };
    let cfg = cfg.clone();
    let _ = spawn.spawn(Box::new(move || post_points(&cfg, post.as_ref(), &pts)));
}
