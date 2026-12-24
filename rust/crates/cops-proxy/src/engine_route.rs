//! C8c yönlendirme kararı (TBD#488, tasarım 3.4): motor sınıfı değnekçi uçlarında kimliği çözer ve bayrağı `engine=rust`
//! olan kimliği `cops-stewardd`ye, öbürünü Python'a yollar. SAF karar; HTTP bağlantısı `copsd::engine_proxy`de (yalnız
//! durum dizininde [`ACTIVATION_FILE`] varsa kaydedilir, varsayılan KAPALI). Kimlik kuralı Python `http_post` ile aynı:
//! gövde `steward`, yoksa sorgu, yoksa `default`.
use serde_json::Value;

/// Yönlendirme anahtarı (durum dizininde bu adlı dosya = açık; içerik: adres ve gizli dosya yolu).
pub const ACTIVATION_FILE: &str = "front_steward_engine";

/// Kimliğe bağlı OLMAYAN (makine geneli ya da reviewer) `/api/steward/*` uçları: her zaman Python. Python kapısı bunlarda `rust`
/// kimliği reddetmez (GET'ler kapısız, `panic` istisna). `quota` burada DEĞİL: ayar makine geneli ama Python yazımı isteğin
/// kimliğine göre reddeder (`engine_rust`), okuma da yazma da yalnız belgeye dayanır.
const MACHINE_WIDE: [&str; 3] = [
    "/api/steward/list",
    "/api/steward/services",
    "/api/steward/panic",
];

/// Motorun kendi durum ucu: kimliksiz biçimi TÜM kimlikleri gösterir ve yalnız `cops-stewardd`de vardır; en az bir Rust kimliği
/// varken kimliğe bakılmadan oraya gider (karar `copsd::engine_proxy`de).
pub const ENGINE_STATUS: &str = "/api/steward/engine/status";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Python,
    Stewardd,
}

/// Gövde ya da sorgu çözülemedi (resources.rs ile aynı: istek reddedilir).
#[derive(Debug, PartialEq, Eq)]
pub struct BadRoute;

fn qs_first(raw: &str, key: &str) -> String {
    raw.split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.replace('+', " "))
        .unwrap_or_default()
}

/// `rust_of(sid)`: kimliğin bayrağı `rust` mı. `question_sid(id)`: `/q/<id>` sorusunun kimliği (bilinmiyorsa `None` = Python).
pub fn route(
    path: &str,
    raw_query: &str,
    body: Option<&[u8]>,
    rust_of: &dyn Fn(&str) -> bool,
    question_sid: &dyn Fn(&str) -> Option<String>,
) -> Result<Route, BadRoute> {
    let pick = |sid: String| {
        if sid.trim().is_empty() {
            "default".to_string()
        } else {
            sid.trim().to_string()
        }
    };
    let sid = if let Some(id) = path.strip_prefix("/q/") {
        match question_sid(id.split('/').next().unwrap_or("")) {
            Some(s) => s,
            None => return Ok(Route::Python),
        }
    } else if path.starts_with("/api/steward/") {
        if MACHINE_WIDE.contains(&path) || path.starts_with("/api/steward/review/") {
            return Ok(Route::Python);
        }
        let from_body = match body {
            None | Some([]) => None,
            Some(b) => {
                let v: Value = serde_json::from_slice(b).map_err(|_| BadRoute)?;
                match v.get("steward") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
                    Some(Value::String(_)) => None,
                    Some(_) => return Err(BadRoute),
                }
            }
        };
        pick(from_body.unwrap_or_else(|| qs_first(raw_query, "steward")))
    } else {
        return Ok(Route::Python);
    };
    Ok(if rust_of(&sid) {
        Route::Stewardd
    } else {
        Route::Python
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(path: &str, q: &str, body: Option<&str>) -> Result<Route, BadRoute> {
        route(
            path,
            q,
            body.map(str::as_bytes),
            &|s| s == "iso" || s == "default",
            &|id| (id == "q9").then(|| "iso".to_string()),
        )
    }

    #[test]
    fn sid_from_body_then_query_then_default() {
        assert_eq!(
            r("/api/steward/answer", "", Some(r#"{"steward":"iso"}"#)),
            Ok(Route::Stewardd)
        );
        assert_eq!(
            r("/api/steward/answer", "steward=iso", None),
            Ok(Route::Stewardd)
        );
        assert_eq!(
            r(
                "/api/steward/answer",
                "steward=x",
                Some(r#"{"steward":"iso"}"#)
            ),
            Ok(Route::Stewardd),
            "gövde önce"
        );
        assert_eq!(
            r(
                "/api/steward/answer",
                "steward=iso",
                Some(r#"{"steward":"other"}"#)
            ),
            Ok(Route::Python)
        );
        assert_eq!(
            r("/api/steward/answer", "", Some("{}")),
            Ok(Route::Stewardd),
            "default de Rust olabilir"
        );
        assert_eq!(
            r("/api/steward/state", "steward=other", None),
            Ok(Route::Python)
        );
    }

    #[test]
    fn machine_wide_review_and_foreign_paths_stay_python() {
        for p in [
            "/api/steward/list",
            "/api/steward/services",
            "/api/steward/panic",
            "/api/steward/review/run",
            "/api/status",
        ] {
            assert_eq!(r(p, "steward=iso", None), Ok(Route::Python), "{p}");
            assert_eq!(r(p, "", Some("{}")), Ok(Route::Python), "{p}");
        }
    }

    /// Python `quota` yazımını isteğin kimliğine göre reddeder: Rust kimliğininki motora gider.
    #[test]
    fn quota_follows_the_request_identity() {
        let p = "/api/steward/quota";
        assert_eq!(r(p, "", Some("{}")), Ok(Route::Stewardd));
        assert_eq!(r(p, "", Some(r#"{"steward":"other"}"#)), Ok(Route::Python));
    }

    #[test]
    fn question_page_follows_owner() {
        assert_eq!(r("/q/q9", "k=x", None), Ok(Route::Stewardd));
        assert_eq!(r("/q/unknown", "", None), Ok(Route::Python));
    }

    #[test]
    fn bad_body_is_rejected() {
        assert_eq!(r("/api/steward/answer", "", Some("{bozuk")), Err(BadRoute));
        assert_eq!(
            r("/api/steward/answer", "", Some(r#"{"steward":5}"#)),
            Err(BadRoute)
        );
    }
}
