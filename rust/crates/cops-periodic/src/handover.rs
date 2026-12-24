//! C7 dilim 4: iş başına devir. İKİ ZAMANLAYICI AYNI İŞİ KOŞMAZ (Y1): her adımda Python `is_due` (periodic.json `enabled`) ile
//! Rust [`rust_due`] (devir kaydı + Rust `enabled`) AYNI ANDA doğru olamaz; ara adımlarda ikisi de yanlış olabilir (iş kaçar, çift koşmaz).
//!
//! Devir (`handover`): (1) Rust kaydı `enabled=off` ile açılır (Python hâlâ koşar; Rust kapalı) ->
//! (2) Python `periodic.json` işi `enabled="off"` yapar (kilit altında) -> (3) Rust kaydı özgün `enabled` değerini alır.
//! Geri alma (`handback`): (1) Rust `enabled=off` -> (2) Python `enabled` = Rust'ın değeri -> (3) kayıt silinir.
//! Varsayılan: hiçbir iş devredilmemiş (kayıt yok), [`rust_due`] hep `false`. Devredilebilirler: yan etkisiz dörtlü + `memory_prv`/`disk_clean` (dilim 11).
use crate::config::{builtin, load_config, Owners};
use crate::schedule::{is_due, Env, Unsupported};
use crate::state::State;
use cops_state::fsutil::{atomic_write_json, FileLock};
use cops_state::json::{Json, Map};
use cops_state::StateDir;

/// Devredilebilir yan etkisiz işler (ağır işler: [`HANDOVER_HEAVY_JOBS`]).
pub const HANDOVER_JOBS: [&str; 4] = ["orphan_watch", "host_probe", "model_watch", "usage_refresh"];

/// Dilim 11: ağır (dosya/git yazan ya da silen) işler; Python `periodic.lock` sınıfı. Devir kuralları aynı; varsayılan devir YOK.
/// `chat_backup` BİLEREK dışarıda (`exec::WIRED_NOT_READY`).
pub const HANDOVER_HEAVY_JOBS: [&str; 2] = ["memory_prv", "disk_clean"];

/// Devre izin verilen iş mi.
pub fn handover_allowed(job: &str) -> bool {
    HANDOVER_JOBS.contains(&job) || HANDOVER_HEAVY_JOBS.contains(&job)
}

#[derive(Debug, PartialEq)]
pub enum HandoverError {
    NotAllowed(String),
    /// Dörtlüde ama Rust yürütücüsü henüz yok (devredilirse iş HİÇ koşmaz).
    NotReady(String),
    AlreadyOwned,
    NotOwned,
    Io(String),
}
impl std::fmt::Display for HandoverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HandoverError::NotAllowed(n) => write!(f, "{n} devredilemez"),
            HandoverError::NotReady(n) => write!(f, "{n}: Rust yürütücüsü henüz yok"),
            HandoverError::AlreadyOwned => write!(f, "iş zaten Rust'ta"),
            HandoverError::NotOwned => write!(f, "iş Rust'ta değil"),
            HandoverError::Io(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for HandoverError {}
fn io<E: std::fmt::Display>(e: E) -> HandoverError {
    HandoverError::Io(e.to_string())
}

pub fn config_path(dir: &StateDir) -> std::path::PathBuf {
    dir.join("periodic.json")
}

/// Python `_ConfigError`: `periodic.json` var ama kullanılamıyor. Varsayılanlara DÜŞÜLMEZ (bazı işler öntanımlı AÇIK), üstüne de yazılmaz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawError {
    /// Okunamadı ya da Rust ayrıştıramadı (Python'un ayrıştırabileceği bir kenar olabilir).
    Unreadable(String),
    /// JSON ama biçimi bozuk; metin Python `str(e)` ile aynı.
    Shape(String),
}
impl std::fmt::Display for RawError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RawError::Unreadable(m) | RawError::Shape(m) => f.write_str(m),
        }
    }
}
impl std::error::Error for RawError {}

/// Python `_read_raw`: ham `periodic.json`. Yalnız "dosya yok" boş sözlüktür; okunamayan ya da biçimi bozuk dosya [`RawError`].
pub fn read_raw(dir: &StateDir) -> Result<Map, RawError> {
    let path = config_path(dir);
    let unreadable = |why: &str| {
        RawError::Unreadable(format!(
            "periyodik iş ayarı okunamadı, iş koşmaz ve ayar yazılmaz: {} ({why})",
            path.display()
        ))
    };
    let shape = |what: &str| {
        RawError::Shape(format!(
            "periyodik iş ayarı bozuk ({what}): {}",
            path.display()
        ))
    };
    let text = match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => {
            return Err(unreadable(match e.kind() {
                std::io::ErrorKind::InvalidData => "UnicodeDecodeError",
                std::io::ErrorKind::PermissionDenied => "PermissionError",
                _ => "OSError",
            }))
        }
        Ok(t) => t,
    };
    let Json::Object(m) = Json::parse(&text).map_err(|_| unreadable("JSONDecodeError"))? else {
        return Err(shape("sözlük değil"));
    };
    for key in ["jobs", "custom"] {
        if !matches!(m.get(key), None | Some(Json::Object(_))) {
            return Err(shape(&format!("{key} sözlük değil")));
        }
    }
    if let Some(Json::Object(jobs)) = m.get("jobs") {
        for (name, v) in jobs {
            if builtin(name).is_some() && !matches!(v, Json::Object(_)) {
                return Err(shape(&format!("jobs.{name} sözlük değil")));
            }
        }
    }
    Ok(m)
}

pub fn write_raw(dir: &StateDir, raw: &Map) -> std::io::Result<()> {
    atomic_write_json(&config_path(dir), &Json::Object(raw.clone()), Some(0o600))
}

fn set_python_enabled(raw: &mut Map, job: &str, v: Json) {
    let mut jobs = match raw.get("jobs") {
        Some(Json::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let mut cur = match jobs.get(job) {
        Some(Json::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    cur.insert("enabled".into(), v);
    jobs.insert(job.to_string(), Json::Object(cur));
    raw.insert("jobs".into(), Json::Object(jobs));
}

/// Python tarafının bu işi şu an kapalı sayıp saymadığı (`_is_on`).
fn py_enabled(raw: &Map, job: &str) -> Json {
    load_config(raw, &Owners::new())
        .get(job)
        .and_then(|c| c.get("enabled").cloned())
        .unwrap_or(Json::Str("off".into()))
}

pub fn handover(dir: &StateDir, st: &State, job: &str) -> Result<(), HandoverError> {
    if handover_allowed(job) && !crate::exec::READY.contains(&job) {
        return Err(HandoverError::NotReady(job.into()));
    }
    handover_upto(dir, st, job, 3)
}

/// `stop_after` adımdan sonra durur (testler: çökme noktalarında da çift koşu olmadığını kanıtlar).
pub fn handover_upto(
    dir: &StateDir,
    st: &State,
    job: &str,
    stop_after: u8,
) -> Result<(), HandoverError> {
    if !handover_allowed(job) || builtin(job).is_none() {
        return Err(HandoverError::NotAllowed(job.into()));
    }
    let _lock = FileLock::acquire(&config_path(dir)).map_err(io)?;
    if st.owners().map_err(io)?.contains_key(job) {
        return Err(HandoverError::AlreadyOwned);
    }
    let mut raw = read_raw(dir).map_err(io)?;
    let orig = py_enabled(&raw, job);
    st.import_python_once(&dir.join("periodic_state.json"))
        .map_err(io)?;
    st.set_owner(job, &Json::Str("off".into())).map_err(io)?; // (1)
    if stop_after < 2 {
        return Ok(());
    }
    set_python_enabled(&mut raw, job, Json::Str("off".into()));
    write_raw(dir, &raw).map_err(io)?; // (2)
    if stop_after < 3 {
        return Ok(());
    }
    st.set_owner(job, &orig).map_err(io)?; // (3)
    Ok(())
}

pub fn handback(dir: &StateDir, st: &State, job: &str) -> Result<(), HandoverError> {
    handback_upto(dir, st, job, 3)
}

pub fn handback_upto(
    dir: &StateDir,
    st: &State,
    job: &str,
    stop_after: u8,
) -> Result<(), HandoverError> {
    let _lock = FileLock::acquire(&config_path(dir)).map_err(io)?;
    let owners = st.owners().map_err(io)?;
    let Some(rust_enabled) = owners.get(job).cloned() else {
        return Err(HandoverError::NotOwned);
    };
    let mut raw = read_raw(dir).map_err(io)?;
    st.set_owner(job, &Json::Str("off".into())).map_err(io)?; // (1)
    if stop_after < 2 {
        return Ok(());
    }
    set_python_enabled(&mut raw, job, rust_enabled);
    write_raw(dir, &raw).map_err(io)?; // (2)
    if stop_after < 3 {
        return Ok(());
    }
    st.clear_owner(job).map_err(io)?; // (3)
    Ok(())
}

/// Python zamanlayıcının bu işi şimdi koşturup koşturmayacağı (`periodic.is_due` + dosyadaki `enabled`).
pub fn python_due(dir: &StateDir, job: &str, now: f64, env: &Env) -> Result<bool, Unsupported> {
    let raw = read_raw(dir).map_err(|_| Unsupported)?;
    let Some(cfg) = load_config(&raw, &Owners::new()).get(job).cloned() else {
        return Ok(false);
    };
    let stj = crate::state_json(dir)?;
    let st = match stj.get(job) {
        Some(Json::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    is_due(&cfg, &st, now, env)
}

/// Rust zamanlayıcının bu işi şimdi koşturup koşturmayacağı: yalnız devredilmiş + Rust `enabled` açık işler. Varsayılan `false`.
pub fn rust_due(
    dir: &StateDir,
    state: &State,
    job: &str,
    now: f64,
    env: &Env,
) -> Result<bool, Unsupported> {
    let owners = state.owners().map_err(|_| Unsupported)?;
    if !owners.contains_key(job) {
        return Ok(false);
    }
    let raw = read_raw(dir).map_err(|_| Unsupported)?;
    let Some(cfg) = load_config(&raw, &owners).get(job).cloned() else {
        return Ok(false);
    };
    let st = state.get(job).map_err(|_| Unsupported)?.unwrap_or_default();
    is_due(&cfg, &st, now, env)
}
