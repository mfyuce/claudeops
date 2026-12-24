//! `periodic.orphan_summary` / `disk_summary`: `periodic.json` ve `periodic_state.json` (düz dosyalar). Tarama yapılmaz.
use crate::docs::py_len;
use crate::topkeys;
use crate::{load_json, object, StatusError};
use cops_state::statedocs::{read_file, Read};
use cops_state::{pycompat, Json, StateDocs};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// `periodic._OFF_WORDS` (settings'inkinden farklı küme).
const OFF_WORDS: [&str; 10] = [
    "off", "0", "false", "no", "hayir", "hayır", "kapali", "kapalı", "none", "",
];

/// `shutil.disk_usage` sonucu (bayt).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskUsage {
    pub total: u64,
    pub used: u64,
    pub free: u64,
}

/// `shutil.disk_usage("/")`.
pub fn root_disk_usage() -> Option<DiskUsage> {
    // SAFETY: sıfırlanmış `statvfs` geçerli bir başlangıçtır; yol NUL ile biten sabit.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c"/".as_ptr(), &mut st) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)] // alan türleri hedefe göre değişir
    let (frsize, blocks, bfree, bavail) = (
        st.f_frsize as u64,
        st.f_blocks as u64,
        st.f_bfree as u64,
        st.f_bavail as u64,
    );
    Some(DiskUsage {
        total: blocks * frsize,
        used: blocks.saturating_sub(bfree) * frsize,
        free: bavail * frsize,
    })
}

/// `_dict_of(parent.get(key))` (periodic.py): sözlük değilse boş sözlük (bozuk durum `/api/status`u düşürmez).
#[allow(clippy::unnecessary_wraps)] // çağıranlar `Result` bekliyor; hata artık yok
fn dict_or_empty(parent: &Json, key: &str, _field: &'static str) -> Result<Json, StatusError> {
    Ok(match parent.get(key) {
        Some(v @ Json::Object(_)) => v.clone(),
        _ => Json::object(),
    })
}

/// `periodic_state.json` kökünden `/api/status`in okuduğu tek anahtarlar.
const STATE_KEYS: [&str; 2] = ["orphan_watch", "disk_clean"];

type FileSig = (std::path::PathBuf, u64, i64, i64, u64);
static STATE_CACHE: Mutex<Option<(FileSig, Json)>> = Mutex::new(None);

fn file_sig(path: &Path) -> Option<FileSig> {
    let m = std::fs::metadata(path).ok()?;
    Some((
        path.to_path_buf(),
        m.ino(),
        m.mtime(),
        m.mtime_nsec(),
        m.len(),
    ))
}

/// `load_state()`: sözlük değilse boş. Belge canlıda 19 MB (başka işlerin kayıtları); yalnız [`STATE_KEYS`] akıtılarak
/// okunur ve dosya değişmedikçe önbellekten döner (bellek: `topkeys` modül notu). Akış yolu cevaplayamazsa tam ayrıştırma.
fn load_state(docs: &StateDocs) -> Json {
    let path = docs.dir().join("periodic_state.json");
    let sig = file_sig(&path);
    if let Some(sig) = &sig {
        let cache = STATE_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((s, v)) = cache.as_ref() {
            if s == sig {
                return v.clone();
            }
        }
    }
    if let Some(found) = topkeys::top_level(&path, &STATE_KEYS) {
        let value = Json::Object(found.into_iter().collect());
        if let Some(sig) = sig {
            *STATE_CACHE.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((sig, value.clone()));
        }
        return value;
    }
    load_json(&path)
        .filter(|d| d.as_object().is_some())
        .unwrap_or_else(Json::object)
}

fn field_of(v: &Json, key: &str) -> Json {
    v.get(key).cloned().unwrap_or_default()
}

/// `orphan_summary()`.
pub fn orphan_summary(docs: &StateDocs) -> Result<Json, StatusError> {
    const F: &str = "orphan_watch";
    let st = dict_or_empty(&load_state(docs), F, F)?;
    let detail = dict_or_empty(&st, "detail", F)?;
    let sockets = dict_or_empty(&detail, "sockets", F)?;
    let count = |v: &Json, k| Ok::<_, StatusError>(Json::Int(py_len(v.get(k), F)?));
    Ok(object([
        ("servers", count(&sockets, "orphans")?),
        ("procs", count(&detail, "procs")?),
        ("hogs", count(&detail, "hogs")?),
        ("detail", detail.clone()),
        ("last_end", field_of(&st, "last_end")),
        ("last_ok", field_of(&st, "last_ok")),
    ]))
}

/// `periodic.JOBS` adları.
const JOB_NAMES: [&str; 7] = [
    "disk_clean",
    "chat_backup",
    "memory_prv",
    "usage_refresh",
    "model_watch",
    "host_probe",
    "orphan_watch",
];

/// `_read_raw`ın biçim şartı: kök ve `jobs`/`custom` sözlük; bilinen işin kaydı sözlük.
fn config_ok(raw: &Json) -> bool {
    let dict = |v: Option<&Json>| v.is_none_or(|v| matches!(v, Json::Object(_)));
    matches!(raw, Json::Object(_))
        && dict(raw.get("jobs"))
        && dict(raw.get("custom"))
        && raw
            .get("jobs")
            .is_none_or(|jobs| JOB_NAMES.iter().all(|n| dict(jobs.get(n))))
}

/// `disk_summary()`; `disk` = [`root_disk_usage`].
pub fn disk_summary(docs: &StateDocs, disk: Option<DiskUsage>) -> Result<Json, StatusError> {
    // `_used_pct`: `df` yüzdesi used/(used+free); int(round()): yarım değer çifte
    let (pct, free) = match disk.map(|d| (d, d.used.saturating_add(d.free))) {
        Some((d, room)) if room > 0 => (
            Json::Int((d.used as f64 * 100.0 / room as f64).round_ties_even() as i64),
            Json::Int(i64::try_from(d.free).unwrap_or(i64::MAX)),
        ),
        _ => (Json::Null, Json::Null),
    };
    // `_read_raw`: ayar bozuksa (`_ConfigError`) hiçbir iş koşmaz: boş sözlük, "açık" gösterilmez
    let config = docs.dir().join("periodic.json");
    let (stored, broken) = match read_file(&config) {
        // `read_file` okuma hatasını da `Missing` sayar: yalnız gerçekten yoksa boş ayar (Python: `OSError` = `_ConfigError`)
        Read::Missing => (
            None,
            std::fs::metadata(&config)
                .map_or_else(|e| e.kind() != std::io::ErrorKind::NotFound, |_| true),
        ),
        Read::Value(raw) | Read::Lossy(raw) if config_ok(&raw) => (
            raw.get("jobs").and_then(|j| j.get("disk_clean")).cloned(),
            false,
        ),
        Read::Value(_) | Read::Lossy(_) | Read::Corrupt => (None, true),
    };
    // `DEFAULT_DISK_CLEAN`in özetteki üç alanı (parite testi denetler)
    let cfg = |key: &str, default: &str| {
        if broken {
            return Json::Null;
        }
        stored
            .as_ref()
            .and_then(|s| s.get(key))
            .cloned()
            .unwrap_or_else(|| default.into())
    };
    let enabled = if broken {
        "off".to_string()
    } else {
        pycompat::str_of(&cfg("enabled", "on"))
    };
    let enabled = !OFF_WORDS.contains(&pycompat::lower(pycompat::strip(&enabled)).as_str());
    let st = dict_or_empty(&load_state(docs), "disk_clean", "disk_clean")?;
    Ok(object([
        ("pct", pct),
        ("free_bytes", free),
        ("enabled", enabled.into()),
        ("mode", cfg("mode", "on")),
        ("docker", cfg("docker", "off")),
        ("last_end", field_of(&st, "last_end")),
        ("last_ok", field_of(&st, "last_ok")),
        ("last_msg", field_of(&st, "last_msg")),
        ("detail", field_of(&st, "detail")),
    ]))
}
