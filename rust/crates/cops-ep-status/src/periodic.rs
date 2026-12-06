//! `periodic.orphan_summary` / `disk_summary`: `periodic.json` ve `periodic_state.json` (düz dosyalar). Tarama yapılmaz.
use crate::docs::py_len;
use crate::{load_json, object, StatusError};
use cops_state::{pycompat, Json, StateDocs};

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

/// `load_state()`: sözlük değilse boş.
fn load_state(docs: &StateDocs) -> Json {
    load_json(&docs.dir().join("periodic_state.json"))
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

/// `disk_summary()`; `disk` = [`root_disk_usage`].
pub fn disk_summary(docs: &StateDocs, disk: Option<DiskUsage>) -> Result<Json, StatusError> {
    // int(round(used * 100 / total)): yarım değer çifte
    let (pct, free) = match disk.filter(|d| d.total > 0) {
        Some(d) => (
            Json::Int((d.used as f64 * 100.0 / d.total as f64).round_ties_even() as i64),
            Json::Int(i64::try_from(d.free).unwrap_or(i64::MAX)),
        ),
        None => (Json::Null, Json::Null),
    };
    let stored = load_json(&docs.dir().join("periodic.json"))
        .and_then(|raw| raw.get("jobs")?.get("disk_clean").cloned());
    // `DEFAULT_DISK_CLEAN`in özetteki üç alanı (parite testi denetler)
    let cfg = |key: &str, default: &str| {
        stored
            .as_ref()
            .and_then(|s| s.get(key))
            .cloned()
            .unwrap_or_else(|| default.into())
    };
    let enabled = pycompat::str_of(&cfg("enabled", "on"));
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
