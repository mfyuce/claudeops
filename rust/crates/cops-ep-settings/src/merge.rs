//! Yama birleştirme (Python `settings._save_settings_locked` + `web._save_settings` / `_settings_byok`).
//!
//! Rust'ın KESİN bildiği biçimler işlenir; yan etkisi (tünel, yönerge eşitleme, `ucli_cost` önbelleği, kullanım kipi) ya da
//! Python'a özgü yorumu (`str(float)`, `str(list)`, `str(dict)`, kimlik doğrulaması) olan her yama [`Outcome::Pass`] ile
//! Python'a bırakılır ve HİÇBİR ŞEY yazılmaz. Sır (`byok` değerleri) günlüğe/yanıta girmez: bu modül hiçbir şey loglamaz.
use cops_state::fsutil::FileLock;
use cops_state::json::{Json, Map};
use cops_state::settings::Settings;
use cops_state::{StateDir, StateDocs};

pub const SETTINGS_PATH: &str = "/api/settings";
pub const BYOK_PATH: &str = "/api/settings/byok";

/// Uç sonucu: `Pass` = Rust kesin bilmiyor, hiçbir şey yazılmadı, Python cevaplasın.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Pass,
    /// 200 gövdesi (Python `json.dumps` biçimi).
    Reply(String),
}

/// Python `_VALID_THEMES`.
const THEMES: [&str; 3] = ["system", "light", "dark"];
/// Python `providers.PROVIDERS` anahtarları (listede olmayan `cli` Python'a: liste büyürse yanlış ret çıkmasın).
const CLIS: [&str; 6] = ["claude", "agy", "codex", "copilot", "shell", "ucli"];
/// Yan etkisi Python'da olan ya da Rust'ın yorumlamadığı anahtarlar. `ucli_services`: Python kaldırılan hizmetin
/// `ucli_key_<hizmet>` dosyasını da siler (575dfc37); Rust'a alınırsa o silme de gelmeli.
const PASS_KEYS: [&str; 7] = [
    "tunnel_protocol",
    "ucli_cost",
    "routing_guidance",
    "routing_guidance_text",
    "usage_mode",
    "ucli_services",
    "store_backend",
];
/// Bir seviye alan alan birleşen bloklar (Python listesiyle aynı).
const BLOCKS: [&str; 17] = [
    "default_model",
    "default_effort",
    "provider_bin",
    "ucli_limits",
    "ucli_web",
    "ucli_script",
    "ucli_cost",
    "ucli_metrics",
    "uzakgoz",
    "derbent",
    "reader",
    "remote_desktop",
    "memory_prv_public",
    "ucli_usage_warn",
    "cli_managed",
    "steward",
    "steward_quota",
];

/// `cops_state::settings` okuyucusunun dict olmayan değeri `{}`e çevirdiği bloklar.
const NORMALIZED: [&str; 10] = [
    "default_model",
    "default_effort",
    "provider_bin",
    "ucli_limits",
    "ucli_web",
    "ucli_script",
    "ucli_cost",
    "ucli_metrics",
    "ucli_usage_warn",
    "cli_managed",
];

fn safe_env_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && (b[0] == b'_' || b[0].is_ascii_uppercase())
        && b.iter()
            .all(|c| *c == b'_' || c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// Blok alanı değeri -> saklanan metin (`None` = alanı kaldır); `Err` = Python'a (yorumu Rust'a ait değil).
fn block_value(cv: &Json) -> Result<Option<String>, ()> {
    let cv = match cv {
        Json::Array(items) => {
            let mut parts = Vec::new();
            for x in items {
                let Json::Str(s) = x else { return Err(()) };
                if !cops_state::pycompat::strip(s).is_empty() {
                    parts.push(s.as_str());
                }
            }
            Json::Str(parts.join(","))
        }
        Json::Bool(b) => Json::Str(if *b { "on" } else { "off" }.into()),
        other => other.clone(),
    };
    match cv {
        Json::Null => Ok(None),
        Json::Str(s) => Ok((!s.is_empty()).then_some(s)),
        Json::Int(i) => Ok(Some(i.to_string())),
        Json::BigInt(t) => Ok(Some(t)),
        Json::Object(m) if m.is_empty() => Ok(None),
        _ => Err(()),
    }
}

/// `byok` yaması ({cli: {ENV: değer}}). `Err` = Python'a.
fn merge_byok(current: &mut Map, patch: &Map) -> Result<(), ()> {
    let mut merged: Map = Map::new();
    if let Some(Json::Object(m)) = current.get("byok") {
        for (ck, cv) in m {
            let Json::Object(inner) = cv else {
                return Err(());
            };
            merged.insert(ck.clone(), Json::Object(inner.clone()));
        }
    }
    for (cli, envs) in patch {
        let Json::Object(envs) = envs else { continue };
        let mut target = match merged.get(cli) {
            Some(Json::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        for (env, val) in envs {
            match val {
                // `/api/settings` yanıtının bool maskesi geri gelirse gerçek anahtar ezilmez (Python düzeltmesiyle aynı)
                Json::Bool(_) => continue,
                Json::Null => {
                    target.shift_remove(env);
                    continue;
                }
                Json::Str(s) if s.is_empty() => {
                    target.shift_remove(env);
                    continue;
                }
                Json::Int(0) => {
                    target.shift_remove(env);
                    continue;
                }
                Json::Str(_) => {}
                _ => return Err(()),
            }
            if !safe_env_name(env) {
                continue;
            }
            if let Json::Str(s) = val {
                target.insert(env.clone(), Json::Str(s.clone()));
            }
        }
        if target.is_empty() {
            merged.shift_remove(cli);
        } else {
            merged.insert(cli.clone(), Json::Object(target));
        }
    }
    current.insert("byok".into(), Json::Object(merged));
    Ok(())
}

/// `stewards` iki seviyeli birleştirme. `Err` = Python'a (`str(float/dict)` yorumu).
fn merge_stewards(current: &mut Map, patch: &Map) -> Result<(), ()> {
    let mut merged: Map = Map::new();
    if let Some(Json::Object(m)) = current.get("stewards") {
        for (sk, sv) in m {
            if let Json::Object(inner) = sv {
                merged.insert(sk.clone(), Json::Object(inner.clone()));
            }
        }
    }
    for (sid, fields) in patch {
        if matches!(fields, Json::Null) {
            merged.shift_remove(sid);
            continue;
        }
        let Json::Object(fields) = fields else {
            continue;
        };
        if !cops_state::steward_settings::valid_custom_id(sid) {
            continue;
        }
        let mut target = match merged.get(sid) {
            Some(Json::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        for (fk, fv) in fields {
            if matches!(fv, Json::Object(_)) {
                return Err(()); // `str(dict)`
            }
            match block_value(fv)? {
                Some(s) => {
                    target.insert(fk.clone(), Json::Str(s));
                }
                None => {
                    target.shift_remove(fk);
                }
            }
        }
        merged.insert(sid.clone(), Json::Object(target));
    }
    current.insert("stewards".into(), Json::Object(merged));
    Ok(())
}

/// `_save_settings_locked` (yalnız Rust'ın bildiği anahtarlar). `Err` = Python'a.
fn merge(current: &mut Map, patch: &Map) -> Result<(), ()> {
    for (k, v) in patch {
        if !cops_state::settings::defaults().contains_key(k) {
            continue;
        }
        if PASS_KEYS.contains(&k.as_str()) {
            return Err(());
        }
        if k == "byok" {
            if let Json::Object(p) = v {
                merge_byok(current, p)?;
            }
            continue; // dict olmayan byok bloğu tümden silmesin
        }
        if k == "stewards" {
            // İKİ seviye {sid: {alan: değer}} (Python `_save_settings_locked`): dict olmayan yama bloğu silmez; `{sid: null}`
            // kimliği siler; geçersiz kimlik/dict olmayan alan kümesi atlanır
            if let Json::Object(p) = v {
                merge_stewards(current, p)?;
            }
            continue;
        }
        match (BLOCKS.contains(&k.as_str()), v) {
            (true, Json::Object(p)) => {
                let mut merged = match current.get(k) {
                    Some(Json::Object(m)) => m.clone(),
                    _ => Map::new(),
                };
                for (ck, cv) in p {
                    match block_value(cv)? {
                        Some(s) => {
                            merged.insert(ck.clone(), Json::Str(s));
                        }
                        None => {
                            merged.shift_remove(ck);
                        }
                    }
                }
                current.insert(k.clone(), Json::Object(merged));
            }
            // yanıt ayar okuyucusunun normalleştirdiği (dict olmayan = `{}`) bloklara dict olmayan değer: Python ham değeri
            // yanıtlar, Rust'ın yanıt yolu normalleştirir; kesin bilinmeyeni Python'a bırak
            (true, _) if NORMALIZED.contains(&k.as_str()) => return Err(()),
            _ => {
                current.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(())
}

fn reply(v: &Json) -> Outcome {
    Outcome::Reply(cops_ep_state::pyjson::dumps(v))
}

fn obj(items: Vec<(&str, Json)>) -> Json {
    Json::Object(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn wire(current: &Map) -> Option<Json> {
    let text = Json::Object(current.clone()).to_compact();
    Some(cops_ep_status::redacted_settings(&Settings::from_text(
        Some(&text),
    )))
}

/// Kilit altında dosyayı oku (Python `_load_settings_uncached` + `_backup_if_corrupt` kararları): yok/boş/boşluk = varsayılan;
/// geçerli nesne = değerler; bozuk/nesne değil/okunamayan/eşlenmemiş vekilli = `None` (Python bozuk yedeğini yazar).
fn load_for_write(dir: &StateDir) -> Option<Map> {
    let text = match std::fs::read_to_string(dir.settings_json()) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };
    if text.trim().is_empty() {
        return Some(Settings::from_text(None).as_map().clone());
    }
    match Json::parse_lossy(&text) {
        Ok((Json::Object(_), false)) => Some(Settings::from_text(Some(&text)).as_map().clone()),
        _ => None,
    }
}

fn save(docs: &StateDocs, dir: &StateDir, patch: &Map) -> Option<Map> {
    let path = dir.settings_json();
    let _lock = FileLock::acquire(&path).ok()?;
    let mut current = load_for_write(dir)?;
    merge(&mut current, patch).ok()?;
    docs.write(
        "settings",
        &path,
        &Json::Object(current.clone()),
        Some(0o600),
    )
    .ok()?;
    Some(current)
}

/// Rust'taki başka yazan uçlar için (`cops-ep-hosts::cli_install`): aynı kilit + birleştirme + belge yazımı. `None` = hiçbir
/// şey yazılmadı.
pub fn save_patch(docs: &StateDocs, dir: &StateDir, patch: &Map) -> Option<()> {
    save(docs, dir, patch).map(|_| ())
}

/// `host` yok/boş/`local` mi (Python `_host_from_body`); metin olmayan değer Python'a.
fn local_host(data: &Map) -> Option<bool> {
    match data.get("host") {
        None | Some(Json::Null) => Some(true),
        Some(Json::Str(s)) => {
            let h = cops_state::pycompat::strip(s);
            Some(h.is_empty() || h == "local")
        }
        Some(Json::Bool(false)) | Some(Json::Int(0)) => Some(true),
        _ => None,
    }
}

fn byok_error(msg: &str) -> Outcome {
    reply(&obj(vec![("ok", Json::Bool(false)), ("error", msg.into())]))
}

fn byok_status(dir: &StateDir) -> Option<Json> {
    let current = load_for_write(dir)?;
    wire(&current)?.get("byok").cloned()
}

/// Uç işleyicisi. `docs` YAZABİLİR olmalı (salt okuma `StateDocs` yazımı reddeder -> `Pass`).
pub fn apply(docs: &StateDocs, dir: &StateDir, path: &str, body: &[u8]) -> Outcome {
    let Ok(text) = std::str::from_utf8(body) else {
        return Outcome::Pass;
    };
    let text = if text.is_empty() { "{}" } else { text };
    let Ok(Json::Object(data)) = Json::parse(text) else {
        return Outcome::Pass;
    };
    match path {
        SETTINGS_PATH => {
            if let Some(t) = data.get("theme") {
                let ok = match t {
                    Json::Null => true,
                    Json::Str(s) => THEMES.contains(&s.as_str()),
                    _ => false,
                };
                if !ok {
                    return Outcome::Pass;
                }
            }
            let patch: Map = data
                .iter()
                .filter(|(k, _)| k.as_str() != "lang")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let Some(current) = save(docs, dir, &patch) else {
                return Outcome::Pass;
            };
            let Some(w) = wire(&current) else {
                return Outcome::Pass;
            };
            reply(&obj(vec![("ok", Json::Bool(true)), ("settings", w)]))
        }
        BYOK_PATH => {
            if local_host(&data) != Some(true) {
                return Outcome::Pass;
            }
            if !data.contains_key("value") {
                return match byok_status(dir) {
                    Some(b) => reply(&obj(vec![("ok", Json::Bool(true)), ("byok", b)])),
                    None => Outcome::Pass,
                };
            }
            let (cli, env, value) = (data.get("cli"), data.get("env"), data.get("value"));
            let cli = match cli {
                Some(Json::Str(c)) if CLIS.contains(&c.as_str()) => c.clone(),
                Some(Json::Str(_)) | None => return Outcome::Pass,
                Some(_) => return byok_error("unknown cli"),
            };
            let env = match env {
                Some(Json::Str(e)) if safe_env_name(e) => e.clone(),
                _ => return byok_error("invalid env name"),
            };
            let value = match value {
                Some(Json::Str(v)) if !v.contains(['\r', '\n', '\0']) => v.clone(),
                _ => return byok_error("value must be a single-line string"),
            };
            let mut inner = Map::new();
            inner.insert(env, Json::Str(value));
            let mut by_cli = Map::new();
            by_cli.insert(cli, Json::Object(inner));
            let mut patch = Map::new();
            patch.insert("byok".into(), Json::Object(by_cli));
            let Some(current) = save(docs, dir, &patch) else {
                return Outcome::Pass;
            };
            let Some(w) = wire(&current) else {
                return Outcome::Pass;
            };
            let byok = w.get("byok").cloned().unwrap_or_else(Json::object);
            reply(&obj(vec![("ok", Json::Bool(true)), ("byok", byok)]))
        }
        _ => Outcome::Pass,
    }
}
