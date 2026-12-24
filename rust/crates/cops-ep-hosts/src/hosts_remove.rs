//! `POST /api/hosts/remove` (rsremote, TODO "Rust dalga 4"; anahtar `front_hosts_remove`, varsayılan KAPALI): Python
//! `web.py` + `hosts.remove_host`. İdempotent silme: kayıtlı olmayan ad da `{"ok": true}`. `hosts.json.lock` `flock` altında
//! oku, `name` eşleşen kayıtları ele, kalan kayıtlar BAYT-ÖZDEŞ JSON değerleriyle (tanınmayan alanlar dahil) `hosts` belgesine
//! yaz (`StateDocs`: DB doğruluk kaynağı + dosya aynası, 0600). Bozuk belge (liste değil) ya da düzensiz kayıt (nesne değil /
//! adsız; Python önce ham dosyayı yedekler) ve bozuk gövde Python'a BIRAKILIR: hiçbir şey yazılmaz. Değişiklik yoksa yazılmaz
//! (Python aynı içeriği yeniden yazar; gözlenebilir fark yok). Yazımdan sonra `/ws` yayıncısı uyandırılır (`_json_notify`).
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse, WakeSink};
use cops_state::fsutil::FileLock;
use cops_state::statedocs::Read;
use cops_state::{Json, StateDocs};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const PATH: &str = "/api/hosts/remove";
pub const ACTIVATION_FILE: &str = "front_hosts_remove";
/// Python `MAX_JSON_BODY_BYTES` altı: gövde küçüktür.
const BODY_LIMIT: usize = 64 * 1024;

pub fn enabled(state_dir: &std::path::Path) -> bool {
    state_dir.join(ACTIVATION_FILE).is_file()
}

/// Gövde: `(name)`. Python `str(data.get("name", ""))`: yalnız metin ya da yok kabul edilir (sayı/null `str()` biçimi
/// Python'da), nesne değil / bozuk JSON da Python'a.
pub fn parse(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = if text.trim().is_empty() { "{}" } else { text };
    let v: Value = serde_json::from_str(text).ok()?;
    match v.as_object()?.get("name") {
        None => Some(String::new()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => None,
    }
}

/// Saf çekirdek. `None` = Python'a bırak (liste değil / düzensiz kayıt). `Some(None)` = silinecek kayıt yok.
pub fn remove_raw(doc: &Value, name: &str) -> Option<Option<Value>> {
    let arr = doc.as_array()?;
    let regular = |h: &Value| {
        h.as_object()
            .is_some_and(|o| o.get("name").is_some_and(Value::is_string))
    };
    if !arr.iter().all(regular) {
        return None;
    }
    let kept: Vec<Value> = arr
        .iter()
        .filter(|h| h.get("name").and_then(Value::as_str) != Some(name))
        .cloned()
        .collect();
    Some((kept.len() != arr.len()).then_some(Value::Array(kept)))
}

pub enum Outcome {
    Pass,
    Done { changed: bool },
}

/// Kilit + oku + yaz (engelleyici; çağıran `spawn_blocking`).
pub fn apply(docs: &StateDocs, path: &std::path::Path, name: &str) -> Outcome {
    let Ok(_lock) = FileLock::acquire(path) else {
        return Outcome::Pass;
    };
    let cur = match docs.read("hosts", path) {
        Read::Value(j) => match serde_json::to_value(&j) {
            Ok(v) => v,
            Err(_) => return Outcome::Pass,
        },
        Read::Missing => Value::Array(Vec::new()),
        _ => return Outcome::Pass,
    };
    match remove_raw(&cur, name) {
        None => Outcome::Pass,
        Some(None) => Outcome::Done { changed: false },
        Some(Some(next)) => {
            let Ok((obj, false)) = Json::parse_lossy(&next.to_string()) else {
                return Outcome::Pass;
            };
            match docs.write("hosts", path, &obj, Some(0o600)) {
                Ok(_) => Outcome::Done { changed: true },
                Err(_) => Outcome::Pass,
            }
        }
    }
}

pub struct HostsRemoveHook {
    docs: Arc<StateDocs>,
    path: PathBuf,
    wake: Arc<dyn WakeSink>,
}

impl HostsRemoveHook {
    /// `docs` YAZABİLİR olmalı (salt okuma `StateDocs` yazamaz: hepsi Python'a gider).
    pub fn new(docs: Arc<StateDocs>, path: PathBuf, wake: Arc<dyn WakeSink>) -> HostsRemoveHook {
        HostsRemoveHook { docs, path, wake }
    }
}

impl RouteHook for HostsRemoveHook {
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
        Box::pin(async move {
            let bytes = req.body.ok()?;
            let name = parse(&bytes)?;
            let (docs, path) = (self.docs.clone(), self.path.clone());
            let out = tokio::task::spawn_blocking(move || apply(&docs, &path, &name))
                .await
                .ok()?;
            match out {
                Outcome::Pass => None,
                Outcome::Done { .. } => {
                    self.wake.wake();
                    Some(RouteResponse {
                        status: 200,
                        headers: vec![(
                            "Content-Type".into(),
                            "application/json; charset=utf-8".into(),
                        )],
                        body: br#"{"ok": true}"#.to_vec(),
                    })
                }
            }
        })
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(15)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remove_keeps_other_records_verbatim() {
        let doc = json!([
            {"name": "a", "base_url": "http://a", "token": "t", "future": 1},
            {"name": "b", "base_url": "http://b", "token": "u", "extra_urls": 5}
        ]);
        let out = remove_raw(&doc, "a").unwrap().unwrap();
        assert_eq!(out, json!([doc[1].clone()]));
    }

    #[test]
    fn unknown_name_changes_nothing() {
        assert_eq!(remove_raw(&json!([{"name": "a"}]), "z"), Some(None));
        assert_eq!(remove_raw(&json!([]), ""), Some(None));
    }

    #[test]
    fn corrupt_or_irregular_goes_to_python() {
        assert_eq!(remove_raw(&json!({"a": 1}), "a"), None);
        assert_eq!(remove_raw(&json!([{"name": "a"}, 3]), "a"), None);
        assert_eq!(remove_raw(&json!([{"base_url": "x"}]), "a"), None);
        assert_eq!(remove_raw(&json!([{"name": 5}]), "a"), None);
    }

    #[test]
    fn body_parse_is_narrow() {
        assert_eq!(parse(br#"{"name":"a"}"#), Some("a".into()));
        assert_eq!(parse(b""), Some(String::new()));
        assert_eq!(parse(br#"{}"#), Some(String::new()));
        assert_eq!(parse(br#"{"name":5}"#), None);
        assert_eq!(parse(b"[1]"), None);
        assert_eq!(parse(b"{bad"), None);
    }
}
