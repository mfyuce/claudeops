//! `web_steward._collect_views`in YEREL kolu (saf): `/api/status` satırları + süreç olguları -> `SessionView`.
//!
//! Olgular (son cevap, son etkinlik, bağlam, sahip diyaloğu, alt ajan, başlama anı, ucli boşta bilgisi) çağıranda
//! okunur ([`LocalFacts`], oturum adına göre; yalnız ÇALIŞAN ve taranmış oturumda uygulanır, Python `live.get(name)`).
//! Uzak satırlar (`_remote_views`) C8b dilim 3.
use cops_steward_core::identity::{derived_of, normalize_host};
use cops_steward_core::pyc::truthy;
use cops_steward_core::types::{SessionView, World};
use cops_steward_core::world::select_rows;
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

type Doc = Map<String, Value>;

/// `DEFAULT_CLI`
pub const DEFAULT_CLI: &str = "claude";

/// Çalışan bir oturumun süreç/transkript olguları. Okunamayan alan Python'daki istisna yedeğiyle aynı değeri taşır
/// (boş metin, 0.0, `None`, `false`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalFacts {
    pub last_assistant: String,
    pub last_activity: f64,
    pub context_tokens: Option<i64>,
    pub question_open: bool,
    pub owner_input_at: f64,
    pub waiting_for: String,
    pub waiting_since: f64,
    pub subagent_active: bool,
    pub shell_only_stale: bool,
    pub started_at: f64,
    /// yalnız ucli (diğerlerinde varsayılan kalır)
    pub idle_since: f64,
    pub cache_ttl: String,
}

/// `r.get(k) or ""` (metin değilse Python `str()`; burada JSON metni, yalnız elle bozulmuş satırda fark eder).
fn text(r: &Doc, k: &str) -> String {
    match r.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(v) if truthy(v) => v.to_string(),
        _ => String::new(),
    }
}

/// Satırdaki ham değer (`r.get(k)`): Python türe bakmadan atar; çekirdek tipine sığmayan değer `None`.
fn opt_bool(r: &Doc, k: &str) -> Option<bool> {
    r.get(k).and_then(Value::as_bool)
}

fn opt_int(r: &Doc, k: &str) -> Option<i64> {
    r.get(k).and_then(Value::as_i64)
}

/// Yerel görünümler: satır seçimi `select_rows` (uzak host'lu satırlar önce süzülür, taze host kümesi boş).
pub fn local_views(
    rows: &[Doc],
    facts: &IndexMap<String, LocalFacts>,
    world: &World,
) -> Vec<SessionView> {
    let local: Vec<Doc> = rows
        .iter()
        .filter(|r| normalize_host(r.get("host").unwrap_or(&Value::Null)).is_empty())
        .cloned()
        .collect();
    let mut out = Vec::new();
    for r in select_rows(&local, world, &BTreeSet::new()) {
        let name = text(&r, "name");
        let cli = text(&r, "cli");
        let blueprint = if r.get("instance").is_some_and(truthy) {
            r.get("blueprint")
                .and_then(Value::as_str)
                .map(str::to_string)
        } else {
            None
        };
        let mut v = SessionView {
            name: name.clone(),
            running: r.get("running").is_some_and(truthy),
            cwd: text(&r, "cwd"),
            cli: if cli.is_empty() {
                DEFAULT_CLI.into()
            } else {
                cli
            },
            blueprint,
            busy: opt_bool(&r, "busy"),
            history_size: opt_int(&r, "history_size"),
            needs_ho: opt_bool(&r, "needs_ho"),
            tmux: r.get("tmux").is_some_and(truthy),
            model: text(&r, "model"),
            live_model: text(&r, "live_model"),
            live_effort: text(&r, "live_effort"),
            ..SessionView::default()
        };
        if v.running {
            if let Some(f) = facts.get(&name) {
                v.last_assistant = f.last_assistant.clone();
                v.last_activity = f.last_activity;
                v.context_tokens = f.context_tokens;
                v.question_open = f.question_open;
                v.owner_input_at = f.owner_input_at;
                v.waiting_for = f.waiting_for.clone();
                v.waiting_since = f.waiting_since;
                v.subagent_active = f.subagent_active;
                v.shell_only_stale = f.shell_only_stale;
                v.started_at = f.started_at;
                v.idle_since = f.idle_since;
                v.cache_ttl = f.cache_ttl.clone();
            }
        }
        if v.blueprint.as_deref().unwrap_or("").is_empty() {
            let key = world.project_key(&name);
            if !key.is_empty() && key != name && derived_of(&name, &key) {
                v.blueprint = Some(key);
            }
        }
        // adı projeden türemeyen ama `owned`da kayıtlı oturum projesinindir
        let registered = world.registered_project(&name, v.blueprint.as_deref());
        if !registered.is_empty() {
            v.blueprint = Some(registered);
        }
        out.push(v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// py: test_steward_remote.TestEngineRemote.test_registered_local_session_with_another_name_belongs_to_its_project
    #[test]
    fn registered_session_with_another_name_belongs_to_its_project() {
        let mut w = World {
            sid: "default".into(),
            is_adhoc_owner: true,
            ..World::default()
        };
        for p in ["loc", "oiso"] {
            w.owners.insert(p.into(), "default".into());
        }
        w.owned.insert("loc".into(), "eski-ad20261118".into());
        let row = |v: Value| v.as_object().cloned().unwrap();
        let rows = [
            row(json!({"name": "eski-ad20261118", "running": true})),
            row(json!({"name": "oiso-elle", "running": true})),
        ];
        let views = local_views(&rows, &IndexMap::new(), &w);
        let got: Vec<(&str, &str)> = views
            .iter()
            .map(|v| (v.name.as_str(), v.project()))
            .collect();
        assert_eq!(
            got,
            [("eski-ad20261118", "loc"), ("oiso-elle", "oiso-elle")]
        );
        assert_eq!(w.session_class("eski-ad20261118", Some("loc")), "own");
        // blueprint'i başka kayıtlı projeyi gösteren oturum kayda rağmen o projenin
        let other = [row(
            json!({"name": "eski-ad20261118", "running": true, "instance": true, "blueprint": "oiso"}),
        )];
        let views = local_views(&other, &IndexMap::new(), &w);
        assert_eq!(views[0].project(), "oiso");
    }
}
