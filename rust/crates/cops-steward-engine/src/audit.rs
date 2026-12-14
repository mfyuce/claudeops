//! C8d dilim 22: planlama-sonrası DENETİMLER (yalnız günlüğe/state'e yazar, oturuma dokunmaz): `_audit_fable_rule` (model kuralı: penceredeki
//! Fable alt ajan sayısı 1'i aşarsa `fable_rule` olayı, 10 dk'da bir) ve `_audit_upper_main` (proje ANA oturumu fiilen üst kademede ise
//! `upper_main` olayı, KALICI "bildirildi" kaydı `state.upper_main_seen`). `model_usage.summary()` ve `_main_default_model()` çağıranca verilir.
use crate::storewrite::{py_str, StoreWriter};
use cops_state::Json;
use cops_steward_core::generic::upper_main_views;
use cops_steward_core::types::{Config, Project, SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

type Doc = Map<String, Value>;

const FABLE_WARN_SECONDS: f64 = 600.0;

fn fable_warn_at() -> &'static Mutex<HashMap<String, f64>> {
    static M: OnceLock<Mutex<HashMap<String, f64>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// py `int(x or 0)` (sayı/metin; olmazsa 0).
fn int_or_zero(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        Some(Value::Bool(b)) => i64::from(*b),
        _ => 0,
    }
}

/// py `_audit_fable_rule`. `usage` = `model_usage.summary()` (`None` = okunamadı/önbellek boş: sessiz geç).
pub fn audit_fable_rule(store: &StoreWriter, usage: Option<&Value>, now: f64) {
    let Some(mu) = usage.and_then(Value::as_object) else {
        return;
    };
    let n = int_or_zero(mu.get("fable_agents"));
    let key = store.root_str();
    let mut m = fable_warn_at().lock().unwrap_or_else(|e| e.into_inner());
    if n > 1 && now - m.get(&key).copied().unwrap_or(0.0) > FABLE_WARN_SECONDS {
        m.insert(key, now);
        let top: Vec<Json> = mu
            .get("fable_top")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .take(3)
                    .map(|x| jv(x.get("label").unwrap_or(&Value::Null)))
                    .collect()
            })
            .unwrap_or_default();
        store.log(
            "fable_rule",
            vec![
                ("fable_agents", Json::from(n)),
                (
                    "window_minutes",
                    jv(mu.get("window_minutes").unwrap_or(&Value::Null)),
                ),
                ("top", Json::Array(top)),
            ],
            now,
        );
    }
}

/// `_audit_upper_main` girdileri.
pub struct UpperIn<'a> {
    pub cfg: &'a Config,
    pub views: &'a [SessionView],
    pub projects: &'a IndexMap<String, Project>,
    pub world: &'a World,
    /// `_main_default_model()`
    pub main_default: &'a str,
}

/// py `_upper_main_same`.
fn same(ent: &Doc, v: &SessionView) -> bool {
    let s = |k: &str| {
        ent.get(k)
            .map(py_str)
            .filter(|x| !x.is_empty() && x != "None")
    };
    if !v.live_model.is_empty() && s("model").is_some_and(|m| m != v.live_model) {
        return false;
    }
    if !v.live_effort.is_empty() && s("effort").is_some_and(|e| e != v.live_effort) {
        return false;
    }
    let st = ent.get("started_at").and_then(Value::as_f64).unwrap_or(0.0);
    if v.started_at != 0.0 && st != 0.0 && (st - v.started_at).abs() > 2.0 {
        return false;
    }
    true
}

/// py `_audit_upper_main`.
pub fn audit_upper_main(store: &StoreWriter, i: &UpperIn<'_>, now: f64) {
    if !i.cfg.upper_main_warn {
        return;
    }
    let flagged: IndexMap<&str, &SessionView> =
        upper_main_views(i.views, i.projects, i.cfg, Some(i.world), i.main_default)
            .into_iter()
            .map(|v| (v.name.as_str(), v))
            .collect();
    let known_ok: HashSet<&str> = i
        .views
        .iter()
        .filter(|v| v.running && !v.live_model.is_empty() && !v.live_effort.is_empty())
        .map(|v| v.name.as_str())
        .filter(|n| !flagged.contains_key(n))
        .collect();
    let Ok(st) = store.reader().state(&store.sid_str()) else {
        return;
    };
    let mut seen: Doc = match st.get("upper_main_seen") {
        Some(Value::Object(o)) => o.clone(),
        _ => Map::new(),
    };
    let mut changed = false;
    let drop: Vec<String> = seen
        .keys()
        .filter(|n| known_ok.contains(n.as_str()))
        .cloned()
        .collect();
    for n in drop {
        seen.shift_remove(&n);
        changed = true;
    }
    for (name, v) in &flagged {
        let ent = seen.get(*name).and_then(Value::as_object).cloned();
        if ent.as_ref().is_some_and(|e| same(e, v)) {
            continue;
        }
        let prev = ent.unwrap_or_default();
        let pick = |live: &str, k: &str| -> String {
            if live.is_empty() {
                prev.get(k)
                    .map(py_str)
                    .filter(|x| x != "None")
                    .unwrap_or_default()
            } else {
                live.to_string()
            }
        };
        seen.insert(
            (*name).to_string(),
            json!({"model": pick(&v.live_model, "model"), "effort": pick(&v.live_effort, "effort"),
                   "started_at": v.started_at, "at": now}),
        );
        changed = true;
        let project = v
            .blueprint
            .clone()
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| v.name.clone());
        let mut f: Vec<(&str, Json)> = vec![
            ("name", Json::from(*name)),
            ("project", Json::from(project.as_str())),
            ("model", Json::from(v.live_model.as_str())),
            ("effort", Json::from(v.live_effort.as_str())),
        ];
        let host = cops_steward_core::identity::normalize_host(&Value::from(v.host.as_str()));
        if !host.is_empty() {
            f.push(("host", Json::from(v.host.as_str())));
        }
        store.log("upper_main", f, now);
    }
    if changed {
        let _ = store.set_state_value("upper_main_seen", Value::Object(seen));
    }
}

/// `model_usage.summary()` kaynağı: süreç başına bir kez bağlanır (ikili `cops-ep-status::ModelUsage`a bağlar); bağlı değilse `None`
/// (Python'da önbellek boş = `{}`: sessiz geç).
pub type UsageProvider = Box<dyn Fn(f64) -> Option<Value> + Send + Sync>;
static USAGE: OnceLock<UsageProvider> = OnceLock::new();

pub fn set_usage_provider(p: UsageProvider) -> bool {
    USAGE.set(p).is_ok()
}

pub fn usage_summary(now: f64) -> Option<Value> {
    USAGE.get().and_then(|p| p(now))
}
