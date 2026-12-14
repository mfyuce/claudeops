//! C8d dilim 10: gerçek varaka istemcisi ([`Varaka`]) — SALT OKUMA kısmı. `services()` = `<durum>/steward/services.json` (Python `load_services`),
//! `kinds()` = `GET <url>/api/jobs/kinds` (Bearer token DOSYASINDAN, her istekte; yönlendirme izlenmez, 5 sn, yanıt <= 4 MiB; yalnız `http://`,
//! `https://` TLS bağımlılığı olmadığından `None`). `submit()` BİLİNÇLİ bağlanmadı (sahiplik kapısı + çok parçalı gövde + iş kaydı, ayrı dilim):
//! `{ok:false}` döner, hızlı yol `job_auto_failed` yazıp `None` verir, madde beyne kalır. Testler SAHTE yerel sunucu kullanır.
use crate::jobport::{JobSubmit, Varaka};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BODY: u64 = 4 * 1024 * 1024;

pub struct HttpVaraka {
    services_file: PathBuf,
}

impl HttpVaraka {
    /// `state_dir` = `CLAUDEOPS_DIR` karşılığı.
    pub fn new(state_dir: &Path) -> HttpVaraka {
        HttpVaraka {
            services_file: state_dir.join("steward").join("services.json"),
        }
    }

    fn record(&self, svc: &str) -> Option<Value> {
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(&self.services_file).ok()?).ok()?;
        v.get(svc).filter(|r| r.is_object()).cloned()
    }
}

fn token(rec: &Value) -> Option<String> {
    let f = rec
        .get("auth")?
        .get("token_file")?
        .as_str()
        .filter(|s| !s.is_empty())?;
    let f = match f.strip_prefix("~/") {
        Some(rest) => {
            PathBuf::from(cops_state::paths::home_env().filter(|h| !h.is_empty())?).join(rest)
        }
        None => PathBuf::from(f),
    };
    let t = std::fs::read_to_string(f).ok()?.trim().to_string();
    (!t.is_empty() && !t.contains('\n') && !t.contains('\r')).then_some(t)
}

/// (host:port, yol öneki). Yalnız `http://`.
fn split_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("http://")?;
    let (hostport, prefix) = rest
        .split_once('/')
        .map(|(h, p)| (h, format!("/{p}")))
        .unwrap_or((rest, String::new()));
    if hostport.is_empty() || hostport.contains('@') {
        return None;
    }
    let hp = if hostport.contains(':') {
        hostport.to_string()
    } else {
        format!("{hostport}:80")
    };
    Some((hp, prefix.trim_end_matches('/').to_string()))
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(
            std::str::from_utf8(&b[..i])
                .unwrap_or("0")
                .split(';')
                .next()
                .unwrap_or("0")
                .trim(),
            16,
        )
        .unwrap_or(0);
        if n == 0 || b.len() < i + 2 + n {
            break;
        }
        out.extend_from_slice(&b[i + 2..i + 2 + n]);
        b = b.get(i + 2 + n + 2..).unwrap_or(&[]);
    }
    out
}

/// `GET` -> (durum, gövde). Ağ/zaman aşımı/5xx/401/403/3xx = `None` (Python `ServiceError`).
fn get(hostport: &str, path: &str, token: &str) -> Option<(u16, Value)> {
    let addr = hostport.to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, TIMEOUT).ok()?;
    s.set_read_timeout(Some(TIMEOUT)).ok()?;
    s.set_write_timeout(Some(TIMEOUT)).ok()?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: {hostport}\r\nAuthorization: Bearer {token}\r\nAccept: application/json\r\nConnection: close\r\n\r\n").ok()?;
    let mut raw = vec![];
    s.take(MAX_BODY + 65536).read_to_end(&mut raw).ok()?;
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let code: u16 = head
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    if matches!(code, 401 | 403) || code >= 500 || (300..400).contains(&code) {
        return None;
    }
    let body = &raw[split + 4..];
    let body = if head.contains("transfer-encoding: chunked") {
        dechunk(body)
    } else {
        body.to_vec()
    };
    Some((
        code,
        serde_json::from_slice(&body).unwrap_or_else(|_| json!({})),
    ))
}

impl Varaka for HttpVaraka {
    fn services(&mut self) -> Vec<String> {
        let Ok(t) = std::fs::read_to_string(&self.services_file) else {
            return vec![];
        };
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&t) else {
            return vec![];
        };
        m.into_iter()
            .filter(|(n, r)| r.is_object() && !n.is_empty() && n.len() <= 32)
            .map(|(n, _)| n)
            .collect()
    }

    fn kinds(&mut self, svc: &str) -> Option<Vec<String>> {
        let rec = self.record(svc)?;
        let (hp, prefix) = split_url(rec.get("url")?.as_str()?)?;
        let (code, body) = get(&hp, &format!("{prefix}/api/jobs/kinds"), &token(&rec)?)?;
        if code != 200 {
            return None;
        }
        let rows = cops_steward_core::jobs2::parse_kinds(&body);
        let mut names: Vec<String> = rows
            .iter()
            .filter_map(|r| r.get("name").and_then(Value::as_str).map(str::to_string))
            .filter(|n| !n.is_empty())
            .collect();
        names.sort();
        names.dedup();
        Some(names)
    }

    fn submit(&mut self, _req: &JobSubmit) -> Value {
        json!({"ok": false, "error": "unbound: submit (Rust varaka client)"})
    }
}
