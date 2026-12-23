//! C8d dilim 26: oturuma dokunan eylemlerin TEK kapısı `_target` (kimlik/servis/beyin/proje denetimi), uzak kapıları `_remote_denied`
//! (bilinmeyen host, host uyuşmazlığı, `remote_actions`, host tazeliği) ve `_locate` (oturum adı -> host). Ağ YOK: host kaydı ve
//! tazelik anlık görüntüsü ([`GateEnv`]) çağıranca verilir. Anahtar KAPALI.
use cops_steward_core::identity::{normalize_host, valid_name};
use cops_steward_core::types::{Config, Project, World};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

/// py `REMOTE_DENIED_DEDUP_SECONDS`.
pub const REMOTE_DENIED_DEDUP_SECONDS: f64 = 3600.0;
/// py `_FOREIGN`.
const FOREIGN: &[&str] = &[
    "other",
    "conflict",
    "service",
    "brain_other",
    "brain_own",
    "manual",
];

/// Kapıların girdisi (tick anlık görüntüsü).
pub struct GateEnv<'a> {
    pub sid: &'a str,
    /// bu kimliğin ayarı (`remote_actions`, `brain_name`)
    pub cfg: &'a Config,
    /// bu kimliğin ayarı: `reviewer` rolü yalnız `sid != default` için denetlenir (`steward_config(sid).role`)
    pub role: &'a str,
    pub world: &'a World,
    pub projects: &'a IndexMap<String, Project>,
    /// `hosts.json`ta kayıtlı host adları
    pub known_hosts: &'a HashSet<String>,
    /// motor/beyin için taze host'lar (`rt.fresh`: taze VE geri çekilmede değil)
    pub fresh_auto: &'a HashSet<String>,
    /// insan için taze host'lar (`_host_fresh(_remote.status(host))`; geri çekilme sayılmaz)
    pub fresh_human: &'a HashSet<String>,
    /// instance kaydının blueprint'i (`inst_mod.get_instance(name)["blueprint"]`)
    pub blueprint_of: &'a dyn Fn(&str) -> Option<String>,
    pub now: f64,
}

/// Red: sonuç + (varsa) yazılacak olay (`olay adı`, alanlar).
#[derive(Debug, Clone, PartialEq)]
pub struct Denied {
    pub result: Value,
    pub event: Option<(String, Vec<(String, Value)>)>,
}

/// py `_locate(name, projects, world)[0]`: oturum/proje adı -> host ("" = yerel).
pub fn locate(name: &str, projects: &IndexMap<String, Project>, world: &World) -> String {
    let (kind, key) = world.resolve(name);
    if kind != "project" {
        return String::new();
    }
    let h = world.host_of(&key);
    if !h.is_empty() {
        return h.to_string();
    }
    projects
        .get(&key)
        .map(|p| p.host.clone())
        .unwrap_or_default()
}

/// py `_project_for_session(name, projects, world)` (world verilmiş kol): kimliğin projesi mi.
pub fn project_for_session<'a>(env: &'a GateEnv<'_>, name: &str) -> Option<&'a Project> {
    let (kind, key) = env.world.resolve(name);
    if kind == "project" && !env.world.host_of(&key).is_empty() {
        let p = env.projects.get(&key)?;
        return if FOREIGN.contains(&env.world.name_class(name)) {
            None
        } else {
            Some(p)
        };
    }
    let rec_bp = (env.blueprint_of)(name);
    let p: Option<&Project> = if let Some(p) = env.projects.get(name) {
        Some(p)
    } else if let Some(p) = rec_bp.as_deref().and_then(|b| env.projects.get(b)) {
        Some(p)
    } else {
        let key =
            cops_steward_core::identity::project_key(name, env.projects.keys().map(String::as_str));
        if key.is_empty() {
            // adı projeden türemeyen ama `owned`da kayıtlı oturum
            env.projects.get(&env.world.registered_project(name, None))
        } else {
            env.projects.get(key)
        }
    };
    let p = p?;
    let cls = env.world.session_class(name, rec_bp.as_deref());
    if cls == "manual" && name == p.name {
        return Some(p);
    }
    if FOREIGN.contains(&cls) {
        None
    } else {
        Some(p)
    }
}

type DeniedKey = (String, String, String, String);

fn denied_logged() -> &'static Mutex<HashMap<DeniedKey, f64>> {
    static M: OnceLock<Mutex<HashMap<DeniedKey, f64>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// py `_log_remote_denied` kararı: bu (kimlik, aktör, ad, sebep) için olay yazılacak mı (saatte bir).
pub fn dedup_ok(sid: &str, actor: &str, name: &str, code: &str, now: f64) -> bool {
    let key = (
        sid.to_string(),
        actor.to_string(),
        name.to_string(),
        code.to_string(),
    );
    let mut m = denied_logged().lock().unwrap_or_else(|e| e.into_inner());
    if now - m.get(&key).copied().unwrap_or(0.0) < REMOTE_DENIED_DEDUP_SECONDS {
        return false;
    }
    m.insert(key, now);
    true
}

fn actor_or_human(actor: &str) -> &str {
    if actor.is_empty() {
        "human"
    } else {
        actor
    }
}

/// py `_remote_denied`: `None` = izinli.
pub fn remote_denied(
    env: &GateEnv<'_>,
    name: &str,
    actor: &str,
    kind: &str,
    want: &str,
    proj_host: &str,
) -> Option<Denied> {
    let host = if want.is_empty() { proj_host } else { want };
    let human = actor_or_human(actor) == "human";
    let (code, err) = if !want.is_empty() && !env.known_hosts.contains(want) {
        (
            "unknown_host",
            format!("target denied: unknown host '{want}' (not in hosts.json)"),
        )
    } else if want != proj_host {
        (
            "host_mismatch",
            format!(
                "target denied: '{name}' belongs to a project on '{}', not '{}'",
                if proj_host.is_empty() {
                    "local"
                } else {
                    proj_host
                },
                if want.is_empty() { "local" } else { want }
            ),
        )
    } else if !env.cfg.remote_actions {
        (
            "remote_disabled",
            "target denied: remote actions are disabled (steward.remote_actions is off)"
                .to_string(),
        )
    } else if !(if human {
        env.fresh_human
    } else {
        env.fresh_auto
    })
    .contains(host)
    {
        (
            "host_down",
            format!("target denied: host '{host}' is unreachable or stale right now"),
        )
    } else {
        return None;
    };
    let event = dedup_ok(env.sid, actor_or_human(actor), name, code, env.now).then(|| {
        (
            "target_denied".to_string(),
            vec![
                ("actor".into(), json!(actor_or_human(actor))),
                ("kind".into(), json!(kind)),
                ("name".into(), json!(name)),
                ("host".into(), json!(host)),
                ("code".into(), json!(code)),
            ],
        )
    });
    Some(Denied {
        result: json!({"ok": false, "error": err, "code": code, "host": host}),
        event,
    })
}

/// py `_target(name, actor, projects, kind, sid, world, host, rt)`: `None` = izinli.
pub fn target(
    env: &GateEnv<'_>,
    name: &str,
    actor: &str,
    kind: &str,
    host: Option<&str>,
) -> Option<Denied> {
    let who = actor_or_human(actor);
    let ev = |extra: Vec<(&str, Value)>| {
        let mut f: Vec<(String, Value)> = vec![
            ("actor".into(), json!(who)),
            ("kind".into(), json!(kind)),
            ("name".into(), json!(name)),
        ];
        f.extend(extra.into_iter().map(|(k, v)| (k.to_string(), v)));
        Some(("target_denied".to_string(), f))
    };
    if env.sid != "default" && env.role == "reviewer" {
        return Some(Denied {
            result: json!({"ok": false, "error": "target denied: reviewer stewards never act on sessions", "code": "reviewer"}),
            event: ev(vec![("code", json!("reviewer"))]),
        });
    }
    for (s, rec) in &env.world.services {
        let exact = rec.get("match").and_then(Value::as_str) == Some("exact");
        if name == s || (!exact && name.starts_with(s.as_str())) {
            return Some(Denied {
                result: json!({"ok": false, "error": "target denied: passive shared service session"}),
                event: ev(vec![("service", json!(s))]),
            });
        }
    }
    let proj_host = if valid_name(name) {
        locate(name, env.projects, env.world)
    } else {
        String::new()
    };
    let want = match host {
        None | Some("") => proj_host.clone(),
        Some(h) => normalize_host(&Value::from(h)),
    };
    let remote = || {
        if !want.is_empty() || !proj_host.is_empty() {
            remote_denied(env, name, actor, kind, &want, &proj_host)
        } else {
            None
        }
    };
    if actor != "brain" && actor != "engine" && env.sid == "default" {
        return remote();
    }
    if name == env.cfg.brain_name {
        return remote();
    }
    if valid_name(name) && project_for_session(env, name).is_some() {
        return remote();
    }
    Some(Denied {
        result: json!({"ok": false, "error": "target denied: not the brain session or a registered steward project"}),
        event: ev(vec![]),
    })
}

/// [`target`] + py `_manual_namesake` (L2): beyin/motor hedefi PROJE ADI ise ve o adla çalışan yerel oturum sahibin elle açtığıysa
/// (kayıttaki ad değil) red; aksi hâlde `live_sessions` tam adla onu döndürüp yönergeyi/devri/durdurmayı ona götürürdü. `owned`:
/// ŞİMDİKİ `state.owned` (tick içinde değişebilir; `None` = `env.world`deki). `running`: `_running(name)` (yalnız gerekince sorulur).
pub fn target_live(
    env: &GateEnv<'_>,
    name: &str,
    actor: &str,
    kind: &str,
    host: Option<&str>,
    owned: Option<IndexMap<String, String>>,
    running: &mut dyn FnMut(&str) -> bool,
) -> Option<Denied> {
    let denied = target(env, name, actor, kind, host);
    // `target` izin verdiyse istenen host projenin host'udur: yerel hedef = projenin host'u boş
    if denied.is_some()
        || !matches!(actor, "brain" | "engine")
        || name == env.cfg.brain_name
        || !locate(name, env.projects, env.world).is_empty()
    {
        return denied;
    }
    let mut world = env.world.clone();
    if let Some(o) = owned.filter(|_| !world.owned.is_empty()) {
        world.owned = o;
    }
    if world.session_class(name, (env.blueprint_of)(name).as_deref()) != "manual" || !running(name)
    {
        return None;
    }
    let event = dedup_ok(env.sid, actor, name, "manual_session_running", env.now).then(|| {
        (
            "manual_hold".to_string(),
            vec![
                ("actor".into(), json!(actor)),
                ("kind".into(), json!(kind)),
                ("name".into(), json!(name)),
                ("host".into(), json!("")),
                ("code".into(), json!("manual_session_running")),
                ("sessions".into(), json!([name])),
            ],
        )
    });
    Some(Denied {
        result: json!({"ok": false, "code": "manual_session_running", "sessions": [name],
            "error": format!("'{name}': the owner's own session is running under the project name; steward does not touch it")}),
        event,
    })
}

/// [`GateEnv`]in sahipli hâli (`RealEffects` tick boyunca tutar). `fresh_*`: tick başı anlık görüntü.
pub struct GateOwned {
    pub sid: String,
    pub cfg: Config,
    pub role: String,
    pub world: World,
    pub known_hosts: HashSet<String>,
    pub fresh_auto: HashSet<String>,
    pub fresh_human: HashSet<String>,
    /// oturum adı -> blueprint (`instances.json`)
    pub blueprints: HashMap<String, String>,
}

impl GateOwned {
    /// `projects`: kimliğin proje kayıtları; `now`: kapı saati.
    pub fn with_env<R>(
        &self,
        projects: &IndexMap<String, Project>,
        now: f64,
        f: impl FnOnce(&GateEnv<'_>) -> R,
    ) -> R {
        let bp = |n: &str| self.blueprints.get(n).cloned();
        f(&GateEnv {
            sid: &self.sid,
            cfg: &self.cfg,
            role: &self.role,
            world: &self.world,
            projects,
            known_hosts: &self.known_hosts,
            fresh_auto: &self.fresh_auto,
            fresh_human: &self.fresh_human,
            blueprint_of: &bp,
            now,
        })
    }
}
