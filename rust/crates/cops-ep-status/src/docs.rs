//! `statedocs` üzerinden okunan belgeler: son snapshot özeti, orkestrasyon taslağı ve son koşular.
use crate::{object, StatusError};
use cops_state::statedocs::Read;
use cops_state::{pycompat, Json, StateDocs};
use std::collections::HashSet;
use std::path::Path;

fn read_doc(docs: &StateDocs, path: &Path) -> Option<Json> {
    match docs.read(&docs.name_for(path), path) {
        Read::Value(v) | Read::Lossy(v) => Some(v),
        Read::Missing | Read::Corrupt => None,
    }
}

/// `snapshot._migrate_legacy` (bellekte; Python da yazmaz).
fn legacy_snapshots(docs: &StateDocs, now: f64) -> Result<Vec<Json>, StatusError> {
    let Ok(raw) = std::fs::read(docs.dir().join("last_snapshot.json")) else {
        return Ok(Vec::new());
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return Ok(Vec::new()); // `UnicodeDecodeError` -> [] (D2a-1)
    };
    let Ok((legacy, _)) = Json::parse_lossy(text) else {
        return Ok(Vec::new());
    };
    let Some(sessions) = legacy.get("sessions").filter(|s| s.as_array().is_some()) else {
        return Ok(Vec::new());
    };
    let saved_at = legacy
        .get("saved_at")
        .filter(|v| v.truthy())
        .cloned()
        .unwrap_or(Json::Float(now));
    Ok(vec![object([
        ("saved_at", saved_at),
        ("kind", "manual".into()),
        ("sessions", sessions.clone()),
    ])])
}

/// `len(x) if isinstance(x, list) else 0` (liste değilse 0; bozuk alan `/api/status`u düşürmez).
#[allow(clippy::unnecessary_wraps)] // çağıranlar `Result` bekliyor; hata artık yok
pub(crate) fn py_len(v: Option<&Json>, _field: &'static str) -> Result<i64, StatusError> {
    let n = match v {
        Some(Json::Array(a)) => a.len(),
        _ => 0,
    };
    Ok(i64::try_from(n).unwrap_or(i64::MAX))
}

/// `len(normalize_mirrors(x)) if isinstance(x, list) else 0`.
#[allow(clippy::unnecessary_wraps)]
fn mirror_count(v: Option<&Json>) -> Result<i64, StatusError> {
    let rows = match v {
        Some(Json::Array(a)) => a.as_slice(),
        _ => &[],
    };
    let found: HashSet<(String, String)> = rows
        .iter()
        .filter(|m| m.as_object().is_some())
        .filter_map(|m| {
            let text = |k| pycompat::strip(&pycompat::str_or_empty(m.get(k))).to_string();
            let (host, name) = (text("host"), text("name"));
            (!host.is_empty() && !name.is_empty()).then_some((host, name))
        })
        .collect();
    Ok(i64::try_from(found.len()).unwrap_or(i64::MAX))
}

/// `snapshot._load_all` (db-hazır belge ya da dosya; dict olmayan öğeler düşer).
fn snapshots_all(docs: &StateDocs, now: f64) -> Result<Vec<Json>, StatusError> {
    let path = docs.dir().join("snapshots.json");
    Ok(match read_doc(docs, &path) {
        Some(Json::Array(a)) => a.into_iter().filter(|s| s.as_object().is_some()).collect(),
        Some(_) => Vec::new(),
        None if path.exists() => Vec::new(), // bozuk/okunamıyor: legacy diriltilmez
        None => legacy_snapshots(docs, now)?,
    })
}

/// web.py `_snapshot_info` (`load_latest_snapshot`).
pub fn snapshot_info(docs: &StateDocs, now: f64) -> Result<Json, StatusError> {
    let all = snapshots_all(docs, now)?;
    let (saved_at, kind, count, mirrors) = match all.last() {
        Some(s) => (
            s.get("saved_at").cloned().unwrap_or_default(),
            s.get("kind").cloned().unwrap_or_default(),
            py_len(s.get("sessions"), "snapshot")?,
            mirror_count(s.get("mirrors"))?,
        ),
        None => (Json::Null, Json::Null, 0, 0),
    };
    Ok(object([
        ("saved_at", saved_at),
        ("kind", kind),
        ("count", Json::Int(count)),
        ("mirrors", Json::Int(mirrors)),
    ]))
}

/// `len(s.get("sessions") or [])`: Python her türün uzunluğunu alır; sayı/`true` `TypeError` (500) verir: `None`.
fn py_len_or(v: Option<&Json>) -> Option<i64> {
    let n = match v {
        None | Some(Json::Null) => 0,
        Some(Json::Array(a)) => a.len(),
        Some(Json::Object(o)) => o.len(),
        Some(Json::Str(t)) => t.chars().count(),
        Some(x) if !x.truthy() => 0, // `or []`
        Some(_) => return None,
    };
    i64::try_from(n).ok()
}

/// `snapshot.list_snapshots()`: en yeni önce {saved_at, kind (yoksa "manual"), count, mirrors}. `None` = Python bu girdide
/// istisna fırlatırdı (500): çağıran isteği Python'a bırakır.
pub fn snapshot_list(docs: &StateDocs, now: f64) -> Result<Option<Json>, StatusError> {
    let mut rows = Vec::new();
    for s in snapshots_all(docs, now)?.iter().rev() {
        let Some(count) = py_len_or(s.get("sessions")) else {
            return Ok(None);
        };
        rows.push(object([
            ("saved_at", s.get("saved_at").cloned().unwrap_or_default()),
            (
                "kind",
                s.get("kind").cloned().unwrap_or_else(|| "manual".into()),
            ),
            ("count", Json::Int(count)),
            ("mirrors", Json::Int(mirror_count(s.get("mirrors"))?)),
        ]));
    }
    Ok(Some(Json::Array(rows)))
}

/// `orch_store.load_draft`.
pub fn orch_draft(docs: &StateDocs) -> Json {
    let path = docs.dir().join("orchestration/draft.json");
    match read_doc(docs, &path)
        .as_ref()
        .and_then(|d| d.get("participants"))
    {
        Some(p @ Json::Array(_)) => p.clone(),
        _ => Json::Array(Vec::new()),
    }
}

/// `orch_store.list_runs(5)`: ada göre tersten, sözlük olan ilk 5 belge (TÜM alanlarıyla).
pub fn orch_recent(docs: &StateDocs) -> Json {
    let dir = docs.dir().join("orchestration/runs");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .map(|it| it.filter_map(|e| e.ok().map(|e| e.file_name())).collect())
        .unwrap_or_default();
    names.sort_by(|a, b| b.cmp(a));
    let runs = names
        .iter()
        .filter(|n| n.as_encoded_bytes().ends_with(b".json"))
        .filter_map(|n| read_doc(docs, &dir.join(n)))
        .filter(|d| d.as_object().is_some())
        .take(5)
        .collect();
    Json::Array(runs)
}

/// `snapshot._load_all()` (W99 `POST /api/snapshot/resume` yeniden kullanır: kopya okuyucu yok; en eski önce, en yeni son).
pub fn snapshot_entries(docs: &StateDocs, now: f64) -> Result<Vec<Json>, StatusError> {
    snapshots_all(docs, now)
}
