//! G8e canlı bağ (copsdev, 16 Ara): [`BrainWorld`]ün TÜM alanlarını gerçek durum dosyalarından dolduran kurucu [`real_brain_world`].
//!
//! - `lock_of`: tek paylaşımlı [`BrainLocks`] defteri (motor ve uçlar AYNI `Arc`ı almalı; Python `_ctx(sid).lock` karşılığı).
//! - `cfg_of`: `Reader::settings` -> `steward_config(sid)` -> [`BrainCfg::from_config`]; ayar okunamaz ya da kimlik geçersizse `None`
//!   (= Python'a devir, beyin açılmaz).
//! - `env_of`: `paths_for(durum dizini, sid)` (`workspace`, `brain_mcp_path`, kök), `mcpsteward::default_spec(sid, repo_dir)`,
//!   `brain_mcp_check`/`brain_mcp_wait_seconds`/`ntfy_topic` kimlik ayarından.
//! - `hooks_of`: `ensure_workspace` (Python `ensure_workspace`: kalıcı persona, `has_remote`, karar bölümü), `ucli_opts`
//!   (`brainopts::brain_ucli_opts` + `ProvidersBrainOpts`, gerçek `settings.json` ve `instructions_check`), `log_event` (kimliğin
//!   `log.jsonl`ı, `Reader::append_log`), `close_counts` (açık soru sayısı + `ho_pending` anahtarları).
//! - `stop`: [`kill_path_stop`]; `terminal`: çağıranın verdiği (varsayılan [`HeadlessTerminal`]: pencere yok); `notifier`: `None` = ntfy.
//!
//! [`wrap_set_ports`]/[`wrap_ctl_ports`]: gerçek iç `SetPorts`/`CtlPorts` uygulamalarını TEK paylaşılan [`BrainControl`]e bağlar
//! (`brain_control`/`brain_start` devredilir, kalanı iç uygulamada). Anahtar KAPALI: bu kurucuyu çağıran canlı yol yok.
use crate::brainopts::{brain_ucli_opts, BrainOptsCfg, ProvidersBrainOpts};
use crate::brainws::{ensure_workspace, WorkspaceIn};
use crate::mcpsteward::default_spec;
use crate::reader::Reader;
use crate::realports_brain::{BrainControl, BrainHooks, BrainLocks};
use crate::realports_brainctl::{
    brain_control_of, kill_path_stop, BrainCtlPorts, BrainEnvOwned, BrainSetPorts, BrainWorld,
    NotifyArc,
};
use cops_ep_steward::ctlports::CtlPorts;
use cops_ep_steward::setports::SetPorts;
use cops_procscan::Config as ScanConfig;
use cops_providers::real::runtime::SpawnRuntime;
use cops_providers::real::Env;
use cops_providers::spawn_exec::{LaunchError, Terminal};
use cops_providers::{Cli, ModelCatalog, Paths, Providers, Settings};
use cops_state::{Json, StateDocs};
use cops_steward_core::gates::brain_mcp_path;
use cops_steward_core::identity::paths_for;
use cops_tmux::Tmux;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

/// Pencere açmayan uç: `spawn_session` penceresiz tmux'a düşer.
pub struct HeadlessTerminal;

impl Terminal for HeadlessTerminal {
    fn available(&self) -> bool {
        false
    }
    fn path_exists(&self, _: &str) -> bool {
        false
    }
    fn launch(&self, _: &[String], _: &[(String, String)]) -> Result<bool, LaunchError> {
        Ok(false)
    }
    fn window_list(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
}

/// `copsd`nin açılışta bir kez verdiği süreç içi girdiler.
pub struct BrainWireIn {
    pub rt: Arc<SpawnRuntime>,
    pub paths: Paths,
    pub env: Env,
    pub tmux: Tmux,
    pub scan_cfg: ScanConfig,
    pub docs: Arc<StateDocs>,
    /// `None` = [`HeadlessTerminal`].
    pub terminal: Option<Arc<dyn Terminal>>,
    /// Motorun ve uçların PAYLAŞTIĞI kimlik kilidi defteri.
    pub locks: Arc<BrainLocks>,
    /// `None` = ntfy.
    pub notifier: Option<NotifyArc>,
    /// `None` = canlı `guard.lock`.
    pub guard_path: Option<PathBuf>,
}

/// `settings.json` ham metni (yoksa `{}`): sağlayıcı katmanı (`ucli_services`, model kataloğu) bunu okur.
pub fn provider_settings(paths: &Paths) -> Settings {
    let f = PathBuf::from(&paths.claudeops_dir).join("settings.json");
    Settings::from_json(&std::fs::read_to_string(f).unwrap_or_else(|_| "{}".into()))
}

fn to_json(v: Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// `BrainWorld`ü gerçek parçalarla kurar (bkz. modül başlığı).
pub fn real_brain_world(i: BrainWireIn) -> BrainWorld {
    let state_dir = PathBuf::from(&i.paths.claudeops_dir);
    let reader = Arc::new(Reader::new(&state_dir));
    // py `STEWARD_DIR` = `CLAUDEOPS_DIR/steward` (`paths_for` tabanı); `Reader`/`store::root` aynı kökü kullanır.
    let base = PathBuf::from(&i.paths.claudeops_dir)
        .join("steward")
        .to_string_lossy()
        .into_owned();
    let repo = i.paths.repo_dir.clone();

    let locks = i.locks.clone();
    let lock_of: crate::realports_brainctl::LockFn = Arc::new(move |sid| locks.get(sid));

    let r = reader.clone();
    let cfg_of: crate::realports_brainctl::CfgFn = Arc::new(move |sid| {
        let s = r.settings().ok()?;
        let c = s.steward_config(sid).ok()?;
        Some(crate::brainlife::BrainCfg::from_config(&c))
    });

    let (r, b, rp) = (reader.clone(), base.clone(), repo.clone());
    let guard = i.guard_path.clone();
    let env_of: crate::realports_brainctl::EnvFn = Arc::new(move |sid, cfg| {
        let s = r.settings().ok()?;
        let c = s.steward_config(sid).ok()?;
        let sp = paths_for(&b, Some(sid)).ok()?;
        Some(BrainEnvOwned {
            brain_name: cfg.brain_name.clone(),
            cfg_topic: c.str_of("ntfy_topic").to_string(),
            workspace: PathBuf::from(&sp.workspace),
            mcp_file: PathBuf::from(brain_mcp_path(&sp)),
            mcp_root: PathBuf::from(&sp.root),
            mcp_check: c.bool_of("brain_mcp_check"),
            mcp_wait_seconds: c.int_of("brain_mcp_wait_seconds"),
            spec: default_spec(sid, &rp),
            guard_path: guard.clone(),
        })
    });

    let (r, b, rp, rt, paths) = (
        reader.clone(),
        base.clone(),
        repo.clone(),
        i.rt.clone(),
        i.paths.clone(),
    );
    let hooks_of: crate::realports_brainctl::HooksFn =
        Arc::new(move |sid| brain_hooks(&r, &b, &rp, &rt, &paths, sid));

    let stop = kill_path_stop(i.scan_cfg.clone(), i.tmux.clone());
    BrainWorld {
        rt: i.rt,
        paths: i.paths,
        env: i.env,
        tmux: i.tmux,
        scan_cfg: i.scan_cfg,
        docs: i.docs,
        terminal: i.terminal.unwrap_or_else(|| Arc::new(HeadlessTerminal)),
        lock_of,
        cfg_of,
        env_of,
        hooks_of,
        stop,
        notifier: i.notifier,
        sleeper: None,
    }
}

fn brain_hooks(
    reader: &Arc<Reader>,
    base: &str,
    repo: &str,
    rt: &Arc<SpawnRuntime>,
    paths: &Paths,
    sid: &str,
) -> BrainHooks<'static> {
    let sid = sid.to_string();
    let (r1, b1, rp1, sid1) = (
        reader.clone(),
        base.to_string(),
        repo.to_string(),
        sid.clone(),
    );
    // py `ensure_workspace(cfg)`
    let ensure = move || -> Result<(), String> {
        let s = r1.settings()?;
        let c = s
            .steward_config(&sid1)
            .map_err(|e| format!("steward_config: {e:?}"))?;
        let sp = paths_for(&b1, Some(&sid1)).map_err(|e| format!("{e:?}"))?;
        let has_remote = r1
            .projects(&sid1)
            .map(|p| p.values().any(|x| !x.host.is_empty()))
            .unwrap_or(false);
        let decisions = PathBuf::from(
            &paths_for(&b1, Some("default"))
                .map_err(|e| format!("{e:?}"))?
                .root,
        )
        .join("owner_decisions.md");
        let bundled_path = PathBuf::from(&rp1).join("py/claudeops/data/steward.md");
        let bundled = move || std::fs::read_to_string(&bundled_path).ok();
        let ws = PathBuf::from(&sp.workspace);
        ensure_workspace(&WorkspaceIn {
            workspace: &ws,
            sid: &sid1,
            label: c.str_of("label"),
            lang: c.str_of("lang"),
            role: c.str_of("role"),
            shared_persona: s.str_of("steward_persona_text"),
            own_persona: c.str_of("persona_text"),
            bundled: &bundled,
            has_remote,
            decisions_file: &decisions,
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    };

    // py `_brain_ucli_opts(cfg, provider, model, workspace)`
    let (r2, rt2, p2, sid2) = (reader.clone(), rt.clone(), paths.clone(), sid.clone());
    let ucli_opts = move |model: &str, workspace: &str| {
        let cfg = r2
            .settings()
            .ok()
            .and_then(|s| s.steward_config(&sid2).ok());
        let Some(c) = cfg else {
            return (
                Default::default(),
                model.to_string(),
                "beyin: ayar okunamadı".to_string(),
            );
        };
        let oc = BrainOptsCfg {
            sid: sid2.clone(),
            brain_name: c.str_of("brain_name").to_string(),
            brain_service: c.str_of("brain_service").to_string(),
            brain_max_cost_usd: c.float_of("brain_max_cost_usd"),
        };
        let settings = provider_settings(&p2);
        let probe = rt2.probe();
        let catalog = ModelCatalog::default();
        let providers = Providers {
            settings: &settings,
            catalog: &catalog,
            paths: &p2,
            probe: &probe,
        };
        let instructions = |ws: &str| -> Option<Vec<bool>> {
            Some(
                cops_providers::ucli::instructions_check(&probe, ws)
                    .files
                    .iter()
                    .map(|f| f.over)
                    .collect(),
            )
        };
        let r3 = r2.clone();
        let log = |e: &str, sid: &str, name: &str, ws: &str| {
            r3.append_log(
                sid,
                e,
                vec![("name", Json::from(name)), ("workspace", Json::from(ws))],
                cops_state::now(),
            )
        };
        let ports = ProvidersBrainOpts {
            providers: &providers,
            cli: Cli::Ucli,
            instructions: &instructions,
            log: &log,
        };
        brain_ucli_opts(&oc, &ports, model, workspace)
    };

    // py `sw.log_event(event, paths=sid, **fields)`
    let (r4, sid4) = (reader.clone(), sid.clone());
    let log_event = move |event: &str, fields: Vec<(&str, Value)>| {
        r4.append_log(
            &sid4,
            event,
            fields.into_iter().map(|(k, v)| (k, to_json(v))).collect(),
            cops_state::now(),
        );
    };

    // py `_brain_close_note` girdisi: `status == "open"` soru sayısı + `state["ho_pending"]` anahtarları
    let (r5, sid5) = (reader.clone(), sid);
    let close_counts = move || -> (usize, Vec<String>) {
        let open = r5
            .questions(&sid5)
            .map(|q| q.iter().filter(|x| x.status == "open").count())
            .unwrap_or(0);
        let ho = r5
            .state(&sid5)
            .ok()
            .and_then(|st| match st.get("ho_pending") {
                Some(Value::Object(m)) => Some(m.keys().cloned().collect()),
                _ => None,
            })
            .unwrap_or_default();
        (open, ho)
    };

    BrainHooks {
        ensure_workspace: Box::new(ensure),
        ucli_opts: Box::new(ucli_opts),
        log_event: Box::new(log_event),
        close_counts: Box::new(close_counts),
    }
}

/// Gerçek iç `SetPorts`ı `world`ten kurulan TEK `BrainControl`e bağlar.
pub fn wrap_set_ports<P: SetPorts>(inner: P, brain: Arc<BrainControl>) -> BrainSetPorts<P> {
    BrainSetPorts { inner, brain }
}

/// Gerçek iç `CtlPorts`ı aynı `BrainControl`e bağlar.
pub fn wrap_ctl_ports<P: CtlPorts>(inner: P, brain: Arc<BrainControl>) -> BrainCtlPorts<P> {
    BrainCtlPorts { inner, brain }
}

/// Süreç geneli kilit defteriyle (`process_brain_locks`, motor tick'iyle ORTAK) kurulan `BrainControl`; `locks` boşsa o defter.
pub fn shared_brain_control_process(mut i: BrainWireIn) -> Arc<BrainControl> {
    i.locks = crate::realports_brain::process_brain_locks();
    shared_brain_control(i)
}

/// Dünyadan paylaşılan `BrainControl` (iki sarmalayıcıya aynı `Arc`).
pub fn shared_brain_control(i: BrainWireIn) -> Arc<BrainControl> {
    Arc::new(brain_control_of(real_brain_world(i)))
}
