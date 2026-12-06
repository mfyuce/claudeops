//! Uçların ortak okuyucuları: ayar, değnekçi kimliği, durum belgesi. Hepsinde `None` = "Python'a bırak".
use cops_state::settings::Settings;
use cops_state::statedocs::{read_file, Read};
use cops_state::{pycompat, Backend, Json, Map, StateDocs};
use std::path::PathBuf;

/// `load_settings()`: dosya yoksa varsayılanlar. Okunamayan, UTF-8/JSON/nesne olmayan ya da eşlenmemiş vekil içeren dosyada
/// `None` (Python son iyi `store_backend`i belleğinde tutar; Rust bilemez).
pub fn settings(docs: &StateDocs) -> Option<Settings> {
    let text = match std::fs::read(docs.dir().settings_json()) {
        Ok(b) => Some(String::from_utf8(b).ok()?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return None,
    };
    if let Some(t) = &text {
        Json::parse(t).ok()?.as_object()?;
    }
    Some(Settings::from_text(text.as_deref()))
}

/// Sorgudaki ilk boş olmayan değer (`(qs.get(k) or [""])[0]`).
pub fn param(raw_query: &str, key: &str) -> Option<String> {
    cops_auth::query_param(raw_query, key)
}

/// Kırpılmış değer (`g(k).strip()`).
pub fn stripped(raw_query: &str, key: &str) -> String {
    pycompat::strip(&param(raw_query, key).unwrap_or_default()).to_string()
}

/// `_ctx_for(qs).sid`. Bilinmeyen/geçersiz kimlik `None` (Python `unknown steward` yanıtını verir).
pub fn sid(docs: &StateDocs, raw_query: &str) -> Option<String> {
    let Some(raw) = param(raw_query, "steward") else {
        return Some("default".into());
    };
    let sid = pycompat::strip(&raw);
    if sid != "default" && !settings(docs)?.steward_ids().iter().any(|s| s == sid) {
        return None;
    }
    Some(sid.to_string())
}

/// `sw.paths_for(sid).root`; `sid` [`sid`]den gelmeli (geçerli kimlik).
pub fn root(docs: &StateDocs, sid: &str) -> PathBuf {
    let base = docs.dir().join("steward");
    if sid == "default" {
        base
    } else {
        base.join("stewards").join(sid)
    }
}

/// Durum belgesi okuması: `Some(None)` = yok. `None` = Python'a: bozuk ya da eşlenmemiş vekilli içerik, açılamayan DB,
/// `dual` kipte bozuk ayna (Python kanıt yedeği alır).
pub fn load(docs: &StateDocs, path: &std::path::Path) -> Option<Option<Json>> {
    let backend = docs.backend();
    if backend != Backend::Files {
        docs.read_only_store().ok()?;
        if backend == Backend::Dual && read_file(path) == Read::Corrupt {
            return None;
        }
    }
    match docs.read(&docs.name_for(path), path) {
        Read::Value(v) => Some(Some(v)),
        Read::Missing => Some(None),
        Read::Corrupt | Read::Lossy(_) => None,
    }
}

/// Python'un farklı davranabileceği sayı var mı: `i64`e sığmayan tam sayı (4300 hane sınırı).
pub fn has_big_int(v: &Json) -> bool {
    match v {
        Json::BigInt(_) => true,
        Json::Array(a) => a.iter().any(has_big_int),
        Json::Object(m) => m.values().any(has_big_int),
        _ => false,
    }
}

/// `{"ok": ..}` biçimli nesne kurar (sıra korunur).
pub fn object<const N: usize>(fields: [(&str, Json); N]) -> Json {
    let mut m = Map::new();
    for (k, v) in fields {
        m.insert(k.to_string(), v);
    }
    Json::Object(m)
}

/// `{"ok": false, "error": e}`.
pub fn error(e: &str) -> Json {
    object([("ok", Json::Bool(false)), ("error", Json::from(e))])
}

/// Python'un farklı yazacağı sayı var mı (`i64` dışı, NaN/Inf: `1e400` Python'da `inf` olur ve `NaN`/`Infinity` yazılır).
pub fn unsafe_number(v: &Json) -> bool {
    match v {
        Json::Float(f) => !f.is_finite(),
        Json::BigInt(_) => true,
        Json::Array(a) => a.iter().any(unsafe_number),
        Json::Object(m) => m.values().any(unsafe_number),
        _ => false,
    }
}
