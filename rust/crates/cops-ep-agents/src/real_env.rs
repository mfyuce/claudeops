//! [`AgentsEnv`]in GERÇEK uygulaması: `cops-providers` okuyucuları (ajan defteri, ucli durum/geçmiş dosyaları, `--usage-log`
//! toplamı, bekleyen soru, model kaynakları). Hiçbir şey yazmaz. Panel süreci bir [`SpawnRuntime`] kurup
//! [`RealAgentsEnv::from_runtime`] ile bağlar; oturum adı listesi (`ops.sessions()`) çağıranın taramasından gelir.
//!
//! Düşük düzey [`RealAgentsEnv::new`] ağ/ikili gerektirenleri (canlı model listesi, `startable` denetimi) sahte-güvenli
//! varsayılanlarla bırakır; testler `with_*` ile verir, gerçek bağ `from_runtime`dır.

use crate::ask::{self, Question};
use crate::AgentsEnv;
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::pyjson::Py;
use cops_providers::real::agents::AgentRegistry;
use cops_providers::real::pathexec;
use cops_providers::real::runtime::SpawnRuntime;
use cops_providers::settings::Settings;
use cops_providers::{ucli, ChatTurn, Live, LiveProbe, Paths};
use cops_state::Json;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// `ops.sessions()` adları (keşif hatasında boş küme: Python `_running`).
pub type NamesFn = Box<dyn Fn() -> HashSet<String> + Send + Sync>;
type SettingsFn = Box<dyn Fn() -> Settings + Send + Sync>;
type LiveModelsFn = Box<dyn Fn(&Settings) -> Vec<String> + Send + Sync>;
type StartBlockFn = Box<dyn Fn(&Settings, &str, &str) -> Vec<(String, Json)> + Send + Sync>;

pub struct RealAgentsEnv {
    paths: Paths,
    registry: AgentRegistry,
    probe: Arc<dyn LiveProbe + Send + Sync>,
    settings: SettingsFn,
    sessions: NamesFn,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    live_models: LiveModelsFn,
    start_block: StartBlockFn,
}

/// `settings.json` dosyasından ayar (yok/bozuk = varsayılanlar; her çağrıda yeniden okunur).
fn file_settings(paths: &Paths) -> SettingsFn {
    let path = paths.settings_json();
    Box::new(move || Settings::from_json(&std::fs::read_to_string(&path).unwrap_or_default()))
}

fn wall_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn to_json(v: &Value) -> Json {
    match v {
        Value::Bool(b) => Json::Bool(*b),
        Value::String(s) => Json::from(s.clone()),
        other => Json::parse(&other.to_string()).unwrap_or(Json::Null),
    }
}

impl RealAgentsEnv {
    /// Düşük düzey kurucu: ayar `settings.json`dan, saat `time.time()`; canlı model listesi yalnız sabit yedek
    /// ([`ucli::FALLBACK_MODEL`]) ve `startable` denetimi YOK (bkz. `with_live_models`/`with_start_block`).
    pub fn new(
        paths: Paths,
        probe: Arc<dyn LiveProbe + Send + Sync>,
        sessions: NamesFn,
    ) -> RealAgentsEnv {
        RealAgentsEnv {
            registry: AgentRegistry::new(&paths),
            settings: file_settings(&paths),
            paths,
            probe,
            sessions,
            clock: Box::new(wall_now),
            live_models: Box::new(|_| vec![ucli::FALLBACK_MODEL.to_string()]),
            start_block: Box::new(|_, _, _| Vec::new()),
        }
    }

    /// Gerçek bağ: model kaynağı (TTL'li canlı Evren listesi) ve `startable` denetimi (`--help` önbellekli ikili
    /// yoklaması) `runtime`dan; ajan defteri reddi günlüğü `runtime.diag`a.
    pub fn from_runtime(runtime: Arc<SpawnRuntime>, sessions: NamesFn) -> RealAgentsEnv {
        let paths = runtime.paths().clone();
        let probe: Arc<dyn LiveProbe + Send + Sync> = Arc::new(runtime.probe());
        let (rt_models, rt_block) = (runtime.clone(), runtime.clone());
        let mut env = RealAgentsEnv::new(paths, probe, sessions);
        env.registry = env.registry.with_diag(Arc::new(runtime.diag.clone()));
        env.live_models = Box::new(move |s| rt_models.models.ucli_live(s).choices());
        env.start_block = Box::new(move |s, service, model| {
            rt_block
                .catalog_start_block(s, service, model)
                .iter()
                .map(|(k, v)| (k.clone(), to_json(v)))
                .collect()
        });
        env
    }

    /// Defter saat/rastgelelik kaynağı (yazma uçlarının `stopped_at`/`created` damgası; testte sabit).
    pub fn with_sources(mut self, sources: cops_providers::real::agents::Sources) -> RealAgentsEnv {
        self.registry = self.registry.with_sources(sources);
        self
    }

    pub fn with_settings(
        mut self,
        f: impl Fn() -> Settings + Send + Sync + 'static,
    ) -> RealAgentsEnv {
        self.settings = Box::new(f);
        self
    }

    pub fn with_clock(mut self, f: impl Fn() -> f64 + Send + Sync + 'static) -> RealAgentsEnv {
        self.clock = Box::new(f);
        self
    }

    pub fn with_live_models(
        mut self,
        f: impl Fn(&Settings) -> Vec<String> + Send + Sync + 'static,
    ) -> RealAgentsEnv {
        self.live_models = Box::new(f);
        self
    }

    pub fn with_start_block(
        mut self,
        f: impl Fn(&Settings, &str, &str) -> Vec<(String, Json)> + Send + Sync + 'static,
    ) -> RealAgentsEnv {
        self.start_block = Box::new(f);
        self
    }

    fn live<'a>(&'a self, settings: &'a Settings) -> Live<'a> {
        Live {
            settings,
            paths: &self.paths,
            probe: &*self.probe,
            clock: Clock {
                now: (self.clock)(),
                zone: Zone::Local,
            },
        }
    }
}

impl AgentsEnv for RealAgentsEnv {
    fn settings(&self) -> Settings {
        (self.settings)()
    }

    fn registry(&self) -> &AgentRegistry {
        &self.registry
    }

    fn running(&self) -> HashSet<String> {
        (self.sessions)()
    }

    fn now(&self) -> f64 {
        (self.clock)()
    }

    fn status_file(&self, cwd: &str, name: &str) -> Option<Py> {
        let s = self.settings();
        self.live(&s).read_status_file(cwd, name)
    }

    fn history(&self, cwd: &str, name: &str) -> Vec<ChatTurn> {
        let s = self.settings();
        self.live(&s)
            .read_chat_history(cwd, name)
            .unwrap_or_default()
    }

    fn usage_log(&self, name: &str) -> String {
        let cwd = std::env::current_dir()
            .map_or_else(|_| "/".into(), |p| p.to_string_lossy().into_owned());
        let dir = self
            .paths
            .usage_write_dir(&self.paths.ucli_usage_dir(), &|p| {
                pathexec::realpath(p, &cwd)
            });
        ucli::usage_log_path(&dir, name)
    }

    fn pending_question(&self, name: &str) -> Option<Question> {
        ask::pending(&self.paths.ucli_ask_root(), name)
    }

    fn live_models(&self) -> Vec<String> {
        (self.live_models)(&self.settings())
    }

    fn start_block(&self, settings: &Settings, service: &str, model: &str) -> Vec<(String, Json)> {
        (self.start_block)(settings, service, model)
    }
}
