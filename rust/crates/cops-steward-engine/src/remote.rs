//! Uzak host satırları (C8b dilim 3f): `_remote_snapshot`/`_with_availability`/`_remote_views` (zenginleştirmesiz), SALT OKUMA.
//!
//! Kaynak yerel `/api/status` birleşik yükü: uzak satırlar `host` alanıyla `sessions`ta, host sağlığı `hosts[]`ta (`web_hosts.
//! merge_status`, poller önbelleği). Farklar (karşılaştırma raporunda `remote_facts` olarak sınıflanır): (1) `hosts[]` `last_ok_at`
//! TAŞIMAZ, taze = `ok` (Python: `ok` VE son başarılı poll <= 60 sn; stale-while-error bayat satırı burada taze görünür),
//! (2) geri çekilme (`_HOST_HEALTH`) Python süreç belleğidir, görülemez, (3) host `session_facts` zenginleştirmesi (son asistan,
//! başlangıç, alt ajan) bu dosyada YAPILMAZ (`subagent_unknown` kalır, `last_assistant` boş); G/Ç'li saf-karar dilimi
//! `remote_facts.rs` (`remote_views_enriched`). Gölge tick (`shadow.rs`) henüz onu çağırmaz (rota/tick bağı yok).
use cops_steward_core::identity::{derived_of, normalize_host};
use cops_steward_core::pyc::truthy;
use cops_steward_core::types::{Config, SessionView, World};
use cops_steward_core::world::select_rows;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

type Doc = Map<String, Value>;

/// py: `_host_fresh` (yaklaşık): `hosts[]` girdisi `ok`.
pub fn fresh_hosts(host_status: &[Doc], wanted: &BTreeSet<String>) -> BTreeSet<String> {
    host_status
        .iter()
        .filter(|h| h.get("ok").is_some_and(truthy))
        .filter_map(|h| h.get("name").and_then(Value::as_str))
        .filter(|n| wanted.contains(*n))
        .map(str::to_string)
        .collect()
}

/// py: `_with_availability`
pub fn with_availability(mut world: World, cfg: &Config, fresh: &BTreeSet<String>) -> World {
    if world.hosts.is_empty() {
        return world;
    }
    let mut down: BTreeSet<String> = world
        .hosts
        .iter()
        .filter(|(_, h)| !fresh.contains(h.as_str()))
        .map(|(p, _)| p.clone())
        .collect();
    if cfg.mode != "observe" && !cfg.remote_actions {
        down.extend(world.hosts.keys().cloned());
    }
    world.unavailable = down;
    world
}

fn tokens(r: &Doc) -> Option<i64> {
    let t = r.get("context").and_then(Value::as_object)?.get("tokens")?;
    let n = match t {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64))?,
        _ => return None,
    };
    (n > 0).then_some(n)
}

fn text(r: &Doc, k: &str) -> String {
    match r.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(v) if truthy(v) => v.to_string(),
        _ => String::new(),
    }
}

/// py: `_remote_view` (+ `_remote_views`taki `blueprint` çözümü).
pub fn remote_view(r: &Doc, host: &str, now: f64, world: &World) -> SessionView {
    let tok = tokens(r);
    let age = r
        .get("cache")
        .and_then(Value::as_object)
        .and_then(|c| c.get("age"))
        .and_then(Value::as_f64);
    let cli = text(r, "cli");
    let mut v = SessionView {
        name: text(r, "name"),
        running: r.get("running").is_some_and(truthy),
        cwd: text(r, "cwd"),
        cli: if cli.is_empty() { "claude".into() } else { cli },
        blueprint: if r.get("instance").is_some_and(truthy) {
            r.get("blueprint")
                .and_then(Value::as_str)
                .map(str::to_string)
        } else {
            None
        },
        busy: r.get("busy").and_then(Value::as_bool),
        history_size: if tok.is_some() {
            r.get("history_size").and_then(Value::as_i64)
        } else {
            None
        },
        needs_ho: r.get("needs_ho").and_then(Value::as_bool),
        tmux: r.get("tmux").is_some_and(truthy),
        model: text(r, "model"),
        context_tokens: tok,
        host: host.to_string(),
        subagent_unknown: true,
        live_model: text(r, "live_model"),
        live_effort: text(r, "live_effort"),
        waiting_for: text(r, "waiting_for"),
        ..SessionView::default()
    };
    if v.running {
        if let Some(a) = age.filter(|a| *a >= 0.0) {
            v.last_activity = now - a;
        }
    }
    if v.blueprint.as_deref().unwrap_or("").is_empty() {
        let (kind, key) = world.resolve(&v.name);
        if kind == "project"
            && !key.is_empty()
            && world.host_of(&key) == host
            && key != v.name
            && derived_of(&v.name, &key)
        {
            v.blueprint = Some(key);
        }
    }
    // adı projeden türemeyen ama `owned`da kayıtlı oturum projesinindir
    let registered = world.registered_project(&v.name, v.blueprint.as_deref());
    if !registered.is_empty() {
        v.blueprint = Some(registered);
    }
    v
}

/// py `_remote_views`in satır seçimi: taze host'ların satırları (`host` normalleştirilir) `select_rows` ile seçilir.
pub fn remote_selected(rows: &[Doc], world: &World, fresh: &BTreeSet<String>) -> Vec<Doc> {
    let remote: Vec<Doc> = rows
        .iter()
        .filter_map(|r| {
            let h = normalize_host(r.get("host").unwrap_or(&Value::Null));
            (!h.is_empty() && fresh.contains(&h)).then(|| {
                let mut d = r.clone();
                d.insert("host".into(), Value::String(h));
                d
            })
        })
        .collect();
    select_rows(&remote, world, fresh)
}

/// py: `_remote_views` (zenginleştirmesiz): taze host'ların satırları `select_rows` ile seçilip görünüme çevrilir.
/// Zenginleştirme (`session_facts`: son asistan/başlangıç/alt ajan) için bkz. `remote_facts::remote_views_enriched`.
pub fn remote_views(
    rows: &[Doc],
    world: &World,
    fresh: &BTreeSet<String>,
    now: f64,
) -> Vec<SessionView> {
    remote_selected(rows, world, fresh)
        .iter()
        .map(|r| {
            remote_view(
                r,
                r.get("host").and_then(Value::as_str).unwrap_or(""),
                now,
                world,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn d(v: Value) -> Doc {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn availability_and_views() {
        let mut w = World::default();
        w.hosts.insert("rp".into(), "node_b".into());
        w.hosts.insert("rq".into(), "acme".into());
        w.owners.insert("rp".into(), "default".into());
        w.owners.insert("rq".into(), "default".into());
        let hosts = vec![
            d(json!({"name":"node_b","ok":true})),
            d(json!({"name":"acme","ok":false})),
        ];
        let wanted: BTreeSet<String> = ["node_b".to_string(), "acme".to_string()].into();
        let fresh = fresh_hosts(&hosts, &wanted);
        assert_eq!(fresh, ["node_b".to_string()].into());
        let cfg = Config {
            mode: "observe".into(),
            ..Config::default()
        };
        let w2 = with_availability(w.clone(), &cfg, &fresh);
        assert_eq!(w2.unavailable, ["rq".to_string()].into());
        let rows = vec![
            d(
                json!({"name":"rp","host":"node_b","running":true,"context":{"tokens":900},"cache":{"age":5.0},"history_size":10}),
            ),
            d(json!({"name":"rq","host":"acme","running":true})),
        ];
        let v = remote_views(&rows, &w, &fresh, 100.0);
        assert_eq!(v.len(), 1);
        assert_eq!(
            (v[0].name.as_str(), v[0].host.as_str(), v[0].context_tokens),
            ("rp", "node_b", Some(900))
        );
        assert_eq!(v[0].last_activity, 95.0);
        assert!(v[0].subagent_unknown);
    }

    /// py: test_steward_remote_session_resolve.TestDirective.test_registered_session_with_another_name_counts_as_running,
    /// test_steward_remote_session_resolve.TestDirective.test_unregistered_foreign_name_is_still_ignored
    #[test]
    fn registered_remote_session_with_another_name_counts_as_running() {
        let other = "ancient-script-fd20261118";
        let mut w = World::default();
        w.hosts.insert("oiso".into(), "node_b".into());
        w.owners.insert("oiso".into(), "default".into());
        let fresh: BTreeSet<String> = ["node_b".to_string()].into();
        let plain = d(json!({"name": other, "host": "node_b", "running": true}));
        let inst = d(
            json!({"name": other, "host": "node_b", "running": true, "instance": true, "blueprint": "ancient-script-fd"}),
        );
        // kayıtsız yabancı ad yok sayılır
        assert!(remote_views(std::slice::from_ref(&plain), &w, &fresh, 100.0).is_empty());
        w.owned.insert("oiso".into(), other.into());
        for row in [plain, inst] {
            let v = remote_views(&[row], &w, &fresh, 100.0);
            let got: Vec<(&str, &str)> = v.iter().map(|v| (v.name.as_str(), v.project())).collect();
            assert_eq!(got, [(other, "oiso")]);
        }
    }
}
