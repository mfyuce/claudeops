//! `POST /api/hosts` (rsremote, TODO "Rust dalga 4"; anahtar `front_hosts_save`, varsayılan KAPALI): Python `web.py` +
//! `hosts.save_host` (upsert). Doğrulama ve SSRF süzgeci `cops_hosts::record::Draft` (DNS denetimi kilit DIŞINDA); yazım
//! `hosts.json.lock` altında HAM belge üstünde: diğer kayıtlar ve anahtar sırası olduğu gibi kalır.
//!
//! Rust'ın Python ile aynı sonucu vereceğinden emin olmadığı her istek Python'a BIRAKILIR (hiçbir şey yazılmaz): metin
//! olmayan alan, Rust ayrıştırıcısının reddettiği `http(s)://` adresi (Python kabul edebilir), ASCII olmayan adres (Python
//! IDNA ile çözer), denetim karakterli token, yorumu belirsiz `settings.json`, bozuk/düzensiz `hosts` belgesi (Python önce
//! ham dosyayı yedekler). Token hiçbir günlüğe girmez.
use cops_auth::authz::{BoxFut, RequestView};
use cops_hosts::endpoint::Endpoint;
use cops_hosts::guard::reach_loopback_ports;
use cops_hosts::record::{py_strip, Draft, RecordError};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_state::fsutil::FileLock;
use cops_state::json::Map;
use cops_state::statedocs::Read;
use cops_state::{Json, StateDocs};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const PATH: &str = "/api/hosts";
pub const ACTIVATION_FILE: &str = "front_hosts_save";
const BODY_LIMIT: usize = 64 * 1024;

pub fn enabled(state_dir: &Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

/// İstek alanları (ham). `Debug` YOK: token taşır.
pub struct Request {
    pub name: String,
    pub base_url: String,
    pub token: String,
    pub grpc_url: String,
    pub extra_urls: String,
    pub lang: &'static str,
}

/// Python `str(data.get(k, ""))`: yalnız metin ya da yok; diğerleri Python'da.
pub fn parse(bytes: &[u8]) -> Option<Request> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = if text.is_empty() { "{}" } else { text };
    let v: Value = serde_json::from_str(text).ok()?;
    let data = v.as_object()?;
    let s = |k: &str| match data.get(k) {
        None => Some(String::new()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => None,
    };
    Some(Request {
        name: s("name")?,
        base_url: s("base_url")?,
        token: s("token")?,
        grpc_url: s("grpc_url")?,
        extra_urls: s("extra_urls")?,
        lang: if data.get("lang").and_then(Value::as_str) == Some("en") {
            "en"
        } else {
            "tr"
        },
    })
}

/// Python `hostname.encode("idna")` ASCII adda yalnız boş ya da 63'ü aşan etikette düşer.
fn idna_ok(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
        || host
            .strip_suffix('.')
            .unwrap_or(host)
            .split('.')
            .all(|l| !l.is_empty() && l.len() <= 63)
}

/// Rust'ın hükmü Python'unkiyle kesin aynı mı.
pub fn certain(req: &Request) -> bool {
    // Görünür ASCII dışı token: Python reddeder, iletiyi o yazar.
    if !py_strip(&req.token).bytes().all(|b| b.is_ascii_graphic()) {
        return false;
    }
    let urls = [req.base_url.as_str(), req.grpc_url.as_str()]
        .into_iter()
        .chain(req.extra_urls.split([',', '\n']));
    urls.into_iter().all(|raw| {
        let mut u = py_strip(raw);
        while let Some(rest) = u.strip_suffix('/') {
            u = py_strip(rest);
        }
        // Küçük harfli şema yoksa iki taraf da "geçersiz URL" der.
        if !(u.starts_with("http://") || u.starts_with("https://")) {
            return true;
        }
        u.is_ascii() && Endpoint::parse(u).is_some_and(|e| idna_ok(&e.host))
    })
}

/// `host_loopback_ports` (Python `reach_loopback_ports`). `None` = Python'a (bozuk belge ya da metin olmayan değer).
pub fn reach_ports(state_dir: &Path) -> Option<BTreeSet<u16>> {
    let text = match std::fs::read_to_string(state_dir.join("settings.json")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Some(reach_loopback_ports(None))
        }
        Err(_) => return None,
    };
    let v: Value = serde_json::from_str(&text).ok()?;
    match v.as_object()?.get("host_loopback_ports") {
        None => Some(reach_loopback_ports(None)),
        Some(Value::String(s)) => Some(reach_loopback_ports(Some(s))),
        Some(_) => None,
    }
}

pub enum Outcome {
    Pass,
    Saved,
    Refused(RecordError),
}

fn name_of(h: &Json) -> Option<&str> {
    match h {
        Json::Object(o) => match o.get("name") {
            Some(Json::Str(s)) => Some(s),
            _ => None,
        },
        _ => None,
    }
}

/// Saf çekirdek (Python `save_host`un kilit altındaki bölümü).
pub fn upsert(current: &[Json], draft: &Draft) -> Result<Vec<Json>, RecordError> {
    let (name, base_url, token, grpc_url, extra_urls) = draft.fields();
    let existing = current.iter().find(|h| name_of(h) == Some(name));
    let mut record = match existing {
        Some(Json::Object(o)) => o.clone(),
        _ => Map::new(),
    };
    let token = match (existing, token.is_empty()) {
        (None, true) => return Err(RecordError::TokenRequired),
        (Some(_), true) => record
            .get("token")
            .cloned()
            .unwrap_or_else(|| Json::Str(String::new())),
        (_, false) => Json::Str(token.expose().to_string()),
    };
    record.insert("name".into(), Json::Str(name.to_string()));
    record.insert("base_url".into(), Json::Str(base_url.to_string()));
    record.insert("token".into(), token);
    // `shift_remove`: kalan anahtarların sırası Python `dict.pop` gibi korunur.
    if grpc_url.is_empty() {
        record.shift_remove("grpc_url");
    } else {
        record.insert("grpc_url".into(), Json::Str(grpc_url.to_string()));
    }
    if extra_urls.is_empty() {
        record.shift_remove("extra_urls");
    } else {
        let list = extra_urls.iter().map(|u| Json::Str(u.clone())).collect();
        record.insert("extra_urls".into(), Json::Array(list));
    }
    let record = Json::Object(record);
    let mut next = current.to_vec();
    if existing.is_none() {
        next.push(record);
    } else {
        for h in next.iter_mut().filter(|h| name_of(h) == Some(name)) {
            *h = record.clone();
        }
    }
    Ok(next)
}

/// Kilit + oku + yaz (engelleyici; çağıran `spawn_blocking`).
pub fn apply(docs: &StateDocs, path: &Path, draft: &Draft) -> Outcome {
    let Ok(_lock) = FileLock::acquire(path) else {
        return Outcome::Pass;
    };
    let current = match docs.read("hosts", path) {
        Read::Value(Json::Array(a)) => a,
        Read::Missing => Vec::new(),
        _ => return Outcome::Pass,
    };
    if !current.iter().all(|h| name_of(h).is_some()) {
        return Outcome::Pass;
    }
    match upsert(&current, draft) {
        Err(e) => Outcome::Refused(e),
        Ok(next) => match docs.write("hosts", path, &Json::Array(next), Some(0o600)) {
            Ok(_) => Outcome::Saved,
            Err(_) => Outcome::Pass,
        },
    }
}

fn reply(error: Option<&str>) -> RouteResponse {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(error.is_none()));
    if let Some(e) = error {
        m.insert("error".into(), Json::Str(e.into()));
    }
    crate::respond(200, &Json::Object(m))
}

pub struct HostsSaveHook {
    state_dir: PathBuf,
    docs: Arc<StateDocs>,
    wake: Arc<dyn WakeSink>,
}

impl HostsSaveHook {
    /// `docs` YAZABİLİR olmalı.
    pub fn new(state_dir: PathBuf, docs: Arc<StateDocs>, wake: Arc<dyn WakeSink>) -> HostsSaveHook {
        HostsSaveHook {
            state_dir,
            docs,
            wake,
        }
    }

    /// `None` = Python'a.
    pub async fn save(&self, bytes: &[u8]) -> Option<RouteResponse> {
        let req = parse(bytes)?;
        if !certain(&req) {
            return None;
        }
        let ports = reach_ports(&self.state_dir)?;
        // Poller bir reach adresini `base_url` yapabilir; aynı adresle yeniden kayıt Python'da izinli (mevcut kayda bakar).
        if cops_hosts::guard::is_reach_loopback(
            py_strip(&req.base_url).trim_end_matches('/'),
            &ports,
        ) {
            return None;
        }
        let draft = match Draft::new(
            &req.name,
            &req.base_url,
            &req.token,
            &req.grpc_url,
            &req.extra_urls,
            &ports,
        )
        .await
        {
            Ok(d) => d,
            Err(e) => return Some(reply(Some(e.message(req.lang)))),
        };
        let (docs, path) = (self.docs.clone(), self.state_dir.join("hosts.json"));
        let wake = self.wake.clone();
        let out = tokio::task::spawn_blocking(move || {
            let out = apply(&docs, &path, &draft);
            if matches!(out, Outcome::Saved) {
                wake.wake();
            }
            out
        })
        .await
        .ok()?;
        match out {
            Outcome::Pass => None,
            Outcome::Saved => Some(reply(None)),
            Outcome::Refused(e) => Some(reply(Some(e.message(req.lang)))),
        }
    }
}

impl RouteHook for HostsSaveHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "POST" && view.path == PATH).then_some(BODY_LIMIT)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal") })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move { self.save(&req.body.ok()?).await })
    }

    /// Adres başına DNS denetimi en çok 5 sn + kilit 30 sn.
    fn timeout(&self) -> Duration {
        Duration::from_secs(90)
    }
}
