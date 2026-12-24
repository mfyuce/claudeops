//! B15 bağı: [`crate::directive_in::DirPorts`] GERÇEK uygulamasının `human_stop_with_ho`/`http_stop` yolu için gereken alt kümesi ve
//! motor çağrısı ortamı ([`with_engine_ctx`] = kimlik için taze `DirCtx`: kapı anlık görüntüsü + `DocEnv` + saat).
//! Gerçek olanlar: `live_sessions` ([`RealDirectivePorts`]), `session_waiting`/`act_stop`/`act_handover` ([`RealSessOps`] =
//! `SessionSvc` kill kuralı yolu; yeni kill kodu YOK), `name_host` (`gate::locate`), `remote_io` (enjekte). Kalan 18 yöntem
//! (`ask`, `give_directive`, `dialog_*`, `remote_*` ...) bu yoldan ULAŞILMAZ (`http_stop` yerel kolu + `actor=human`): çağrılırsa
//! KAPALI YÖNDE sonuç verir (hata belgesi/`Err`/boş), asla sessizce başarılı saymaz. Anahtar KAPALI, canlıya dokunmaz.
use crate::apply::DirectiveReq;
use crate::directive_in::{DirCtx, DirPorts};
use crate::gate::{locate, GateOwned};
use crate::localsess::LocalSess;
use crate::reader::Reader;
use crate::realfx::{DirectivePorts, SessOps};
use crate::realports_sess::{RealDirectivePorts, RealSessOps};
use crate::remotesess::RemoteIo;
use crate::tododoc::DocEnv;
use cops_steward_core::types::{Config, Project, World};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::Path;

type Snap = (
    Config,
    IndexMap<String, Project>,
    World,
    serde_json::Map<String, Value>,
);

fn unbound(what: &str) -> Value {
    json!({"ok": false, "code": "dirport_unbound", "error": format!("{what}: bu kapı Rust gerçek portunda bağlı değil (human_stop yolu kullanmaz)")})
}

pub struct RealDirPorts {
    sess: RealSessOps,
    dir: RealDirectivePorts,
    projects: IndexMap<String, Project>,
    world: World,
    remote: Box<dyn RemoteIo + Send>,
}

impl RealDirPorts {
    pub fn new(
        sess: RealSessOps,
        dir: RealDirectivePorts,
        projects: IndexMap<String, Project>,
        world: World,
        remote: Box<dyn RemoteIo + Send>,
    ) -> Self {
        RealDirPorts {
            sess,
            dir,
            projects,
            world,
            remote,
        }
    }
}

impl DirPorts for RealDirPorts {
    fn status_payload(&mut self) -> Value {
        json!({})
    }
    fn live_sessions(&mut self, name: &str) -> Result<Vec<LocalSess>, String> {
        Ok(self.dir.live_sessions(name))
    }
    fn subagent_active(&mut self, _s: &LocalSess) -> Result<bool, String> {
        Err("subagent_active bağlı değil".into())
    }
    fn long_bg_shells(&mut self, _live: &[LocalSess]) -> Vec<(String, String, f64)> {
        vec![]
    }
    fn running_exists(&mut self, name: &str) -> bool {
        SessOps::running(&mut self.sess, name).is_some()
    }
    fn instance_exists(&mut self, _name: &str) -> bool {
        false
    }
    fn fleet_has(&mut self, _name: &str) -> bool {
        false
    }
    fn name_host(&mut self, name: &str) -> String {
        locate(name, &self.projects, &self.world)
    }
    fn quota_blocks(&mut self, _name: &str) -> bool {
        // kapalı yön: kota kapısı bağlı değilse engelle (bu yol çağırmaz)
        true
    }
    fn ask(&mut self, _data: &Value) -> Result<Value, String> {
        Err("ask bağlı değil".into())
    }
    fn give_directive(
        &mut self,
        _p: &Project,
        _r: &DirectiveReq,
        _m: &str,
        _e: &str,
    ) -> Result<Value, String> {
        Err("give_directive bağlı değil".into())
    }
    fn recent_dry(&mut self, _entry: Value) {}
    fn notify(&mut self, _text: &str) -> bool {
        false
    }
    fn hex(&mut self, n: usize) -> String {
        "0".repeat(n * 2)
    }
    fn start_queued(&mut self, _did: &str, _data: &Value) {}
    fn remote_io(&mut self) -> &mut dyn RemoteIo {
        &mut *self.remote
    }
    fn dialog_stuck(&mut self, _name: &str) -> Option<(String, String)> {
        None
    }
    fn dialog_still_open(&mut self, _name: &str) -> bool {
        true
    }
    fn dialog_reason(&mut self, _s: &LocalSess) -> String {
        String::new()
    }
    fn remote_question_open(&mut self, _host: &str, _name: &str, _actor: &str) -> Option<String> {
        None
    }
    fn remote_waiting(
        &mut self,
        _host: &str,
        _name: &str,
        _actor: &str,
    ) -> Option<(String, String)> {
        None
    }
    fn session_waiting(&mut self, s: &LocalSess) -> String {
        SessOps::session_waiting(&mut self.sess, s)
    }
    fn act_stop(&mut self, name: &str) -> Value {
        self.sess.act_stop(name, false)
    }
    fn act_handover(&mut self, name: &str, extra: &str) -> Value {
        self.sess.act_handover(name, extra)
    }
    fn remote_stop(&mut self, _name: &str, _host: &str, _actor: &str) -> Value {
        unbound("remote_stop")
    }
    fn remote_stop_and_wait(&mut self, _name: &str, _host: &str, _actor: &str) -> Option<Value> {
        Some(unbound("remote_stop_and_wait"))
    }
    fn remote_handover(&mut self, _name: &str, _host: &str, _actor: &str) -> Value {
        unbound("remote_handover")
    }
}

/// `default` kimliği için taze `DirCtx` kurar ve `f`yi TAM BİR KEZ çağırır. Kapı anlık görüntüsü okunamazsa (ayar/proje belgesi
/// bozuk) `enabled=false` kapılı bir bağlam verilir: `human_stop_with_ho` Python gibi `None` döner (çağıran düz durdurmaya düşer).
#[allow(clippy::too_many_arguments)]
pub fn with_engine_ctx(
    dir: &Path,
    sid: &str,
    now: f64,
    known_hosts: HashSet<String>,
    blueprints: std::collections::HashMap<String, String>,
    ports: impl FnOnce(IndexMap<String, Project>, World) -> RealDirPorts,
    f: &mut dyn FnMut(&DirCtx<'_>, &mut dyn DirPorts),
) {
    let reader = Reader::new(dir);
    let snap = (|| -> Result<Snap, String> {
        let settings = reader.settings()?;
        let mut cfg = reader.config(&settings, sid)?;
        if cfg.brain_name.is_empty() {
            cfg.brain_name = "degnekci".into();
        }
        let projects = reader.projects(sid)?;
        let index = reader.ownership_index(&settings)?;
        let state = reader.state(sid)?;
        let world = reader.world(sid, &cfg, &index, &state, None);
        let owned = state
            .get("owned")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        Ok((cfg, projects, world, owned))
    })();
    let (cfg, projects, world, owned) = snap.unwrap_or_else(|_| {
        let off = Config {
            enabled: false,
            ..Config::default()
        };
        (
            off,
            IndexMap::new(),
            World::default(),
            serde_json::Map::new(),
        )
    });
    let remote_actions = cfg.remote_actions;
    let gate = GateOwned {
        sid: sid.to_string(),
        cfg,
        role: "steward".into(),
        world: world.clone(),
        known_hosts: known_hosts.clone(),
        fresh_auto: HashSet::new(),
        fresh_human: HashSet::new(),
        blueprints,
    };
    let env = DocEnv {
        world: &world,
        remote_actions,
        known_hosts: &known_hosts,
        owned: &owned,
    };
    let cwd_of = |_: &str| String::new();
    let ctx = DirCtx {
        dir,
        sid,
        now,
        gate: &gate,
        env: &env,
        cwd_of: &cwd_of,
    };
    let mut p = ports(projects, world.clone());
    f(&ctx, &mut p);
}
