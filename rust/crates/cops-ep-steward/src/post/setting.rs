//! G7 dilim 46: AYAR uçları `POST /api/steward/{config,quota,enable,brain,identity/create,identity/remove}` (web_steward.py
//! `http_config`, `http_quota_set`, `http_enable`, `http_brain`, `http_identity_create`, `http_identity_remove`). Ayar yazımı
//! [`crate::setwrite`] (Python `save_settings` alt kümesi: kilit + oku-birleştir-yaz, files/dual/db), dış dünya [`SetPorts`].
//! Emin olunamayan her durum `None` (hiçbir şey yazılmadan): bozuk/okunamayan ayar dosyası, `Config`te olmayan alan, Python'un
//! hata fırlatacağı değer (`int(inf)`), yuvarlama eşitliği (`round(x, 2)` yarım-çift), kilit zaman aşımı, çalışan-oturum sorusu
//! yanıtlanamıyor (`SetPorts` `None`).
use super::{brain, s, text, Cx, LOCK_WAIT};
use crate::quota::{DAYS, MODES as QUOTA_MODES};
use crate::setports::SetPorts;
use crate::setwrite::{self, Patch, StewardsOp};
use crate::store;
use cops_state::fsutil::FileLock;
use cops_state::steward_settings::{
    brain_name_for, valid_custom_id, MACHINE_KEYS, MODES as STEWARD_MODES, ROLES,
};
use cops_state::{pycompat, Json, Map};

/// `UI_CONFIG_INT`: alan -> (alt, üst).
const UI_CONFIG_INT: [(&str, i64, i64); 15] = [
    ("tick_seconds", 15, 3600),
    ("tour_minutes", 1, 1440),
    ("tour_retry_minutes", 1, 1440),
    ("idle_minutes", 1, 1440),
    ("review_minutes", 1, 10080),
    ("stop_idle_minutes", 1, 10080),
    ("max_active", 0, 20),
    ("max_starts_per_tick", 0, 10),
    ("review_auto_approve", 0, 3),
    ("claude_idle_nudge_secs", 0, 86400),
    ("ucli_idle_max_consecutive", 0, 20),
    ("max_starts_total", 0, 10),
    ("review_max_context_kib", 0, 1536),
    ("review_max_read_kib", 0, 1024),
    ("review_max_tool_calls", 1, 500),
];

const UI_CONFIG_BOOL: [&str; 5] = [
    "drain",
    "review_auto_verify",
    "review_store_commit",
    "review_auto_export",
    "auto_start",
];

/// `UI_CONFIG_CHOICE`: alan -> seçenekler.
const UI_CONFIG_CHOICE: [(&str, &[&str]); 10] = [
    ("ask_gate", &["off", "shadow", "on"]),
    ("claude_idle", &["off", "dry", "act"]),
    ("keepwarm", &["off", "dry", "act"]),
    ("wake_gate", &["off", "dry", "act"]),
    ("review_evren_script", &["read", "off"]),
    ("review_evren_autoscale", &["on", "off"]),
    ("review_verify_mode", &["session", "self"]),
    (
        "review_verify_provider",
        &["", "claude", "codex", "evren", "agy"],
    ),
    ("review_claude_auth", &["api", "subscription"]),
    ("brain_cli", &["claude", "ucli"]),
];

const UI_CONFIG_MODEL_LISTS: [&str; 4] = [
    "review_agy_models",
    "review_evren_models",
    "review_verify_model",
    "review_claude_models",
];

/// `review.MODES`.
const REVIEW_MODES: [&str; 6] = ["agy", "evren", "claude", "codex", "copilot", "anthropic"];

/// `_QUOTA_NUM_KEYS`.
const QUOTA_NUM_KEYS: [(&str, i64, i64); 5] = [
    ("manual_limit", 0, 100),
    ("shutdown_limit", 0, 100),
    ("final_limit", 0, 100),
    ("budget_pct", 0, 100),
    ("poll_minutes", 1, 1440),
];

/// `^[A-Za-z0-9_.:/@\[\]-]{lo,hi}$` (`re.match` + `$`: sondaki `\n` de geçerdi; değer kırpılmış olduğundan oluşmaz).
fn model_chars_ok(t: &str, lo: usize, hi: usize) -> bool {
    let n = t.chars().count();
    (lo..=hi).contains(&n)
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.:/@[]-".contains(c))
}

/// `_normalize_review_slots`: `Ok(None)` = geçersiz (hata yanıtı), `Err(())` = Python'a (ASCII dışı: `str.isdigit`/`int` farkı).
fn normalize_review_slots(value: Option<&Json>) -> Result<Option<String>, ()> {
    let t: String =
        pycompat::lower(pycompat::strip(&pycompat::str_or_empty(value))).replace(' ', "");
    if t.is_empty() || t == "off" {
        return Ok(Some(t));
    }
    if !t.is_ascii() {
        return Err(());
    }
    let mut out = Vec::new();
    for part in t.split(',') {
        let (k, sep, v) = match part.split_once('=') {
            Some((k, v)) => (k, true, v),
            None => (part, false, ""),
        };
        if !sep
            || !REVIEW_MODES.contains(&k)
            || v.is_empty()
            || !v.bytes().all(|b| b.is_ascii_digit())
        {
            return Ok(None);
        }
        let n: u64 = match v.trim_start_matches('0').parse() {
            Ok(n) => n,
            Err(_) if v.bytes().all(|b| b == b'0') => 0,
            Err(_) => return Ok(None), // dev sayı: `int(v) > 10`
        };
        if n > 10 {
            return Ok(None);
        }
        out.push(format!("{k}={n}"));
    }
    Ok(Some(out.join(",")))
}

/// `_normalize_model_list`: `None` = geçersiz.
fn normalize_model_list(value: Option<&Json>) -> Option<String> {
    let raw = pycompat::str_or_empty(value);
    let items: Vec<&str> = raw
        .split(',')
        .map(pycompat::strip)
        .filter(|x| !x.is_empty())
        .collect();
    if items.len() > 40 || items.iter().any(|x| !model_chars_ok(x, 1, 120)) {
        return None;
    }
    let mut uniq: Vec<&str> = Vec::new();
    for x in items {
        if !uniq.contains(&x) {
            uniq.push(x);
        }
    }
    Some(uniq.join(","))
}

/// `int(value)` (Python): `Ok(None)` = `ValueError`/`TypeError` (hata yanıtı), `Err(())` = Python'a (`OverflowError`, dev değer).
fn py_int(value: &Json) -> Result<Option<i64>, ()> {
    Ok(match value {
        Json::Bool(b) => Some(i64::from(*b)),
        Json::Int(i) => Some(*i),
        Json::BigInt(_) => Some(i64::MAX), // aralık denetiminde zaten reddedilir (iletide değer yok)
        Json::Float(f) if f.is_nan() => None,
        Json::Float(f) if f.is_infinite() => return Err(()),
        Json::Float(f) if f.abs() >= 9.0e18 => Some(if *f < 0.0 { i64::MIN } else { i64::MAX }),
        Json::Float(f) => Some(f.trunc() as i64),
        Json::Str(t) => pycompat::parse_int(t).map(|n| n.saturating_i64()),
        _ => None,
    })
}

/// `float(value)`: `None` = hata (`ValueError`/`TypeError`).
fn py_float(value: &Json) -> Option<f64> {
    match value {
        Json::Bool(b) => Some(f64::from(u8::from(*b))),
        Json::Int(i) => Some(*i as f64),
        Json::BigInt(t) => t.parse().ok(),
        Json::Float(f) => Some(*f),
        Json::Str(t) => pycompat::parse_float(t),
        _ => None,
    }
}

/// `round(f, 2)`; tam yarım-nokta eşitliğinde (Python yarım-çift) `None` = Python'a.
fn round2(f: f64) -> Option<f64> {
    let wide = format!("{f:.60}");
    let frac = wide.split_once('.')?.1;
    if frac.len() > 2 && frac[2..].starts_with('5') && frac[3..].bytes().all(|b| b == b'0') {
        return None;
    }
    format!("{f:.2}").parse().ok()
}

impl Cx<'_> {
    fn is_machine_key(field: &str) -> bool {
        MACHINE_KEYS.contains(&field)
    }

    /// `http_config`.
    pub(super) fn config(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "change steward settings") {
            return Some(d);
        }
        let field = text(data, "key");
        let value = data.get("value").cloned().unwrap_or(Json::Null);
        let err = |m: String| Some(store::error(&m));
        let value: Json = if field == "mode" {
            match &value {
                Json::Str(v) if STEWARD_MODES.contains(&v.as_str()) => value.clone(),
                _ => {
                    return err(format!("mode must be one of {}", STEWARD_MODES.join(", ")));
                }
            }
        } else if field == "brain_model" {
            let v = pycompat::strip(&pycompat::str_or_empty(Some(&value))).to_string();
            if !model_chars_ok(&v, 0, 80) {
                return err("brain_model has invalid characters".into());
            }
            Json::Str(v)
        } else if field == "brain_service" {
            let v = pycompat::lower(pycompat::strip(&pycompat::str_or_empty(Some(&value))));
            let ok = v.chars().count() <= 40
                && v.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.-".contains(c));
            if !ok {
                return err("brain_service has invalid characters".into());
            }
            Json::Str(v)
        } else if field == "brain_max_cost_usd" {
            let Some(f) = pycompat::parse_float(&pycompat::str_of(&value).replace(',', ".")) else {
                return err("brain_max_cost_usd must be a number".into());
            };
            if !(0.0..=50.0).contains(&f) {
                return err("brain_max_cost_usd must be 0..50".into());
            }
            Json::Str(pycompat::str_of(&Json::Float(round2(f)?)))
        } else if field == "brain_effort" {
            let v = pycompat::lower(pycompat::strip(&pycompat::str_or_empty(Some(&value))));
            if !["", "low", "medium", "high", "xhigh", "max"].contains(&v.as_str()) {
                return err(
                    "brain_effort must be one of low, medium, high, xhigh, max (or empty)".into(),
                );
            }
            Json::Str(v)
        } else if UI_CONFIG_BOOL.contains(&field.as_str()) {
            let t = pycompat::lower(pycompat::strip(&pycompat::str_of(&value)));
            Json::Str(
                if ["on", "1", "true", "yes"].contains(&t.as_str()) {
                    "on"
                } else {
                    "off"
                }
                .into(),
            )
        } else if let Some((_, choices)) = UI_CONFIG_CHOICE.iter().find(|(k, _)| *k == field) {
            let v = pycompat::lower(pycompat::strip(&pycompat::str_or_empty(Some(&value))));
            if !choices.contains(&v.as_str()) {
                return err(format!("{field} must be one of {}", choices.join(", ")));
            }
            Json::Str(v)
        } else if field == "review_slots" {
            match normalize_review_slots(Some(&value)).ok()? {
                Some(v) => Json::Str(v),
                None => {
                    return err("review_slots must look like agy=2,evren=1,codex=0 (modes: agy, evren, claude, codex, copilot, anthropic; 0..10) or off/empty".into());
                }
            }
        } else if UI_CONFIG_MODEL_LISTS.contains(&field.as_str()) {
            let v = normalize_model_list(Some(&value));
            if field == "review_verify_model"
                && v.as_deref()
                    .is_some_and(|x| !x.is_empty() && x.contains(','))
            {
                return err("review_verify_model takes a single model".into());
            }
            match v {
                Some(v) => Json::Str(v),
                None => {
                    return err(format!("{field} must be a comma-separated model list (letters, digits, . _ - : / @ [ ])"));
                }
            }
        } else if let Some((_, lo, hi)) = UI_CONFIG_INT.iter().find(|(k, _, _)| *k == field) {
            let Some(n) = py_int(&value).ok()? else {
                return err(format!("{field} must be an integer"));
            };
            if !(*lo..=*hi).contains(&n) || matches!(value, Json::BigInt(_)) {
                return err(format!("{field} must be {lo}..{hi}"));
            }
            Json::Int(n)
        } else {
            return err(format!("unknown or not editable field: {field}"));
        };
        if self.sid != "default" && Self::is_machine_key(&field) {
            return err(format!(
                "{field} is machine-wide: set it on the default steward"
            ));
        }
        // Python yazımdan SONRA `getattr(steward_config(sid), field)` okur: alan `Config`te yoksa istisna (kayıt zaten yazılmış
        // olurdu). Yazmadan önce denetle.
        if !cops_state::steward_settings::defaults().contains_key(&field) {
            return None;
        }
        let fields = single(&field, value.clone());
        let patch = if self.sid == "default" {
            Patch {
                steward: Some(fields),
                ..Patch::default()
            }
        } else {
            Patch {
                stewards: vec![StewardsOp::Fields(self.sid.clone(), fields)],
                ..Patch::default()
            }
        };
        setwrite::save(self.docs, &patch)?;
        self.log(
            &self.root,
            "config",
            vec![("key", s(&field)), ("value", value), ("source", s("ui"))],
        );
        let shown = store::settings(self.docs)?
            .steward_config(&self.sid)
            .ok()?
            .get(&field)?
            .clone();
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("key", s(&field)),
            ("value", shown),
        ]))
    }

    /// `http_quota_set`.
    pub(super) fn quota_set(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "change quota settings") {
            return Some(d);
        }
        let key = text(data, "key");
        let value = data.get("value").cloned().unwrap_or(Json::Null);
        let err = |m: String| Some(store::error(&m));
        let value_s: String;
        if key == "mode" {
            let Json::Str(v) = &value else {
                return err(format!("mode must be one of {}", QUOTA_MODES.join(", ")));
            };
            if !QUOTA_MODES.contains(&v.as_str()) {
                return err(format!("mode must be one of {}", QUOTA_MODES.join(", ")));
            }
            if !data.get("confirm").is_some_and(Json::truthy)
                && enable_needs_confirm(&self.quota_cfg()?, v)
            {
                return Some(store::object([
                    ("ok", Json::Bool(false)),
                    ("needs_confirm", Json::Bool(true)),
                    (
                        "error",
                        s("final threshold is above 95%: the guard would barely act; resend with confirm=true to enable anyway"),
                    ),
                ]));
            }
            value_s = v.clone();
        } else if let Some(&(_, lo, hi)) = QUOTA_NUM_KEYS.iter().find(|(k, _, _)| *k == key) {
            value_s = match quota_number(&key, &value, lo, hi) {
                Ok(v) => v,
                Err(msg) => return err(msg),
            };
        } else if key.starts_with("day_") && DAYS.contains(&&key[4..]) {
            if matches!(value, Json::Null) || pycompat::strip(&pycompat::str_of(&value)).is_empty()
            {
                value_s = String::new(); // boş = o günün tavanını sil
            } else {
                value_s = match quota_number(&key, &value, 0, 100) {
                    Ok(v) => v,
                    Err(msg) => return err(msg),
                };
            }
        } else {
            return err(format!("unknown or not editable field: {key}"));
        }
        let patch = Patch {
            steward_quota: Some(single(&key, Json::Str(value_s.clone()))),
            ..Patch::default()
        };
        setwrite::save(self.docs, &patch)?;
        self.log(
            &self.root,
            "config",
            vec![
                ("key", s(&format!("quota.{key}"))),
                ("value", s(&value_s)),
                ("source", s("ui")),
            ],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("key", s(&key)),
            ("value", s(&value_s)),
            ("config", Json::Object(self.quota_cfg()?)),
        ]))
    }

    /// `quota_config()`: `settings.steward_quota` (sözlük değilse `{}`).
    fn quota_cfg(&self) -> Option<Map> {
        Some(match store::settings(self.docs)?.get("steward_quota") {
            Some(Json::Object(m)) => m.clone(),
            _ => Map::new(),
        })
    }

    /// `http_enable`.
    pub(super) fn enable(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "enable or disable the steward") {
            return Some(d);
        }
        let on = data.get("enabled").is_some_and(Json::truthy);
        let fields = single("enabled", s(if on { "on" } else { "off" }));
        let patch = if self.sid == "default" {
            Patch {
                steward: Some(fields),
                ..Patch::default()
            }
        } else {
            Patch {
                stewards: vec![StewardsOp::Fields(self.sid.clone(), fields)],
                ..Patch::default()
            }
        };
        setwrite::save(self.docs, &patch)?;
        if !on {
            self.mark_human_off();
        }
        self.log(
            &self.root,
            if on { "enable" } else { "disable" },
            vec![("source", s("ui"))],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("enabled", Json::Bool(on)),
        ]))
    }

    /// `http_brain`: yalnız kapı; başlatma/durdurma [`SetPorts::brain_control`] (gerçek uygulama `kill.py` yolunu kullanır).
    pub(super) fn brain_op(&self, data: &Map, ports: &dyn SetPorts) -> Option<Json> {
        let action = {
            let a = pycompat::str_or_empty(data.get("action"));
            if a.is_empty() {
                "start".to_string()
            } else {
                a
            }
        };
        ports.brain_control(&self.sid, action == "start")
    }

    /// `http_identity_create`.
    pub(super) fn identity_create(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "create a steward") {
            return Some(d);
        }
        let new = pycompat::strip(&text(data, "target")).to_string();
        if !valid_custom_id(&new) {
            return Some(store::error(&format!(
                "invalid steward id {}: ^[a-z]{{2,16}}$, not reserved, not 'degnekci*'",
                pycompat::repr_str(&new)
            )));
        }
        let settings = store::settings(self.docs)?;
        if settings.steward_ids().contains(&new) {
            return Some(store::error(&format!(
                "steward {} already exists",
                pycompat::repr_str(&new)
            )));
        }
        let label = text(data, "label");
        let role = {
            let r = pycompat::str_or_empty(data.get("role"));
            pycompat::strip(if r.is_empty() { "steward" } else { &r }).to_string()
        };
        if !ROLES.contains(&role.as_str()) {
            return Some(store::error(&format!(
                "invalid role {}: one of {}",
                pycompat::repr_str(&role),
                ROLES.join(", ")
            )));
        }
        let mut block = Map::new();
        block.insert("label".into(), s(&label));
        block.insert("enabled".into(), s("off"));
        block.insert("mode".into(), s("observe"));
        if role != "steward" {
            block.insert("role".into(), s(&role));
        }
        if !setwrite::writable(self.docs) {
            return None;
        }
        let new_root = store::root(self.docs, &new);
        // Python önce ayarı yazar sonra klasörü açar; klasör hatasında Python'un kendi istisnası ayrı: burada ÖNCE açılır ki
        // yazım sonrası `None` (Python'a dönüş) mümkün olmasın.
        std::fs::create_dir_all(&new_root).ok()?;
        setwrite::save(
            self.docs,
            &Patch {
                stewards: vec![StewardsOp::Fields(new.clone(), block)],
                ..Patch::default()
            },
        )?;
        self.log(
            &new_root,
            "create",
            vec![
                ("label", s(&label)),
                ("role", s(&role)),
                ("source", s("ui")),
            ],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("id", s(&new)),
            ("role", s(&role)),
        ]))
    }

    /// `http_identity_remove`.
    pub(super) fn identity_remove(&self, data: &Map, ports: &dyn SetPorts) -> Option<Json> {
        if let Some(d) = brain(data, "remove a steward") {
            return Some(d);
        }
        let target = pycompat::strip(&text(data, "target")).to_string();
        if target == "default" {
            return Some(store::error("'default' cannot be removed"));
        }
        let settings = store::settings(self.docs)?;
        if !settings.steward_ids().contains(&target) {
            return Some(store::error(&format!(
                "unknown steward {}",
                pycompat::repr_str(&target)
            )));
        }
        let brain_name = brain_name_for(&target);
        if ports.brain_running(&brain_name)? {
            return Some(store::error(&format!(
                "brain session {} is running; stop it first",
                pycompat::repr_str(&brain_name)
            )));
        }
        let jobs = ports.running_reviews(&target)?;
        if !jobs.is_empty() {
            let shown: Vec<&str> = jobs.iter().take(4).map(String::as_str).collect();
            return Some(store::error(&format!(
                "steward {} has a running review ({}); cancel it first",
                pycompat::repr_str(&target),
                shown.join(", ")
            )));
        }
        if !setwrite::writable(self.docs) {
            return None;
        }
        let dest;
        {
            let lock = self.docs.dir().join("steward/.ownership.lock");
            let _o = FileLock::exclusive_within(&lock, LOCK_WAIT).ok()?;
            let root = store::root(self.docs, &target);
            let mut names: Vec<String> = match self.load(&root.join("projects.json"))? {
                Some(Json::Object(m)) => m
                    .iter()
                    .filter(|(n, d)| cops_ep_state::badge::valid_name(n) && d.as_object().is_some())
                    .map(|(n, _)| n.clone())
                    .collect(),
                _ => Vec::new(),
            };
            names.sort();
            if !names.is_empty() {
                let shown: Vec<&str> = names.iter().take(8).map(String::as_str).collect();
                return Some(store::error(&format!(
                    "steward {} still has projects: {}; transfer them first",
                    pycompat::repr_str(&target),
                    shown.join(", ")
                )));
            }
            if root.is_dir() {
                let stamp: String = self
                    .clock
                    .stamp
                    .chars()
                    .filter(|c| *c != '-' && *c != ':')
                    .map(|c| if c == 'T' { '_' } else { c })
                    .collect();
                let removed = root.parent()?.join(".removed");
                let d = removed.join(format!("{target}-{stamp}"));
                if d.exists() {
                    return None; // `shutil.move` var olan dizinin İÇİNE taşır
                }
                std::fs::create_dir_all(&removed).ok()?;
                std::fs::rename(&root, &d).ok()?;
                dest = d.to_string_lossy().into_owned();
            } else {
                dest = String::new();
            }
        }
        // taşıma yapıldı: ayar yazımı başarısız olursa Python aynı istisnayı üretirdi; geri alınabilir tek şey klasör
        let default_root = store::root(self.docs, "default");
        if setwrite::save(
            self.docs,
            &Patch {
                stewards: vec![StewardsOp::Remove(target.clone())],
                ..Patch::default()
            },
        )
        .is_none()
        {
            if !dest.is_empty() {
                let _ = std::fs::rename(&dest, store::root(self.docs, &target));
            }
            return None;
        }
        self.log(
            &default_root,
            "remove",
            vec![("target", s(&target)), ("source", s("ui"))],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("removed", s(&target)),
            ("dir", s(&dest)),
        ]))
    }
}

fn single(key: &str, value: Json) -> Map {
    let mut m = Map::new();
    m.insert(key.to_string(), value);
    m
}

/// `str(int(n)) if n == int(n) else str(n)` + sayı/aralık denetimi (`http_quota_set`).
fn quota_number(key: &str, value: &Json, lo: i64, hi: i64) -> Result<String, String> {
    let Some(n) = py_float(value) else {
        return Err(format!("{key} must be a number"));
    };
    if matches!(value, Json::Bool(_)) || !(lo as f64 <= n && n <= hi as f64) {
        return Err(format!("{key} must be {lo}..{hi}"));
    }
    Ok(if n == n.trunc() {
        format!("{}", n as i64)
    } else {
        pycompat::str_of(&Json::Float(n))
    })
}

/// `_num(cfg, key, default)`: `float(str(cfg.get(key, "")).strip())`; geçersiz ya da sonlu olmayan = varsayılan.
fn num(cfg: &Map, key: &str, default: Option<f64>) -> Option<f64> {
    let t = cfg.get(key).map_or_else(String::new, pycompat::str_of);
    match pycompat::parse_float(pycompat::strip(&t)) {
        Some(v) if v.is_finite() => Some(v),
        _ => default,
    }
}

/// `steward_quota.limits(cfg)[2]` (son eşik).
fn final_limit(cfg: &Map) -> f64 {
    if let Some(b) = num(cfg, "budget_pct", None).filter(|b| *b > 0.0) {
        return b;
    }
    num(cfg, "final_limit", Some(95.0))
        .filter(|f| *f != 0.0)
        .unwrap_or(95.0)
}

/// `steward_quota.enable_needs_confirm(cfg, new_mode)`.
fn enable_needs_confirm(cfg: &Map, new_mode: &str) -> bool {
    let mode = match cfg.get("mode") {
        Some(v) if v.truthy() => pycompat::str_of(v),
        _ => "off".to_string(),
    };
    if !["manual", "auto"].contains(&new_mode) || ["manual", "auto"].contains(&mode.as_str()) {
        return false;
    }
    final_limit(cfg) > 95.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_of(pairs: &[(&str, &str)]) -> Map {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Json::from(*v)))
            .collect()
    }

    #[test]
    fn review_slots_normalization() {
        let n = |v: &str| normalize_review_slots(Some(&Json::from(v)));
        assert_eq!(n("agy=2, evren=1"), Ok(Some("agy=2,evren=1".into())));
        assert_eq!(n("AGY=03"), Ok(Some("agy=3".into())));
        assert_eq!(n(" OFF "), Ok(Some("off".into())));
        assert_eq!(n(""), Ok(Some(String::new())));
        assert_eq!(n("foo=1"), Ok(None));
        assert_eq!(n("agy=11"), Ok(None));
        assert_eq!(n("agy"), Ok(None));
        assert_eq!(n("agy=1,"), Ok(None));
        assert_eq!(n("agy=\u{b2}"), Err(()));
        assert_eq!(n("agy=99999999999999999999999"), Ok(None));
    }

    #[test]
    fn model_list_normalization() {
        let n = |v: &str| normalize_model_list(Some(&Json::from(v)));
        assert_eq!(n(" a , b,a,,c "), Some("a,b,c".into()));
        assert_eq!(n(""), Some(String::new()));
        assert_eq!(n("a b"), None);
        assert_eq!(n(&"x".repeat(121)), None);
        assert!(model_chars_ok("c:3/x@y[z]", 1, 120));
        assert!(!model_chars_ok("", 1, 120));
        assert!(model_chars_ok("", 0, 80));
    }

    #[test]
    fn rounding_defers_on_exact_ties() {
        assert_eq!(round2(0.125), None);
        assert_eq!(round2(0.375), None);
        assert_eq!(round2(0.1), Some(0.1));
        assert_eq!(round2(2.346), Some(2.35));
        assert_eq!(round2(1.5), Some(1.5));
        assert_eq!(round2(0.0), Some(0.0));
    }

    #[test]
    fn quota_numbers_and_confirmation() {
        assert_eq!(
            quota_number("k", &Json::from(" 90 "), 0, 100),
            Ok("90".into())
        );
        assert_eq!(
            quota_number("k", &Json::from("90.50"), 0, 100),
            Ok("90.5".into())
        );
        assert_eq!(quota_number("k", &Json::Float(7.0), 0, 100), Ok("7".into()));
        assert_eq!(
            quota_number("k", &Json::from("x"), 0, 100),
            Err("k must be a number".into())
        );
        assert_eq!(
            quota_number("k", &Json::Bool(true), 0, 100),
            Err("k must be 0..100".into())
        );
        assert_eq!(
            quota_number("poll", &Json::Int(0), 1, 1440),
            Err("poll must be 1..1440".into())
        );
        assert!(quota_number("k", &Json::from("nan"), 0, 100).is_err());
        // son eşik %95 üstü + kapalıdan açılış onay ister; açıkken/kapatmada istemez
        let hi = cfg_of(&[("final_limit", "99")]);
        assert!(enable_needs_confirm(&hi, "manual"));
        assert!(!enable_needs_confirm(&hi, "off"));
        assert!(!enable_needs_confirm(
            &cfg_of(&[("final_limit", "99"), ("mode", "auto")]),
            "manual"
        ));
        assert!(!enable_needs_confirm(
            &cfg_of(&[("final_limit", "95")]),
            "manual"
        ));
        assert!(enable_needs_confirm(
            &cfg_of(&[("budget_pct", "96")]),
            "auto"
        ));
        assert!(!enable_needs_confirm(
            &cfg_of(&[("final_limit", "nan")]),
            "manual"
        ));
        assert!(!enable_needs_confirm(&Map::new(), "manual"));
    }
}
