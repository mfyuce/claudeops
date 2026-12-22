//! C7 dilim 3: `periodic.json` ayarı (Python `periodic.load_config/_validate/set_config/add_custom/remove_custom`, saf: dosya G/Ç'si çağıranda).
//! Python'un tür yorumunun (`str(x)`, `float(x)`, `int(x)`) Rust'ın bilmediği biçimi [`Fail::Pass`]: çağıran Python'a bırakır ve
//! HİÇBİR ŞEY yazmaz. İş varsayılanları `data/defaults.json` (Python `JOBS`/`CUSTOM_DEFAULTS`'tan üretildi; sürüklenmeyi
//! `tests/config_parity.rs` yakalar).
use crate::schedule::{parse_cron, pyfloat, Unsupported};
use cops_state::json::{py_float_repr, Json, Map};
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub struct Defaults {
    pub jobs: Vec<(String, Map)>,
    pub custom: Map,
    pub light: Vec<String>,
}

pub fn defaults() -> &'static Defaults {
    static D: OnceLock<Defaults> = OnceLock::new();
    D.get_or_init(|| {
        let Ok(Json::Object(doc)) = Json::parse(include_str!("../data/defaults.json")) else {
            unreachable!("data/defaults.json bozuk")
        };
        let obj = |k: &str| match doc.get(k) {
            Some(Json::Object(m)) => m.clone(),
            _ => unreachable!("defaults.json {k}"),
        };
        let jobs = obj("jobs")
            .into_iter()
            .map(|(n, v)| match v {
                Json::Object(m) => (n, m),
                _ => unreachable!(),
            })
            .collect();
        let light = match doc.get("light") {
            Some(Json::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
            _ => unreachable!(),
        };
        Defaults {
            jobs,
            custom: obj("custom"),
            light,
        }
    })
}

pub fn builtin(name: &str) -> Option<&'static Map> {
    defaults()
        .jobs
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, m)| m)
}

/// Python hatası karşılığı: `Pass` = Rust kesin bilmiyor; `Value`/`Key` = `ValueError`/`KeyError` (mesajı Python `str(e)`).
#[derive(Debug, PartialEq)]
pub enum Fail {
    Pass,
    Value(String),
    Key(String),
}
impl From<Unsupported> for Fail {
    fn from(_: Unsupported) -> Fail {
        Fail::Pass
    }
}
type R<T> = Result<T, Fail>;

impl Fail {
    /// `{"ok": false, "error": str(e)}` içindeki hata metni. `KeyError`ün `str`'i mesajın `repr`i (tek tırnaklı).
    pub fn message(&self) -> Option<String> {
        match self {
            Fail::Pass => None,
            Fail::Value(m) => Some(m.clone()),
            Fail::Key(m) => {
                // repr kaçışı gerektirmeyen metin: tek tırnak/ters bölü/denetim karakteri/ASCII dışı yok.
                if m.chars().any(|c| {
                    c == '\''
                        || c == '\\'
                        || c.is_control()
                        || !c.is_ascii() && !c.is_alphabetic() && c != ' '
                }) {
                    None
                } else {
                    Some(format!("'{m}'"))
                }
            }
        }
    }
}

/// job -> Rust'ın kendi kaydındaki `enabled` (devredilmiş işler; boş = hiçbiri).
pub type Owners = BTreeMap<String, Json>;

fn dict(v: Option<&Json>) -> Map {
    match v {
        Some(Json::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

fn id_ok(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// Python `load_config`: her iş için varsayılanlarla birleşmiş tam ayar (+`_builtin`). Devredilmiş işte `enabled` Rust kaydından.
pub fn load_config(raw: &Map, owners: &Owners) -> indexmap::IndexMap<String, Map> {
    let d = defaults();
    let stored = dict(raw.get("jobs"));
    let mut out = indexmap::IndexMap::new();
    for (name, defs) in &d.jobs {
        let mut cfg = defs.clone();
        if let Some(Json::Object(s)) = stored.get(name) {
            for (k, v) in s {
                if defs.contains_key(k) {
                    cfg.insert(k.clone(), v.clone());
                }
            }
        }
        if let Some(e) = owners.get(name) {
            cfg.insert("enabled".into(), e.clone());
        }
        cfg.insert("_builtin".into(), Json::Bool(true));
        out.insert(name.clone(), cfg);
    }
    for (cid, c) in dict(raw.get("custom")) {
        let Json::Object(c) = c else { continue };
        if !id_ok(&cid) || out.contains_key(&cid) {
            continue;
        }
        let mut cfg = d.custom.clone();
        for (k, v) in c {
            if d.custom.contains_key(&k) {
                cfg.insert(k, v);
            }
        }
        cfg.insert("_builtin".into(), Json::Bool(false));
        out.insert(cid, cfg);
    }
    out
}

/// Python `str(v)` (yalnız bilinen türler).
fn pystr(v: &Json) -> R<String> {
    Ok(match v {
        Json::Null => "None".into(),
        Json::Bool(true) => "True".into(),
        Json::Bool(false) => "False".into(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) if f.is_finite() => py_float_repr(*f),
        Json::Str(s) => s.clone(),
        _ => return Err(Fail::Pass),
    })
}

fn low_strip(v: &Json) -> R<String> {
    Ok(cops_state::pycompat::strip(&pystr(v)?).to_lowercase())
}

const OFF: [&str; 10] = [
    "off", "0", "false", "no", "hayir", "hayır", "kapali", "kapalı", "none", "",
];

const NUM_FIELDS: [(&str, bool); 11] = [
    ("interval_hours", false),
    ("timeout_s", false),
    ("max_file_mb", false),
    ("max_repo_mb", false),
    ("retry_hours", false),
    ("remote_tgz_keep", true),
    ("cargo_idle_days", false),
    ("scratch_idle_days", false),
    ("scratch_cargo_idle_days", false),
    ("hot_pct", false),
    ("hot_interval_hours", false),
];

fn bad(m: &str) -> Fail {
    Fail::Value(m.to_string())
}

/// `typ(v)` ile pozitiflik/tamsayılık (Python `_validate` sayı döngüsü gövdesi).
fn check_num(k: &str, v: &Json, is_int: bool) -> R<()> {
    let sayi = || bad(&format!("{k} sayı olmalı"));
    let poz = || bad(&format!("{k} pozitif olmalı"));
    // typ(v): hata -> "sayı olmalı"
    let n: f64 = match v {
        Json::Array(_) | Json::Object(_) => return Err(sayi()), // float([])/int({}) TypeError
        Json::Bool(_) | Json::Int(_) | Json::Float(_) => pyfloat(v)?,
        Json::Str(s) => {
            let t = s.trim();
            let intlike = {
                let u = t.strip_prefix(['+', '-']).unwrap_or(t);
                !u.is_empty() && u.bytes().all(|b| b.is_ascii_digit())
            };
            let plain = !t.is_empty()
                && t.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'));
            if is_int && !intlike {
                return if plain && t.parse::<f64>().is_ok() {
                    Err(sayi())
                } else {
                    Err(Fail::Pass)
                };
            }
            if !is_int && !plain {
                return if t.bytes().all(|b| b.is_ascii_alphabetic())
                    && !matches!(t.to_lowercase().as_str(), "nan" | "inf" | "infinity")
                {
                    Err(sayi())
                } else {
                    Err(Fail::Pass)
                };
            }
            match t.parse::<f64>() {
                Ok(f) => f,
                Err(_) => return Err(sayi()), // "1.2.3", "--1": float() ValueError
            }
        }
        Json::Null | Json::BigInt(_) => return Err(Fail::Pass),
    };
    let n = if is_int { n.trunc() } else { n };
    if matches!(v, Json::Bool(_)) || n.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return Err(poz());
    }
    if is_int {
        let orig = match v {
            Json::Str(_) => n, // int("3") == float(cfg[k]) ise tam (float("3")=3.0)
            _ => pyfloat(v)?,
        };
        if orig != n {
            return Err(bad(&format!("{k} tam sayı olmalı")));
        }
    }
    Ok(())
}

/// Python `_validate(cfg)`.
pub fn validate(cfg: &Map) -> R<()> {
    if let Some(v) = cfg.get("remote_tgz_prune") {
        let s = low_strip(v)?;
        if !(s == "on" || s == "dry" || OFF.contains(&s.as_str())) {
            return Err(bad("remote_tgz_prune on|dry|off olmalı"));
        }
    }
    for (k, is_int) in NUM_FIELDS {
        if let Some(v) = cfg.get(k) {
            if matches!(v, Json::Null) || *v == Json::Str(String::new()) {
                continue;
            }
            check_num(k, v, is_int)?;
        }
    }
    if let Some(v) = cfg.get("mode") {
        let s = low_strip(v)?;
        if s != "on" && s != "dry" {
            return Err(bad("mode on|dry olmalı"));
        }
    }
    if let Some(v) = cfg.get("cargo_roots") {
        let ok = matches!(v, Json::Array(a) if a.iter().all(|x| matches!(x, Json::Str(_))));
        if !ok {
            return Err(bad("cargo_roots dize listesi olmalı"));
        }
    }
    if let Some(v) = cfg.get("start") {
        let s = pystr(v)?;
        if !s.is_ascii() {
            return Err(Fail::Pass); // Python `\d` Unicode rakamları
        }
        let b = s.as_bytes();
        let ok = b.len() == 5
            && matches!(b[0], b'0' | b'1' | b'2')
            && b[0..2].iter().all(u8::is_ascii_digit)
            && (b[0] != b'2' || b[1] <= b'3')
            && b[2] == b':'
            && (b'0'..=b'5').contains(&b[3])
            && b[4].is_ascii_digit();
        if !ok {
            return Err(bad("start HH:MM olmalı"));
        }
    }
    let sched = match cfg.get("schedule") {
        None | Some(Json::Null) => String::new(),
        Some(Json::Str(s)) => s.clone(),
        Some(v) if !v.truthy() => String::new(),
        _ => return Err(Fail::Pass),
    };
    if !cops_state::pycompat::strip(&sched).is_empty() && parse_cron(&sched)?.is_none() {
        return Err(bad(
            "schedule geçerli 5 alanlı cron değil (örn. '30 3 * * *')",
        ));
    }
    let one_of = |k: &str, ok: &[&str]| match cfg.get(k) {
        None | Some(Json::Null) => true,
        Some(Json::Str(s)) => ok.contains(&s.as_str()),
        _ => false,
    };
    if !one_of("kind", &["command", "prompt"]) {
        return Err(bad("kind command|prompt olmalı"));
    }
    if !one_of("cli", &["claude"]) {
        return Err(bad(
            "prompt işleri şimdilik yalnız cli=claude (kota bekçisine bağlı)",
        ));
    }
    Ok(())
}

fn obj_or_empty(v: Option<&Json>) -> R<Map> {
    match v {
        Some(Json::Object(m)) => Ok(m.clone()),
        None | Some(Json::Null) => Ok(Map::new()),
        Some(x) if !x.truthy() => Ok(Map::new()),
        _ => Err(Fail::Pass),
    }
}

/// Python `set_config`. `raw` yerinde güncellenir (çağıran yazar). Dönüş: devredilmiş işte `enabled` yaması (Rust kaydına gider).
pub fn set_config(raw: &mut Map, owners: &Owners, name: &str, patch: &Map) -> R<Option<Json>> {
    let cfgs = load_config(raw, owners);
    let Some(cur_cfg) = cfgs.get(name) else {
        return Err(Fail::Key(format!("bilinmeyen iş: {name}")));
    };
    let builtin = cur_cfg.get("_builtin") == Some(&Json::Bool(true));
    let allowed: &Map = if builtin {
        builtin_map(name)
    } else {
        &defaults().custom
    };
    let bucket_key = if builtin { "jobs" } else { "custom" };
    let mut bucket = dict(raw.get(bucket_key));
    let mut cur = obj_or_empty(bucket.get(name))?;
    let mut base = cur_cfg.clone();
    let owned = owners.contains_key(name);
    let mut owner_enabled = None;
    for (k, v) in patch {
        let Some(def) = allowed.get(k) else {
            return Err(Fail::Key(format!("bilinmeyen alan: {k}")));
        };
        let empty = *v == Json::Str(String::new());
        if empty {
            cur.shift_remove(k);
            base.insert(k.clone(), def.clone());
        } else {
            cur.insert(k.clone(), v.clone());
        }
        if owned && k == "enabled" {
            // Python'daki dosya alanı DEVİR İŞARETİ (off) kalır; gerçek değer Rust kaydında.
            cur.insert("enabled".into(), Json::Str("off".into()));
            owner_enabled = Some(if empty { def.clone() } else { v.clone() });
        }
    }
    let mut merged = base.clone();
    for (k, v) in &cur {
        merged.insert(k.clone(), v.clone());
    }
    if owned {
        if let Some(e) = &owner_enabled {
            merged.insert("enabled".into(), e.clone());
        } else if let Some(e) = owners.get(name) {
            merged.insert("enabled".into(), e.clone());
        }
    }
    validate(&merged)?;
    if !builtin {
        check_payload(&merged)?; // add_custom ile aynı zorunluluk (S6-5)
    }
    bucket.insert(name.to_string(), Json::Object(cur));
    raw.insert(bucket_key.to_string(), Json::Object(bucket));
    Ok(owner_enabled)
}

fn builtin_map(name: &str) -> &'static Map {
    builtin(name).expect("yerleşik iş")
}

/// Python `add_custom` kimlik kuralı (ayar dosyasından ÖNCE denetlenir).
pub fn check_new_id(cid: &str) -> R<()> {
    if !id_ok(cid) || builtin(cid).is_some() {
        return Err(bad("geçersiz ya da çakışan iş kimliği"));
    }
    Ok(())
}

/// Kullanıcı tanımlı işin zorunlu alanı: boş komut her koşuda hata, boş prompt boşuna kota harcardı.
fn check_payload(cfg: &Map) -> R<()> {
    let kind = match cfg.get("kind") {
        None => "command".to_string(),
        Some(Json::Str(s)) => s.clone(),
        Some(Json::Null) => String::new(),
        Some(_) => return Err(Fail::Pass),
    };
    let blank = |k: &str| -> R<bool> {
        let v = cfg.get(k);
        let s = match v {
            None => String::new(),
            Some(x) if !x.truthy() => String::new(),
            Some(x) => pystr(x)?,
        };
        Ok(cops_state::pycompat::strip(&s).is_empty())
    };
    if kind == "command" && blank("command")? {
        return Err(bad("command işi için command gerekli"));
    }
    if kind == "prompt" && blank("prompt")? {
        return Err(bad("prompt işi için prompt gerekli"));
    }
    Ok(())
}

/// Python `add_custom`: eklenen yapılandırmayı döndürür (`load_config()[cid]`).
pub fn add_custom(raw: &mut Map, cid: &str, fields: &Map) -> R<Map> {
    let d = defaults();
    check_new_id(cid)?;
    let mut custom = dict(raw.get("custom"));
    if custom.contains_key(cid) {
        return Err(bad("bu kimlik zaten var"));
    }
    let mut cfg = Map::new();
    for (k, v) in fields {
        if d.custom.contains_key(k) {
            cfg.insert(k.clone(), v.clone());
        }
    }
    let unknown: Vec<&str> = fields
        .keys()
        .filter(|k| !d.custom.contains_key(*k))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        return Err(Fail::Key(format!("bilinmeyen alan: {}", unknown.join(","))));
    }
    cfg.insert("enabled".into(), Json::Str("off".into()));
    validate(&cfg)?;
    check_payload(&cfg)?;
    custom.insert(cid.to_string(), Json::Object(cfg));
    raw.insert("custom".into(), Json::Object(custom));
    Ok(load_config(raw, &Owners::new())
        .shift_remove(cid)
        .unwrap_or_default())
}

/// Python `remove_custom` (kimlik denetimi çağıranda: yerleşik silinmez).
pub fn remove_custom(raw: &mut Map, cid: &str) -> bool {
    let mut custom = dict(raw.get("custom"));
    if custom.shift_remove(cid).is_none() {
        return false;
    }
    raw.insert("custom".into(), Json::Object(custom));
    true
}
