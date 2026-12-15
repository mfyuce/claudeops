//! G7 dilim 45: `GET /api/steward/{services,jobs}` (web_steward.py `http_services` / `http_jobs`; steward_jobs.py `load_services`,
//! `load_jobs`, `is_open`, `job_view`, `token_file_path`, `token_file_warning`, `default_service`). Yalnız dosyalar. `jobs`
//! uçta `refresh=1` (varaka'ya yoklama) ve `kinds=1` (varaka'ya HTTP) Python'a bırakılır. Token DEĞERİ hiçbir yerde okunmaz.
use crate::projview::or_float;
use crate::store::{self, unsafe_number};
use cops_ep_state::badge::valid_name;
use cops_state::{pycompat, Json, Map, StateDocs};
use indexmap::IndexMap;
use std::os::unix::fs::PermissionsExt;

const OPEN_STATES: [&str; 3] = ["awaiting_approval", "queued", "running"];
const TERMINAL_STATES: [&str; 4] = ["done", "failed", "cancelled", "lost"];
const JOBS_LIST_MAX: usize = 100;
const DEFAULT_SERVICE: &str = "varaka";

/// `sj.load_services()`: ad -> kayıt, ADA GÖRE sıralı (Python yalnız `sorted(...)` ile kullanır).
pub(crate) fn load_services(docs: &StateDocs) -> Option<IndexMap<String, Map>> {
    let raw = store::load(docs, &docs.dir().join("steward").join("services.json"))?;
    if raw.as_ref().is_some_and(unsafe_number) {
        return None;
    }
    let mut rows: Vec<(String, Map)> = match raw {
        Some(Json::Object(m)) => m
            .into_iter()
            .filter(|(n, _)| valid_name(n))
            .filter_map(|(n, r)| match r {
                Json::Object(r) => Some((n, r)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    Some(rows.into_iter().collect())
}

/// `sj.load_jobs(paths_for(sid))`: yalnız nesne kayıtları.
fn load_jobs(docs: &StateDocs, sid: &str) -> Option<Vec<Map>> {
    let raw = store::load(docs, &store::root(docs, sid).join("jobs.json"))?;
    if raw.as_ref().is_some_and(unsafe_number) {
        return None;
    }
    Some(match raw {
        Some(Json::Array(a)) => a
            .into_iter()
            .filter_map(|j| match j {
                Json::Object(m) => Some(m),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    })
}

/// `sj.is_open(j)`.
fn is_open(j: &Map) -> bool {
    match j.get("state") {
        Some(Json::Str(s)) => {
            OPEN_STATES.contains(&s.as_str())
                || (!s.is_empty() && !TERMINAL_STATES.contains(&s.as_str()))
        }
        _ => false,
    }
}

/// `sj.token_file_path(svc)`; `None` = `~kullanıcı` açılımı (Python `pwd` okur) ya da dize olmayan yol.
fn token_file_path(svc: &Map) -> Option<String> {
    let tf = match svc.get("auth") {
        Some(Json::Object(a)) => match a.get("token_file") {
            None | Some(Json::Null) => String::new(),
            Some(Json::Str(s)) => s.clone(),
            Some(v) if !v.truthy() => String::new(),
            Some(_) => return None,
        },
        _ => String::new(),
    };
    crate::post::expanduser(&tf)
}

/// `sj.token_file_warning(path)`.
fn token_file_warning(path: &str) -> String {
    let Ok(m) = std::fs::metadata(path) else {
        return String::new();
    };
    let mode = m.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        format!("token dosyası 0o{mode:o} izinli (başkaları okuyabilir): chmod 600 {path}")
    } else {
        String::new()
    }
}

/// `sj.default_service()`.
pub(crate) fn default_service(svcs: &IndexMap<String, Map>) -> String {
    if svcs.contains_key(DEFAULT_SERVICE) {
        DEFAULT_SERVICE.to_string()
    } else if svcs.len() == 1 {
        svcs.keys().next().cloned().unwrap_or_default()
    } else {
        String::new()
    }
}

fn or_default(v: Option<&Json>, d: &str) -> Json {
    match v {
        Some(j) if j.truthy() => j.clone(),
        _ => Json::from(d),
    }
}

pub fn services(docs: &StateDocs) -> Option<Json> {
    let settings = store::settings(docs)?;
    let mut open_by: IndexMap<String, i64> = IndexMap::new();
    for k in settings.steward_ids() {
        for j in load_jobs(docs, &k)? {
            if is_open(&j) {
                *open_by
                    .entry(pycompat::str_or_empty(j.get("service")))
                    .or_insert(0) += 1;
            }
        }
    }
    let svcs = load_services(docs)?;
    let default = default_service(&svcs);
    let mut rows = Vec::new();
    for (n, r) in &svcs {
        let tf = token_file_path(r)?;
        let present = !tf.is_empty() && std::fs::metadata(&tf).is_ok_and(|m| m.is_file());
        rows.push(store::object([
            ("name", Json::from(n.as_str())),
            (
                "url",
                r.get("url").cloned().unwrap_or_else(|| Json::from("")),
            ),
            ("match", or_default(r.get("match"), "prefix")),
            ("label", or_default(r.get("label"), n)),
            ("token_file", Json::from(tf.as_str())),
            ("token_present", Json::Bool(present)),
            (
                "token_warning",
                Json::from(if tf.is_empty() {
                    String::new()
                } else {
                    token_file_warning(&tf)
                }),
            ),
            ("open_jobs", Json::Int(open_by.get(n).copied().unwrap_or(0))),
            ("default", Json::Bool(*n == default)),
        ]));
    }
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("services", Json::Array(rows)),
    ]))
}

/// `sj.job_view(j)`.
fn job_view(j: &Map) -> Json {
    const KEYS: [&str; 16] = [
        "id",
        "service",
        "project",
        "kind",
        "state",
        "created_at",
        "last_polled",
        "delivered",
        "idempotency_key",
        "result_summary",
        "approval_state",
        "error_code",
        "error",
        "artifacts",
        "position",
        "wait_reason",
    ];
    let mut out = Map::new();
    for k in KEYS {
        let Some(v) = j.get(k) else { continue };
        let empty = match v {
            Json::Null => true,
            Json::Str(s) => s.is_empty(),
            Json::Array(a) => a.is_empty(),
            _ => false,
        };
        if !empty {
            out.insert(k.into(), v.clone());
        }
    }
    out.insert("open".into(), Json::Bool(is_open(j)));
    if j.get("state").and_then(Json::as_str) == Some("awaiting_approval") {
        out.insert(
            "note".into(),
            Json::from("waiting for a HUMAN admin to approve in varaka; do not try to approve it, tell the owner"),
        );
    }
    Json::Object(out)
}

pub fn jobs(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let state = store::param(raw_query, "state").unwrap_or_else(|| "open".into());
    let project = store::stripped(raw_query, "project");
    let job_id = store::stripped(raw_query, "id");
    let on = |k: &str| matches!(store::param(raw_query, k).as_deref(), Some("1" | "true"));
    if on("refresh") || on("kinds") {
        return None; // varaka'ya ağ çağrısı / bekleyen iş parçacığı
    }
    let mut jobs = load_jobs(docs, &sid)?;
    if !job_id.is_empty() {
        jobs.retain(|j| pycompat::str_opt(j.get("id")) == job_id);
    }
    if !project.is_empty() {
        jobs.retain(|j| {
            j.get("project")
                .is_some_and(|p| p.py_eq(&Json::from(project.as_str())))
        });
    }
    if state == "open" {
        jobs.retain(is_open);
    } else if !state.is_empty() && state != "all" {
        jobs.retain(|j| {
            j.get("state")
                .is_some_and(|s| s.py_eq(&Json::from(state.as_str())))
        });
    }
    let mut keyed = Vec::new();
    for j in jobs {
        keyed.push((-or_float(j.get("created_at"))?, j));
    }
    keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    keyed.truncate(JOBS_LIST_MAX);
    let names: Vec<Json> = load_services(docs)?
        .keys()
        .map(|n| Json::from(n.as_str()))
        .collect();
    Some(store::object([
        ("ok", Json::Bool(true)),
        (
            "jobs",
            Json::Array(keyed.iter().map(|(_, j)| job_view(j)).collect()),
        ),
        ("services", Json::Array(names)),
    ]))
}
