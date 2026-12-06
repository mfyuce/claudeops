//! `GET /api/steward/review/findings` ve `/review/models` (web_steward.py `http_review_findings` / `http_review_models`).
//! Depolar `cops-review-core::ReviewStore` ile DEĞİL salt okuma [`store::load`] ile okunur (yükleyici bozuk dosyada kanıt
//! yedeği yazar); model sağlığı hesabı ve özet metni o crate'in saf işlevleri.
use crate::digests::is_reviewer;
use crate::store;
use cops_review_core::{report, targets};
use cops_state::{pycompat, Json, Map, StateDocs};
use std::path::PathBuf;

/// `review.HEALTH_DAYS` / `HEALTH_MIN_RUNS` / `HEALTH_MAX_RATE`.
const HEALTH: (f64, i64, f64) = (7.0, 5, 0.25);

/// `_reviewer_cfg`: `Ok(kök)` = reviewer kimliği, `Err(yanıt)` = Python'un red yanıtı.
pub(crate) fn reviewer(
    docs: &StateDocs,
    raw_query: &str,
) -> Option<Result<(String, PathBuf), Json>> {
    let sid = store::sid(docs, raw_query)?;
    Some(if is_reviewer(docs, &sid)? {
        let root = store::root(docs, &sid);
        Ok((sid, root))
    } else {
        Err(store::error(&format!("steward {sid} is not a reviewer")))
    })
}

/// Sözlük depo: yok ya da sözlük olmayan = boş.
fn dict(docs: &StateDocs, path: &std::path::Path) -> Option<Map> {
    Some(match store::load(docs, path)? {
        Some(Json::Object(m)) => m,
        _ => Map::new(),
    })
}

/// `_finite_only`un değiştireceği (ve günlüğe yazacağı) ya da Python'un farklı okuyacağı değer var mı.
fn unsafe_number(v: &Json) -> bool {
    match v {
        Json::Float(f) => !f.is_finite(),
        Json::BigInt(_) => true,
        Json::Array(a) => a.iter().any(unsafe_number),
        Json::Object(m) => m.values().any(unsafe_number),
        _ => false,
    }
}

/// `str(r.get(alan))`; dize/tam sayı/mantıksal/yok dışı türde `None`.
fn py_str(v: Option<&Json>) -> Option<String> {
    match v {
        None | Some(Json::Null) => Some("None".into()),
        Some(Json::Str(s)) => Some(s.clone()),
        Some(Json::Int(i)) => Some(i.to_string()),
        Some(Json::Bool(b)) => Some(if *b { "True" } else { "False" }.into()),
        _ => None,
    }
}

pub fn findings(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let (_, root) = match reviewer(docs, raw_query)? {
        Ok(x) => x,
        Err(e) => return Some(e),
    };
    let data = dict(docs, &root.join("findings.json"))?;
    let (project, state) = (
        store::stripped(raw_query, "project"),
        store::stripped(raw_query, "state"),
    );
    let wanted = |row: &Map, field: &str, want: &str| {
        want.is_empty() || row.get(field).and_then(Json::as_str) == Some(want)
    };
    let mut rows = Vec::new();
    for (id, v) in data {
        let Json::Object(mut row) = v else { continue };
        if !wanted(&row, "project", &project) || !wanted(&row, "state", &state) {
            continue;
        }
        row.insert("id".into(), Json::from(id.as_str()));
        let key = (
            py_str(row.get("project"))?,
            py_str(row.get("review_file"))?,
            py_str(row.get("ref"))?,
        );
        let row = Json::Object(row);
        if unsafe_number(&row) {
            return None;
        }
        rows.push((key, row));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    Some(store::object([
        ("ok", Json::Bool(true)),
        (
            "findings",
            Json::Array(rows.into_iter().map(|x| x.1).collect()),
        ),
    ]))
}

pub fn models(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let (sid, root) = match reviewer(docs, raw_query)? {
        Ok(x) => x,
        Err(e) => return Some(e),
    };
    let mut history = dict(docs, &root.join("review_history.json"))?;
    let runs = match history.shift_remove("runs") {
        Some(Json::Array(a)) => a,
        _ => Vec::new(),
    };
    // `str()`i taklit edilmeyen türler ve Python'un farklı okuyacağı sayılar
    for r in runs.iter().filter_map(Json::as_object) {
        let text = |k: &str| matches!(r.get(k), None | Some(Json::Null | Json::Str(_)));
        if !text("pair") || !text("status") || matches!(r.get("at"), Some(Json::BigInt(_))) {
            return None;
        }
    }
    let history = store::object([("runs", Json::Array(runs))]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    let rows = report::model_health(&history, now, HEALTH.0, HEALTH.1, HEALTH.2);
    let cfg = store::settings(docs)?.steward_config(&sid).ok()?;
    let mut excluded = targets::split_models(pycompat::strip(cfg.str_of("review_excluded")));
    excluded.sort();
    let digest = report::health_digest(&rows, &excluded, HEALTH.0, "tr");
    Some(store::object([
        ("ok", Json::Bool(true)),
        (
            "models",
            Json::Array(rows.iter().map(report::HealthRow::to_json).collect()),
        ),
        (
            "excluded",
            Json::Array(excluded.iter().map(|s| Json::from(s.as_str())).collect()),
        ),
        ("digest", Json::from(digest.as_str())),
    ]))
}
