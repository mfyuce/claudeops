//! G7 dilim 46: `settings.json` yama yazımı (Python `settings.save_settings` -> `_save_settings_locked`) ALT KÜMESİ. Yalnız
//! ayar uçlarının (`config`, `quota`, `enable`, `identity/create|remove`) yazdığı üç blok işlenir: `steward` ve `steward_quota`
//! (tek seviye alan alan birleşme) ile `stewards` (iki seviye: kimlik -> alan; `{kimlik: null}` kimliği siler). Başka anahtar
//! içeren yama `None` (= çağıran Python'a bırakır). Kural ve çıktı `cops-ep-settings::merge` ile AYNI model: kilit altında dosya
//! okunur (yok/boş = varsayılanlar; bozuk/nesne olmayan/eşlenmemiş vekilli = `None`, Python bozuk yedeğini yazar), yama
//! birleşir, TÜM ayarlar (varsayılanlarla) `StateDocs::write("settings", ..)` ile 0600 yazılır (files/dual/db).
use cops_state::fsutil::FileLock;
use cops_state::settings::Settings;
use cops_state::steward_settings::valid_custom_id;
use cops_state::{pycompat, Json, Map, StateDocs};

/// Yamanın kimlik düzeyi işlemi (`stewards` bloğu).
#[derive(Debug, Clone)]
pub enum StewardsOp {
    /// `{sid: {alan: değer}}`: alan alan birleşir; boş/`null` değer alanı kaldırır.
    Fields(String, Map),
    /// `{sid: None}`: kimliği siler.
    Remove(String),
}

/// Yama: `steward` / `steward_quota` blok alanları ve `stewards` işlemleri.
#[derive(Debug, Clone, Default)]
pub struct Patch {
    pub steward: Option<Map>,
    pub steward_quota: Option<Map>,
    pub stewards: Vec<StewardsOp>,
}

/// Blok alanı değeri -> saklanan metin (`None` = alanı kaldır). `Err` = Rust'ın bilmediği tür (Python'a).
fn block_value(cv: &Json) -> Result<Option<String>, ()> {
    // Python: liste -> `",".join(str(x) for x in cv if str(x).strip())`; bool -> on/off
    let cv = match cv {
        Json::Array(items) => Json::Str(
            items
                .iter()
                .map(pycompat::str_of)
                .filter(|t| !pycompat::strip(t).is_empty())
                .collect::<Vec<_>>()
                .join(","),
        ),
        Json::Bool(b) => Json::Str(if *b { "on" } else { "off" }.into()),
        other => other.clone(),
    };
    // `if cv or (isinstance(cv, (int, float)) and not bool)`: sayısal 0 geçerlidir
    Ok(match &cv {
        Json::Null => None,
        Json::Str(s) if s.is_empty() => None,
        Json::Object(m) if m.is_empty() => None,
        Json::Int(_) | Json::BigInt(_) | Json::Float(_) => Some(pycompat::str_of(&cv)),
        other if other.truthy() => Some(pycompat::str_of(other)),
        _ => None,
    })
}

/// `stewards` alan değeri: `fv is not None and fv != ""` ise `str(fv)`.
fn steward_field_value(fv: &Json) -> Option<String> {
    let fv = match fv {
        Json::Array(items) => Json::Str(
            items
                .iter()
                .map(pycompat::str_of)
                .filter(|t| !pycompat::strip(t).is_empty())
                .collect::<Vec<_>>()
                .join(","),
        ),
        Json::Bool(b) => Json::Str(if *b { "on" } else { "off" }.into()),
        other => other.clone(),
    };
    match &fv {
        Json::Null => None,
        Json::Str(s) if s.is_empty() => None,
        other => Some(pycompat::str_of(other)),
    }
}

/// Kilit altında dosyayı oku (`cops-ep-settings::load_for_write` ile aynı kararlar).
fn load_for_write(docs: &StateDocs) -> Option<Map> {
    let path = docs.dir().settings_json();
    let text = match std::fs::read_to_string(&path) {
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

fn merge_block(current: &mut Map, block: &str, fields: &Map) -> Option<()> {
    let mut merged = match current.get(block) {
        Some(Json::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    for (ck, cv) in fields {
        match block_value(cv).ok()? {
            Some(s) => {
                merged.insert(ck.clone(), Json::Str(s));
            }
            None => {
                merged.shift_remove(ck);
            }
        }
    }
    current.insert(block.into(), Json::Object(merged));
    Some(())
}

fn merge_stewards(current: &mut Map, ops: &[StewardsOp]) -> Option<()> {
    let mut merged: Map = match current.get("stewards") {
        Some(Json::Object(m)) => m
            .iter()
            .filter(|(_, v)| v.as_object().is_some())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        _ => Map::new(),
    };
    for op in ops {
        match op {
            StewardsOp::Remove(sid) => {
                merged.shift_remove(sid);
            }
            StewardsOp::Fields(sid, fields) => {
                if !valid_custom_id(sid) {
                    continue;
                }
                let mut target = match merged.get(sid) {
                    Some(Json::Object(m)) if !m.is_empty() => m.clone(),
                    _ => Map::new(),
                };
                for (fk, fv) in fields {
                    match steward_field_value(fv) {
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
        }
    }
    current.insert("stewards".into(), Json::Object(merged));
    Some(())
}

/// `save_settings(patch)`: kilit + oku-birleştir-yaz. `None` = hiçbir şey yazılmadı (bozuk/okunamayan dosya, kilit ya da
/// yazım hatası, bilinmeyen değer türü): çağıran Python'a bırakır.
pub fn save(docs: &StateDocs, patch: &Patch) -> Option<()> {
    let path = docs.dir().settings_json();
    let _lock = FileLock::acquire(&path).ok()?;
    let mut current = load_for_write(docs)?;
    // Python yama anahtarlarını `patch.items()` sırasıyla uygular; her çağrıda tek anahtar var (ayrı çağrılar)
    if let Some(f) = &patch.steward {
        merge_block(&mut current, "steward", f)?;
    }
    if let Some(f) = &patch.steward_quota {
        merge_block(&mut current, "steward_quota", f)?;
    }
    if !patch.stewards.is_empty() {
        merge_stewards(&mut current, &patch.stewards)?;
    }
    crate::post::mark_applied();
    docs.write("settings", &path, &Json::Object(current), Some(0o600))
        .ok()?;
    Some(())
}

/// Ön denetim (yazmadan): ayar dosyası yazılabilir biçimde mi? Çağıran, yan etkiden ÖNCE `None`u yakalamak için kullanır.
pub fn writable(docs: &StateDocs) -> bool {
    load_for_write(docs).is_some()
}
