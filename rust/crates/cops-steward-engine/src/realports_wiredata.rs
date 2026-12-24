//! B2/B15 bağı: [`crate::realports_wire::WireData`] GERÇEK uygulaması (motor durumu OKUMALARI; yazma yalnız `log`). Her çağrı taze
//! okur (Python gibi: `sw.load_projects`, `inst_mod.view_instances`, `_world`), önbellek yok. Python karşılıkları:
//! `_project_for_session` (`gate::project_for_session` + kimlik anlık görüntüsü), `inst_mod.get_instance(..)["blueprint"]`,
//! `_cwd_resolver()` (`callers::CwdResolver`), `_project_cli`, `_last_launch`, `resolve_resume_id`, `steward_config`,
//! `_main_default_model`. Anahtar KAPALI, canlıya dokunmaz.
use crate::callers::CwdResolver;
use crate::gate::{project_for_session, GateOwned};
use crate::live::LiveFacts;
use crate::localsess::LocalSess;
use crate::reader::Reader;
use crate::realports_wire::WireData;
use crate::storewrite::StoreWriter;
use cops_providers::resume::{ids_held_by_others, LiveSession};
use cops_providers::{Cli, Providers};
use cops_session_svc::SessionSvc;
use cops_state::instances::Instances;
use cops_state::roster::{Roster, DEFAULT_CLI, PROVIDERS};
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_core::consts_gen::GENERIC_MODEL;
use cops_steward_core::types::{Config, Project};
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

type Doc = Map<String, Value>;

fn wall() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

pub struct RealWireData {
    svc: Arc<SessionSvc>,
    dir: PathBuf,
    sid: String,
    live: LiveFacts,
    scan: cops_procscan::Config,
}

impl RealWireData {
    /// `dir` = claudeops durum dizini; `sid` = motor kimliği (`default`).
    pub fn new(
        svc: Arc<SessionSvc>,
        scan: cops_procscan::Config,
        home: &str,
        dir: PathBuf,
        sid: &str,
    ) -> Self {
        let live = LiveFacts::new(scan.clone(), home, &dir.to_string_lossy(), svc.tmux.clone());
        RealWireData {
            svc,
            dir,
            sid: sid.to_string(),
            live,
            scan,
        }
    }

    fn docs(&self) -> StateDocs {
        StateDocs::new(StateDir::at(&self.dir))
    }

    fn cfg(&self) -> Option<Config> {
        let r = Reader::new(&self.dir);
        let s = r.settings().ok()?;
        let mut c = r.config(&s, &self.sid).ok()?;
        if c.brain_name.is_empty() {
            c.brain_name = "degnekci".into();
        }
        Some(c)
    }

    fn instances(&self) -> cops_state::Map {
        Instances::new(&self.docs()).load()
    }

    /// Kimliğin kapı anlık görüntüsü (`_project_for_session(name, projects, _world(sid))` girdisi).
    pub(crate) fn gate_snapshot(&self) -> Option<(GateOwned, IndexMap<String, Project>)> {
        let r = Reader::new(&self.dir);
        let s = r.settings().ok()?;
        let mut cfg = r.config(&s, &self.sid).ok()?;
        if cfg.brain_name.is_empty() {
            cfg.brain_name = "degnekci".into();
        }
        let projects = r.projects(&self.sid).ok()?;
        let index = r.ownership_index(&s).ok()?;
        let state = r.state(&self.sid).ok()?;
        let world = r.world(&self.sid, &cfg, &index, &state, None);
        let blueprints: HashMap<String, String> = self
            .instances()
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.get("blueprint")?.as_str()?.to_string())))
            .collect();
        Some((
            GateOwned {
                sid: self.sid.clone(),
                cfg,
                role: "steward".into(),
                world,
                known_hosts: HashSet::new(),
                fresh_auto: HashSet::new(),
                fresh_human: HashSet::new(),
                blueprints,
            },
            projects,
        ))
    }
}

fn to_doc(j: &Json) -> Option<Doc> {
    match serde_json::from_str::<Value>(&j.to_compact()).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

impl WireData for RealWireData {
    fn project_of(&self, name: &str) -> Option<String> {
        let (g, projects) = self.gate_snapshot()?;
        g.with_env(&projects, wall(), |env| {
            project_for_session(env, name).map(|p| p.name.clone())
        })
    }

    fn blueprint_of(&self, name: &str) -> Option<String> {
        self.instances()
            .get(name)?
            .get("blueprint")?
            .as_str()
            .map(str::to_string)
    }

    fn cwd_of(&self, name: &str) -> String {
        CwdResolver::snapshot(&self.dir)
            .map(|c| c.resolve(name))
            .unwrap_or_default()
    }

    fn project_cli(&self, name: &str) -> String {
        let docs = self.docs();
        if let Ok(fleet) = Roster::new(&docs).fleet_status() {
            if let Some(p) = fleet.get(name) {
                if PROVIDERS.contains(&p.cli.as_str()) {
                    return p.cli.clone();
                }
            }
        }
        if let Some(cli) = self
            .instances()
            .get(name)
            .and_then(|r| r.get("cli"))
            .and_then(Json::as_str)
        {
            if PROVIDERS.contains(&cli) {
                return cli.to_string();
            }
        }
        DEFAULT_CLI.to_string()
    }

    fn last_launch(&self, name: &str) -> Option<Doc> {
        let recs = self.instances();
        let forgotten = |r: &Json| r.get("forgotten").is_some_and(Json::truthy);
        let own = recs
            .get(name)
            .filter(|r| r.as_object().is_some() && !forgotten(r));
        let num = |r: &Json, k: &str| r.get(k).and_then(Json::as_f64).unwrap_or(0.0);
        let rec = match own {
            Some(r) => Some(r),
            None => recs
                .values()
                .filter(|r| {
                    r.as_object().is_some()
                        && r.get("blueprint").and_then(Json::as_str) == Some(name)
                        && !forgotten(r)
                })
                .max_by(|a, b| {
                    let ka = if num(a, "last_started_at") != 0.0 {
                        num(a, "last_started_at")
                    } else {
                        num(a, "created_at")
                    };
                    let kb = if num(b, "last_started_at") != 0.0 {
                        num(b, "last_started_at")
                    } else {
                        num(b, "created_at")
                    };
                    ka.total_cmp(&kb)
                }),
        }?;
        let cli = rec.get("cli").and_then(Json::as_str)?;
        PROVIDERS.contains(&cli).then(|| to_doc(rec)).flatten()
    }

    fn resume_id(&self, cwd: &str, name: &str) -> Option<String> {
        let sessions =
            cops_procscan::find_sessions(&self.scan, cops_procscan::CpuMode::Skip).sessions;
        let live: Vec<LiveSession<'_>> = sessions
            .iter()
            .map(|s| LiveSession {
                name: &s.name,
                sid: s.sid.as_deref(),
            })
            .collect();
        let in_use = ids_held_by_others(name, Some(&live));
        self.live.with_live(wall(), |l| {
            l.resolve_resume_id(Cli::Claude, cwd, &in_use, name)
        })
    }

    fn jsonl_path(&self, cwd: &str, sid: Option<&str>) -> Option<PathBuf> {
        cops_procscan::transcript::jsonl_path_for(&self.scan, cwd, sid)
    }

    fn idle_own_sid(&self, pid: u32) -> Option<String> {
        self.live.idle_own_sid(pid, wall())
    }

    fn background_active(&self, s: &LocalSess, cwd: &str, sid: &str) -> bool {
        self.live
            .background_active(&s.name, &s.cli, cwd, Some(sid), wall())
    }

    fn manual_sessions(&self, name: &str) -> Result<Vec<String>, String> {
        let (mut g, projects) = self.gate_snapshot().ok_or("steward state unreadable")?;
        // py `_owned_project`: sahiplik kaydına BAKMADAN proje adı
        let owned = std::mem::take(&mut g.world.owned);
        let key = g.with_env(&projects, wall(), |env| {
            project_for_session(env, name).map(|p| p.name.clone())
        });
        g.world.owned = owned;
        let Some(key) = key.filter(|k| g.world.owned.contains_key(k)) else {
            return Ok(Vec::new());
        };
        let manual = |n: &str| {
            let bp = g.blueprints.get(n).map(String::as_str);
            g.world.owned_key(n, bp) == key && g.world.session_class(n, bp) == "manual"
        };
        let sessions =
            cops_procscan::find_sessions(&self.scan, cops_procscan::CpuMode::Skip).sessions;
        Ok(sessions
            .into_iter()
            .map(|s| s.name)
            .filter(|n| manual(n))
            .collect())
    }

    fn api_block_until(&self) -> Value {
        let s = Reader::new(&self.dir).settings().ok();
        s.and_then(|s| {
            s.get("anthropic_api_block_until")
                .and_then(|v| serde_json::from_str(&v.to_compact()).ok())
        })
        .unwrap_or(Value::Null)
    }

    fn project(&self, name: &str) -> Option<Project> {
        Reader::new(&self.dir)
            .projects(&self.sid)
            .ok()?
            .get(name)
            .cloned()
    }

    fn config(&self) -> Config {
        self.cfg().unwrap_or_default()
    }

    /// py `_main_default_model`: ayar listede geçerliyse o; yoksa `GENERIC_MODEL` listedeyse o; yoksa sağlayıcı tercihi. Liste yok = "".
    fn default_model(&self) -> String {
        let svc = &self.svc;
        let settings = svc.settings();
        let probe = svc.rt.probe();
        let paths = svc.rt.paths();
        let catalog = svc.rt.models.catalog(Cli::Claude, &settings, paths, &probe);
        let p = Providers {
            settings: &settings,
            catalog: &catalog,
            paths,
            probe: &probe,
        };
        let choices = p.model_choices(Cli::Claude);
        let over = settings.per_cli("default_model", "claude");
        if choices.contains(&over) {
            return over;
        }
        if choices.iter().any(|c| c == GENERIC_MODEL) {
            return GENERIC_MODEL.to_string();
        }
        p.default_model_for(Cli::Claude)
    }

    fn log(&self, kind: &str, fields: Value) {
        let f: Vec<(&str, Json)> = fields
            .as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        (
                            k.as_str(),
                            Json::parse(&v.to_string()).unwrap_or(Json::Null),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        StoreWriter::new(&self.dir, &self.sid).log(kind, f, wall());
    }

    fn now(&self) -> f64 {
        wall()
    }
}
