//! G8e bağı: [`BrainControl`]ü gerçek bileşenlerle kuran kapanış ve `SetPorts::brain_control` / `CtlPorts::brain_start` gövdeleri.
//!
//! - [`BrainWorld`] + [`brain_control_of`]: motorun `_ctx(sid).lock` defteri (`lock_of`), kimlik ayarı (`cfg_of`) ve her çağrıda TAZE bir
//!   [`RealBrainPorts`] kuran kapanış (`SpawnDeps`/`Launcher`/`BrainHooks`; `rt` süreç başına bir kez kurulur, borçlu parçalar çağrı içinde).
//! - Durdurma YALNIZ `StopFn` ile gelir; hazır kill yolu [`kill_path_stop`] (`kill.py`: tam adla pid, `kill_session_and_parent`; `pkill`/
//!   süreç ağacı YOK).
//! - [`BrainSetPorts`] / [`BrainCtlPorts`]: bir iç `SetPorts`/`CtlPorts`ı sarar, yalnız beyin yöntemlerini `BrainControl`e devreder
//!   (kalan kapılar iç uygulamada). `brain_start` 60 sn'ye kadar bloklar: uç kancaları (`ctlhook`/`sethook`) işi zaten `spawn_blocking`
//!   içinde koşturur; kancası olmayan eşzamansız çağıran için [`start_async`].
//!
//! Python'dan fark: yok (`with _ctx(sid).lock: brain_start/brain_stop(steward_config(sid))`). Anahtar KAPALI: bu yapıyı kuran canlı çağıran yok.
use crate::brainlife::{BrainCfg, BrainPorts};
use crate::mcpsteward::BrainSpec;
use crate::realports_brain::{BrainControl, BrainEnv, BrainHooks, RealBrainPorts};
use cops_ep_session::kill::{kill_scanned, scanned_time, LibcOs};
use cops_ep_session::real_env::RealEnv;
use cops_ep_steward::ctlports::{CtlPorts, JobSubmit};
use cops_ep_steward::setports::SetPorts;
use cops_procscan::{find_sessions, Config, CpuMode};
use cops_providers::hooks::Hooks as SpawnHooks;
use cops_providers::real::launch::SystemClock;
use cops_providers::real::runtime::SpawnRuntime;
use cops_providers::real::scan::ProcScan;
use cops_providers::real::tmux::CopsTmux;
use cops_providers::real::Env;
use cops_providers::spawn_exec::{Launcher, SpawnDeps, Terminal};
use cops_providers::{Live, ModelCatalog, Paths, Providers};
use cops_state::{Json, StateDocs};
use cops_tmux::Tmux;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Kimliğe bağlı, sahipli `BrainEnv` alanları (`docs`/`tmux`/`scan_cfg` dünyadan gelir).
pub struct BrainEnvOwned {
    pub brain_name: String,
    pub cfg_topic: String,
    pub workspace: PathBuf,
    pub mcp_file: PathBuf,
    pub mcp_root: PathBuf,
    pub mcp_check: bool,
    pub mcp_wait_seconds: i64,
    pub spec: BrainSpec,
    /// `None` = canlı `guard.lock`.
    pub guard_path: Option<PathBuf>,
}

pub type CfgFn = Arc<dyn Fn(&str) -> Option<BrainCfg> + Send + Sync>;
pub type EnvFn = Arc<dyn Fn(&str, &BrainCfg) -> Option<BrainEnvOwned> + Send + Sync>;
pub type HooksFn = Arc<dyn Fn(&str) -> BrainHooks<'static> + Send + Sync>;
pub type StopArc = Arc<dyn Fn(&str) -> Value + Send + Sync>;
pub type NotifyArc = Arc<dyn Fn(&str) + Send + Sync>;
pub type SleepArc = Arc<dyn Fn(f64) + Send + Sync>;
pub type LockFn = Arc<dyn Fn(&str) -> Arc<Mutex<()>> + Send + Sync>;

/// Süreç içi girdiler (`copsd` açılışta bir kez verir).
pub struct BrainWorld {
    pub rt: Arc<SpawnRuntime>,
    pub paths: Paths,
    pub env: Env,
    pub tmux: Tmux,
    pub scan_cfg: Config,
    pub docs: Arc<StateDocs>,
    /// Pencere açıcı (`NoTerminal`: pencere yok).
    pub terminal: Arc<dyn Terminal>,
    /// Motorun `_ctx(sid).lock` defteri (tick ve beyin başlat/durdur AYNI kilidi paylaşır).
    pub lock_of: LockFn,
    /// `steward_config(sid)` -> beyin alanları; `None` = Python'a devret.
    pub cfg_of: CfgFn,
    pub env_of: EnvFn,
    pub hooks_of: HooksFn,
    /// Durdurma = kill yolu ([`kill_path_stop`]).
    pub stop: StopArc,
    /// `None` = ntfy; `Some` = bildirim bu işleve (test).
    pub notifier: Option<NotifyArc>,
    /// `None` = `thread::sleep`.
    pub sleeper: Option<SleepArc>,
}

/// `kill.py` yolu: oturum TAM adla çözülür (tek eşleşme şart), sonra `kill_session_and_parent` (SIGTERM, grace, SIGKILL, tmux `kill-session`).
pub fn kill_path_stop(cfg: Config, tmux: Tmux) -> StopArc {
    Arc::new(move |n: &str| {
        let rows: Vec<_> = find_sessions(&cfg, CpuMode::Skip)
            .sessions
            .into_iter()
            .filter(|s| s.name == n)
            .collect();
        if rows.is_empty() {
            return json!({"ok": false, "error": "no_exact_match"});
        }
        if rows.len() != 1 {
            return json!({"ok": false, "error": format!("{} eşleşme", rows.len())});
        }
        let env = RealEnv::new(tmux.clone(), Some(cfg.clone()));
        let scanned = rows[0].proc_id.and_then(|id| scanned_time(id.start_time));
        let r = kill_scanned(&LibcOs, &env, rows[0].pid, 10.0, n, scanned);
        json!({"ok": true, "name": n, "result": [cops_ep_session::kill_word(r)]})
    })
}

/// `BrainControl::new`e verilen `with_ports` kapanışı: her çağrıda borçlu parçaları kurar, [`RealBrainPorts`]ı `f`ye verir.
fn with_real_ports(w: &Arc<BrainWorld>, sid: &str, f: &mut dyn FnMut(&mut dyn BrainPorts)) {
    let Some(cfg) = (w.cfg_of)(sid) else { return };
    let Some(e) = (w.env_of)(sid, &cfg) else {
        return;
    };
    let rt = &*w.rt;
    let settings = crate::realports_brainwire::provider_settings(&w.paths);
    let probe = rt.probe();
    let catalog = ModelCatalog::default();
    let providers = Providers {
        settings: &settings,
        catalog: &catalog,
        paths: &w.paths,
        probe: &probe,
    };
    let live = Live {
        settings: &settings,
        paths: &w.paths,
        probe: &probe,
        clock: rt.clock(),
    };
    let agy = rt.agy_sids();
    let scan = ProcScan::new(w.scan_cfg.clone(), &agy, &rt.diag);
    let hooks = SpawnHooks {
        repo_dir: w.paths.repo_dir.clone(),
        ..SpawnHooks::default()
    };
    let deps = SpawnDeps {
        providers: &providers,
        resume: &live,
        scan: &scan,
        hooks: &hooks,
        cost: &*rt.ledger,
    };
    let cops_tmux = Arc::new(CopsTmux::new(
        w.tmux.clone(),
        &w.paths.repo_dir,
        w.env.clone(),
    ));
    let launcher = Launcher {
        tmux: cops_tmux,
        terminal: w.terminal.clone(),
        clock: Arc::new(SystemClock),
        diag: Arc::new(rt.diag.clone()),
        parent_env: w.env.vars(),
    };
    let stop = w.stop.clone();
    let sleeper = w.sleeper.clone();
    let notifier = w.notifier.clone();
    let mut ports = RealBrainPorts {
        env: BrainEnv {
            sid: sid.to_string(),
            brain_name: e.brain_name,
            cfg_topic: e.cfg_topic,
            claudeops_dir: PathBuf::from(&w.paths.claudeops_dir),
            workspace: e.workspace,
            mcp_file: e.mcp_file,
            mcp_root: e.mcp_root,
            mcp_check: e.mcp_check,
            mcp_wait_seconds: e.mcp_wait_seconds,
            spec: e.spec,
            guard_path: e.guard_path,
            scan_cfg: w.scan_cfg.clone(),
            tmux: w.tmux.clone(),
            docs: &w.docs,
        },
        providers: &providers,
        deps: &deps,
        launcher: &launcher,
        hooks: (w.hooks_of)(sid),
        stop: Box::new(move |n| stop(n)),
        notifier: notifier.map(|n| Box::new(move |t: &str| n(t)) as Box<dyn FnMut(&str)>),
        sleeper: Box::new(move |s| match &sleeper {
            Some(f) => f(s),
            None => std::thread::sleep(std::time::Duration::from_secs_f64(s)),
        }),
    };
    f(&mut ports);
}

/// `BrainControl`: kimlik kilidi `lock_of`, ayar `cfg_of`, bağlantı [`with_real_ports`].
pub fn brain_control_of(world: BrainWorld) -> BrainControl {
    let w = Arc::new(world);
    let (l, c) = (w.lock_of.clone(), w.cfg_of.clone());
    BrainControl::new(
        Box::new(move |sid| l(sid)),
        Box::new(move |sid| c(sid)),
        Box::new(move |sid, f| with_real_ports(&w, sid, f)),
    )
}

/// `brain_start` 60 sn'ye kadar bloklar: eşzamansız çağıran için `spawn_blocking` (kancalı uçlar zaten `spawn_blocking` içindedir).
pub async fn start_async(brain: Arc<BrainControl>, sid: String) -> Option<Json> {
    tokio::task::spawn_blocking(move || brain.start(&sid))
        .await
        .ok()
        .flatten()
}

/// `SetPorts` sarmalayıcı: `brain_control` = `brain.control`, gerisi iç uygulama.
pub struct BrainSetPorts<P> {
    pub inner: P,
    pub brain: Arc<BrainControl>,
}

impl<P: SetPorts> SetPorts for BrainSetPorts<P> {
    fn brain_running(&self, n: &str) -> Option<bool> {
        self.inner.brain_running(n)
    }
    fn running_reviews(&self, sid: &str) -> Option<Vec<String>> {
        self.inner.running_reviews(sid)
    }
    fn brain_control(&self, sid: &str, start: bool) -> Option<Json> {
        self.brain.control(sid, start)
    }
    fn host_known(&self, h: &str) -> Option<bool> {
        self.inner.host_known(h)
    }
    fn remote_files_gate(&self, h: &str, sid: &str) -> Option<bool> {
        self.inner.remote_files_gate(h, sid)
    }
    fn in_remote_roster(&self, n: &str, h: &str) -> Option<bool> {
        self.inner.in_remote_roster(n, h)
    }
    fn fleet_has(&self, n: &str) -> Option<bool> {
        self.inner.fleet_has(n)
    }
    fn register_project(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        cli: &str,
        lang: &str,
    ) -> Option<Json> {
        self.inner.register_project(name, cwd, model, cli, lang)
    }
    fn git_init(&self, cwd: &str) {
        self.inner.git_init(cwd)
    }
    fn reopen_models(&self, n: &str) -> Option<bool> {
        self.inner.reopen_models(n)
    }
    fn remove_labels(&self, n: &str) -> Option<Vec<String>> {
        self.inner.remove_labels(n)
    }
}

/// `CtlPorts` sarmalayıcı: `brain_start` = `brain.start`, gerisi iç uygulama.
pub struct BrainCtlPorts<P> {
    pub inner: P,
    pub brain: Arc<BrainControl>,
}

impl<P: CtlPorts> CtlPorts for BrainCtlPorts<P> {
    fn tick_manual(&self, sid: &str) -> Option<Json> {
        self.inner.tick_manual(sid)
    }
    fn tour_forced(&self, sid: &str) -> Option<Json> {
        self.inner.tour_forced(sid)
    }
    fn brain_start(&self, sid: &str) -> Option<Json> {
        self.brain.start(sid)
    }
    fn reopen_models(&self, n: &str) -> Option<bool> {
        self.inner.reopen_models(n)
    }
    fn project_cwd(&self, n: &str) -> Option<String> {
        self.inner.project_cwd(n)
    }
    fn note_dry(&self, sid: &str, entry: &Json) {
        self.inner.note_dry(sid, entry)
    }
    fn submit_job(&self, req: &JobSubmit) -> Option<Json> {
        self.inner.submit_job(req)
    }
    fn notify_approvals(&self, sid: &str) {
        self.inner.notify_approvals(sid)
    }
}
