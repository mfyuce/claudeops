//! `web._snapshot_resume` + `_snapshot_resume_mirrors`.
use crate::store::{load_all, normalize_mirrors};
use crate::{MirrorOpen, SnapshotGate, MIRROR_SPACING};
use cops_state::instances::{derived_name, DIAG_PREFIX};
use cops_state::pycompat::{str_or_empty, strip};
use cops_state::{Json, Map, StateDocs};

pub struct ResumeReq {
    /// `None` = en son kayıt.
    pub saved_at: Option<f64>,
    pub hidden: bool,
    pub en: bool,
    /// Panelin kendi portu (mirror penceresi buna bağlanır).
    pub port: u16,
}

fn row(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

fn err_json(e: Option<String>) -> Json {
    e.map_or(Json::Null, Json::Str)
}

/// `str(entry.get(k) or "")` yalnız dize/null için; başka tür `None` (Python `str()` yorumu: Python'a).
fn text(e: &Map, k: &str) -> Option<String> {
    match e.get(k) {
        None | Some(Json::Null) => Some(String::new()),
        Some(Json::Str(_)) => Some(str_or_empty(e.get(k))),
        _ => None,
    }
}

fn status_of(rows: &[Json], st: &str) -> i64 {
    rows.iter()
        .filter(|r| r.get("status").and_then(Json::as_str) == Some(st))
        .count() as i64
}

fn mirrors_resume(
    g: &dyn SnapshotGate,
    entries: &[(String, String)],
    hidden: bool,
    port: u16,
    en: bool,
) -> Vec<Json> {
    let mut results = Vec::new();
    let mut gap = false;
    for (host, name) in entries {
        let base = |st: &str| {
            vec![
                ("host", Json::Str(host.clone())),
                ("name", Json::Str(name.clone())),
                ("status", Json::Str(st.into())),
            ]
        };
        if hidden {
            results.push(row(base("skipped_hidden")));
            continue;
        }
        if gap && !MIRROR_SPACING.is_zero() {
            g.sleep(MIRROR_SPACING);
        }
        gap = false;
        match g.open_mirror(name, host, port, en) {
            MirrorOpen::Failed(e) => {
                let mut r = base("failed");
                r.push(("error", err_json(e)));
                results.push(row(r));
            }
            MirrorOpen::AlreadyOpen => results.push(row(base("already_open"))),
            MirrorOpen::Opened => {
                results.push(row(base("opened")));
                gap = true;
            }
        }
    }
    results
}

/// `_snapshot_resume` başarı yolu; `None` = Python'a bırak (kayıt yok/boş, bozuk şekil, geçmiş okunamıyor).
pub fn snapshot_resume(docs: &StateDocs, g: &dyn SnapshotGate, req: &ResumeReq) -> Option<Json> {
    let all = load_all(docs)?;
    let snap = match req.saved_at {
        Some(t) => all
            .iter()
            .find(|s| s.get("saved_at").and_then(Json::as_f64) == Some(t))?,
        None => all.last()?,
    };
    let entries: &[Json] = match snap.get("sessions") {
        None | Some(Json::Null) => &[],
        Some(Json::Array(a)) => a,
        _ => return None,
    };
    let mirror_entries = normalize_mirrors(snap.get("mirrors"))?;
    if entries.is_empty() && mirror_entries.is_empty() {
        return None; // no_snapshot
    }
    // Python bozuk girdide (`entry.get`) 500 verir: hepsini baştan doğrula, yan etkiden ÖNCE.
    for e in entries {
        let m = e.as_object()?;
        for k in ["name", "cwd", "cli", "model", "permission_mode", "effort"] {
            text(m, k)?;
        }
    }
    let live = g.sessions();
    let live_names: Vec<&str> = live.iter().map(|s| s.name.as_str()).collect();
    let mut results: Vec<Json> = Vec::new();
    for entry in entries {
        let m = entry.as_object()?;
        let t = |k: &str| text(m, k).unwrap_or_default();
        let name = strip(&t("name")).to_string();
        if name.is_empty() {
            continue;
        }
        let r_ok = |st: &str| {
            row(vec![
                ("name", Json::Str(name.clone())),
                ("status", Json::Str(st.into())),
            ])
        };
        let r_fail = |e: Option<String>| {
            row(vec![
                ("name", Json::Str(name.clone())),
                ("status", Json::Str("failed".into())),
                ("error", err_json(e)),
            ])
        };
        if live_names.contains(&name.as_str()) {
            results.push(r_ok("already_running"));
            continue;
        }
        let (cwd, cli, model) = (t("cwd"), t("cli"), t("model"));
        let (perm, effort) = (t("permission_mode"), t("effort"));
        if let Some((base, _, _)) = derived_name(&name) {
            if !cwd.is_empty()
                && live.iter().any(|s| {
                    s.cwd == cwd && derived_name(&s.name).is_some_and(|(b, _, _)| b == base)
                })
            {
                results.push(row(vec![
                    ("name", Json::Str(name.clone())),
                    ("status", Json::Str("already_running".into())),
                    ("superseded", Json::Bool(true)),
                ]));
                continue;
            }
        }
        let state = g.fleet_state(&name);
        if state.is_none() && !g.instance_exists(&name) {
            if let Some((base, _, _)) = derived_name(&name) {
                let bp = if base == DIAG_PREFIX {
                    None
                } else {
                    g.infer_blueprint(&name, &cwd)
                };
                let cli_known = g.known_cli(&cli);
                g.record_instance(
                    &name,
                    bp.as_deref(),
                    &cwd,
                    &cli_known,
                    &model,
                    &perm,
                    &effort,
                );
            } else if let Err(e) = g.register_project(&name, &cwd, &model, &cli, req.en) {
                results.push(r_fail(e));
                continue;
            }
        } else if state.as_deref().is_some_and(|s| s != "active") {
            g.activate(&name);
        }
        match g.start(&name, &model, &perm, &effort, &cli, req.hidden, req.en) {
            Ok(()) => results.push(r_ok("started")),
            Err(e) => results.push(r_fail(e)),
        }
    }
    let mres = mirrors_resume(g, &mirror_entries, req.hidden, req.port, req.en);
    let n = |v: i64| Json::Int(v);
    let mut o = Map::new();
    o.insert("ok".into(), Json::Bool(true));
    o.insert("started".into(), n(status_of(&results, "started")));
    o.insert(
        "already_running".into(),
        n(status_of(&results, "already_running")),
    );
    o.insert("failed".into(), n(status_of(&results, "failed")));
    o.insert("mirrors_opened".into(), n(status_of(&mres, "opened")));
    o.insert(
        "mirrors_already_open".into(),
        n(status_of(&mres, "already_open")),
    );
    o.insert("mirrors_failed".into(), n(status_of(&mres, "failed")));
    o.insert(
        "mirrors_skipped".into(),
        n(status_of(&mres, "skipped_hidden")),
    );
    // Python anahtar sırası: ok, results, started, already_running, failed, mirrors, mirrors_opened, ...
    let mut ordered = Map::new();
    ordered.insert("ok".into(), o.swap_remove("ok")?);
    ordered.insert("results".into(), Json::Array(results));
    for k in ["started", "already_running", "failed"] {
        ordered.insert(k.into(), o.swap_remove(k)?);
    }
    ordered.insert("mirrors".into(), Json::Array(mres));
    for k in [
        "mirrors_opened",
        "mirrors_already_open",
        "mirrors_failed",
        "mirrors_skipped",
    ] {
        ordered.insert(k.into(), o.swap_remove(k)?);
    }
    Some(Json::Object(ordered))
}
