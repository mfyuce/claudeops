//! C7 dilim 7 (U1): `usage_state.json` yazıcısı (Python `usage_state.set_all` + `auth_backoff`). Tüm sağlayıcıların kullanım okumasının TEK kaynağı;
//! `usage_refresh` yürütücüsünün (U2-U4) çıktısı buraya yazılır. Dosya `CLAUDEOPS_DIR/usage_state.json` (0600), kilit `usage_state.json.lock` (Python `file_lock`
//! ile aynı dosya). Okunamayan sağlayıcı eski BAŞARILI değeri EZMEZ. Çağıran `usage_refresh::exec`.
use cops_state::fsutil::{atomic_write_json, FileLock};
use cops_state::json::{Json, Map};
use cops_state::StateDir;

pub const AUTH_RETRY_SECONDS: f64 = 3600.0;
const FILE: &str = "usage_state.json";

fn load(dir: &StateDir) -> Map {
    std::fs::read_to_string(dir.join(FILE))
        .ok()
        .and_then(|t| Json::parse(&t).ok())
        .and_then(|j| match j {
            Json::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

fn providers_of(cur: &Map) -> Map {
    match cur.get("providers") {
        Some(Json::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

/// Python `set_all(providers, now, source)`. Sözlük olmayan sağlayıcı sonucu atlanır; sözlük olmayan eski kayıt Python'da istisna (`Err`).
pub fn set_all(dir: &StateDir, providers: &Map, now: f64, source: &str) -> Result<(), String> {
    let _l = FileLock::exclusive(&dir.join("usage_state.json.lock")).map_err(|e| e.to_string())?;
    let cur = load(dir);
    let mut provs = providers_of(&cur);
    for (name, res) in providers {
        let Json::Object(res) = res else { continue };
        let old: Map = match provs.get(name) {
            None => Map::new(),
            Some(Json::Object(m)) => m.clone(),
            Some(x) if !x.truthy() => Map::new(),
            Some(_) => return Err(format!("{name}: eski kayıt sözlük değil")),
        };
        let old_avail = old.get("available").is_some_and(Json::truthy);
        let mut new = res.clone();
        if res.get("available").is_some_and(Json::truthy) {
            new.insert("at".into(), Json::Float(now));
            new.insert("ok_at".into(), Json::Float(now));
        } else {
            // art arda ikinci hatada da sakla: ilk hatanın kaydı `available` değildir ama son iyi değeri taşır
            let had_good = old_avail || old.get("stale_data").is_some_and(Json::truthy);
            let mut kept = false;
            if had_good {
                for k in ["entries", "checked_via"] {
                    if let Some(v) = old.get(k) {
                        new.insert(k.into(), v.clone());
                        kept = true;
                    }
                }
            }
            new.insert("at".into(), Json::Float(now));
            let ok_at = match old.get("ok_at").filter(|v| v.truthy()) {
                Some(v) => v.clone(),
                None if old_avail => old.get("at").cloned().unwrap_or(Json::Null),
                None => Json::Null,
            };
            new.insert("ok_at".into(), ok_at);
            new.insert("stale_data".into(), Json::Bool(kept));
        }
        provs.insert(name.clone(), Json::Object(new));
    }
    let mut out = Map::new();
    out.insert("at".into(), Json::Float(now));
    out.insert("source".into(), Json::Str(source.to_string()));
    out.insert("providers".into(), Json::Object(provs));
    atomic_write_json(&dir.join(FILE), &Json::Object(out), Some(0o600)).map_err(|e| e.to_string())
}

/// Python `auth_backoff(now)`: son denemesi "giriş yok" ile biten ve yeniden deneme vadesi dolmamış sağlayıcılar (sıralı).
pub fn auth_backoff(dir: &StateDir, now: f64) -> Vec<String> {
    let cur = load(dir);
    let mut v: Vec<String> = providers_of(&cur)
        .iter()
        .filter_map(|(n, r)| {
            let Json::Object(r) = r else { return None };
            if r.get("available").is_some_and(Json::truthy)
                || r.get("reason").and_then(Json::as_str) != Some("auth_required")
            {
                return None;
            }
            let at = r.get("at").and_then(Json::as_f64).unwrap_or(0.0);
            let d = now - at;
            (0.0..AUTH_RETRY_SECONDS).contains(&d).then(|| n.clone())
        })
        .collect();
    v.sort();
    v
}
