//! `web._snapshot_save` + `_live_snapshot_entries` + `_live_mirror_entries`.
use crate::store::save_snapshot;
use crate::{SnapshotGate, LOCAL_HOST_NAME};
use cops_state::{Json, Map, StateDocs};

fn s(v: &Option<String>) -> Json {
    v.as_ref().map_or(Json::Null, |x| Json::Str(x.clone()))
}

/// `_live_snapshot_entries`.
pub(crate) fn live_entries(g: &dyn SnapshotGate) -> Vec<Json> {
    g.sessions()
        .into_iter()
        .map(|x| {
            let (mut model, mut effort) = (x.model.clone(), x.effort.clone());
            if x.cli == "claude" {
                if let Some(sid) = x.sid.as_deref().filter(|v| !v.is_empty()) {
                    if let Some((m, e)) = g.live_model_effort(&x.cwd, sid) {
                        model = m.filter(|v| !v.is_empty()).or(model);
                        effort = e.filter(|v| !v.is_empty()).or(effort);
                    }
                }
            }
            let mut o = Map::new();
            o.insert("name".into(), Json::Str(x.name));
            o.insert("cwd".into(), Json::Str(x.cwd));
            o.insert("model".into(), s(&model));
            o.insert("permission_mode".into(), s(&x.permission_mode));
            o.insert("effort".into(), s(&effort));
            o.insert("cli".into(), Json::Str(x.cli));
            Json::Object(o)
        })
        .collect()
}

/// `_live_mirror_entries`: yalnız uzak host'lar, `(host, ad)` sıralı.
pub(crate) fn live_mirrors(g: &dyn SnapshotGate) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = g
        .running_mirrors()
        .unwrap_or_default()
        .iter()
        .filter_map(|spec| {
            let (host, name) = spec.split_once(':').unwrap_or((spec, ""));
            (!host.is_empty() && !name.is_empty() && host != LOCAL_HOST_NAME)
                .then(|| (host.to_string(), name.to_string()))
        })
        .collect();
    out.sort();
    out
}

/// `_snapshot_save`: `{"ok", "saved_at", "count", "mirrors"}`; `None` = Python'a bırak.
pub fn snapshot_save(docs: &StateDocs, g: &dyn SnapshotGate, now: f64) -> Option<Json> {
    let entries = live_entries(g);
    let mirrors = live_mirrors(g);
    let n = entries.len();
    let data = save_snapshot(docs, entries, "manual", &mirrors, now)?;
    let mut o = Map::new();
    o.insert("ok".into(), Json::Bool(true));
    o.insert("saved_at".into(), data.get("saved_at")?.clone());
    o.insert("count".into(), Json::Int(i64::try_from(n).ok()?));
    o.insert(
        "mirrors".into(),
        Json::Int(i64::try_from(mirrors.len()).ok()?),
    );
    Some(Json::Object(o))
}
