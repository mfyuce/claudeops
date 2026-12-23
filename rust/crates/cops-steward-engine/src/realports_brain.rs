//! C8d G8d bağı: [`BrainPorts`] gerçek uygulaması ([`RealBrainPorts`]); `brainlife::brain_start/stop/restart_for_stuck_input/brain_control`
//! bununla canlı oturumu açar/kapatır. Yazılan (burada): oturum tarama (`find_sessions`), `waitingFor` (`owner_dialog`), oturum kaydı
//! (`Instances::record/mark_started`), `guard.lock` + `spawn_session` (`McpSpec` = `brain_spec`), `_wait_ready` (tmux ekranı + `busy_status_pattern`),
//! MCP nabız doğrulaması (`brainws::verify_brain_mcp`), ntfy. Enjekte edilen (bu crate'in sahibi olmadığı ya da ayar okuması gerektiren):
//! [`BrainHooks`] (`ensure_workspace`, `_brain_ucli_opts`, `_brain_close_note` sayıları, günlük) ve DURDURMA (`stop`): öldürme kodu BURADA YOK;
//! `act_stop` yalnız verilen `StopFn`i (mevcut `kill.py` yolu: `cops-ep-session` kill ya da panel `/api/stop`) çağırır.
//!
//! Python'dan bilinçli farklar: (1) `_scan_invalidate` no-op (Rust taraması önbelleksiz, her `running` taze); (2) `PROVIDERS` üyeliği = `Cli::parse`
//! tanıdığı adlar (bilinmeyen ad `claude`a düşer); (3) `spawn_locked`ın `TimeoutError`ı yalnız guard kilidinden gelir (`spawn_session` içi zaman aşımı
//! yok). Anahtar KAPALI: bu yapıyı kuran canlı çağıran yok (copsd `SetPorts::brain_control`/`CtlPorts::brain_start` bağı).
use crate::brainlife::{self, BrainCfg, BrainPorts, Provider, SpawnErr, SpawnReq};
use crate::brainws;
use crate::mcpsteward::BrainSpec;
use crate::ntfy;
use cops_procscan::{owner_dialog, CpuMode};
use cops_providers::provider::{McpSpec, Providers};
use cops_providers::real::guard::{GuardLock, GuardLockError};
use cops_providers::spawn_exec::{spawn_session, Launcher, SpawnDeps, SpawnFailure, StartRequest};
use cops_providers::Cli;
use cops_state::instances::{Instances, Launch, NewInstance};
use cops_state::StateDocs;
use cops_tmux::Tmux;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `web_steward.GUARD_LOCK_ACQUIRE_TIMEOUT`.
pub const GUARD_LOCK_ACQUIRE_TIMEOUT: f64 = 60.0;
/// `web_steward.READY_TIMEOUT_SECONDS`.
pub const READY_TIMEOUT_SECONDS: f64 = 60.0;
/// `web_steward.READY_MIN_SECONDS`.
pub const READY_MIN_SECONDS: f64 = 6.0;

/// `_act("stop", name, lang=..)` (`kill.py` yolu; öldürme çağıranın verdiği yoldadır).
pub type StopFn<'a> = Box<dyn FnMut(&str) -> Value + 'a>;

type UcliOptsFn<'a> = Box<dyn FnMut(&str, &str) -> (Map<String, Value>, String, String) + 'a>;
type LogFn<'a> = Box<dyn FnMut(&str, Vec<(&str, Value)>) + 'a>;
type NotifyFn<'a> = Box<dyn FnMut(&str) + 'a>;

/// Ayar/belge okuması gerektiren, motor çekirdeğinin bilmediği kancalar.
pub struct BrainHooks<'a> {
    /// `ensure_workspace(cfg)`; `Err` = OSError metni.
    pub ensure_workspace: Box<dyn FnMut() -> Result<(), String> + 'a>,
    /// `_brain_ucli_opts(cfg, provider, model, workspace)` -> `(opts, model, err)`.
    pub ucli_opts: UcliOptsFn<'a>,
    /// `sw.log_event(event, paths=sid, **fields)`.
    pub log_event: LogFn<'a>,
    /// `_brain_close_note` girdisi: (açık soru sayısı, `ho_pending` anahtarları).
    pub close_counts: Box<dyn FnMut() -> (usize, Vec<String>) + 'a>,
}

/// Dosya yolları ve ayarlar.
pub struct BrainEnv<'a> {
    pub sid: String,
    pub brain_name: String,
    pub cfg_topic: String,
    /// `paths.CLAUDEOPS_DIR` (ntfy konu dosyası, `sw.paths_for(sid).workspace` ayrı).
    pub claudeops_dir: PathBuf,
    /// `sw.paths_for(sid).workspace`.
    pub workspace: PathBuf,
    /// `brain_mcp_path(paths)` ve `paths.root`.
    pub mcp_file: PathBuf,
    pub mcp_root: PathBuf,
    /// `cfg.brain_mcp_check` / `cfg.brain_mcp_wait_seconds`.
    pub mcp_check: bool,
    pub mcp_wait_seconds: i64,
    /// `brain_spec(sid)`.
    pub spec: BrainSpec,
    /// `guard.lock` yolu (`None` = canlı `cops_state::paths::guard_lock`).
    pub guard_path: Option<PathBuf>,
    pub scan_cfg: cops_procscan::Config,
    pub tmux: Tmux,
    pub docs: &'a StateDocs,
}

pub struct RealBrainPorts<'a> {
    pub env: BrainEnv<'a>,
    pub providers: &'a Providers<'a>,
    pub deps: &'a SpawnDeps<'a>,
    pub launcher: &'a Launcher,
    pub hooks: BrainHooks<'a>,
    pub stop: StopFn<'a>,
    /// `Some` = bildirimi bu işlevle yap (test); `None` = ntfy (`ntfy::plan` + `ntfy::send`).
    pub notifier: Option<NotifyFn<'a>>,
    /// `time.sleep` (test: sahte).
    pub sleeper: Box<dyn FnMut(f64) + 'a>,
}

/// py `_wait_ready` çekirdeği: `pane()` = (oturum var mı, ANSI'siz son 20 satır), `busy(text)`, `clock()` monoton sn, `sleep`.
pub fn wait_ready_with(
    timeout: f64,
    min_seconds: f64,
    pane: &mut dyn FnMut() -> Option<String>,
    busy: &dyn Fn(&str) -> bool,
    clock: &mut dyn FnMut() -> f64,
    sleep: &mut dyn FnMut(f64),
) -> bool {
    let t0 = clock();
    let mut calm = 0;
    while clock() - t0 < timeout {
        sleep(1.0);
        let Some(text) = pane() else {
            calm = 0;
            continue;
        };
        let text = text.trim().to_string();
        if text.is_empty() || busy(&text) {
            calm = 0;
            continue;
        }
        calm += 1;
        if calm >= 3 && clock() - t0 >= min_seconds {
            return true;
        }
    }
    false
}

/// `inst_mod.record_instance(name, blueprint=None, cwd, cli, model, permission_mode, effort, origin="steward")`; yazım hatası yutulur.
pub fn record_instance_in(docs: &StateDocs, name: &str, cwd: &str, l: &Launch) -> bool {
    let new = NewInstance {
        blueprint: None,
        cwd: cwd.to_string(),
        origin: "steward".into(),
        created_at: None,
        launch: l.clone(),
    };
    Instances::new(docs).record(name, &new).is_ok()
}

/// `SpawnReq` + `brain_spec` -> `StartRequest` (`display` = `detect_display()` sonucu).
pub fn start_request(req: &SpawnReq, spec: &BrainSpec, display: String) -> StartRequest {
    let mut s = StartRequest::new(req.name, req.cwd, req.model);
    s.display = Some(display);
    s.permission_mode = req.mode.to_string();
    s.effort = req.effort.to_string();
    s.force_new = req.fresh;
    s.cli = req.cli.to_string();
    s.mcp_server = Some(McpSpec {
        name: spec.name.clone(),
        command: spec.command.clone(),
        args: spec.args.clone(),
        allowed_tools: spec.allowed_tools.clone(),
    });
    s.cli_opts = req.cli_opts.and_then(|o| o.cloned());
    s
}

/// `spawn_session` reddi -> `SpawnErr` (`ValueError` = `Refused`; başka istisna `"<sınıf>: <metin>"`).
pub fn spawn_err(f: &SpawnFailure) -> SpawnErr {
    match f {
        SpawnFailure::Refused { error, .. } => SpawnErr::Value(error.0.clone()),
        SpawnFailure::Error { class, message } => SpawnErr::Other(format!("{class}: {message}")),
    }
}

fn lock_err(e: &GuardLockError) -> SpawnErr {
    match e {
        GuardLockError::Timeout(m) => SpawnErr::Timeout(m.clone()),
        other => SpawnErr::Other(format!("{}: {other}", other.class())),
    }
}

impl RealBrainPorts<'_> {
    fn log(&mut self, event: &str, fields: Vec<(&str, Value)>) {
        (self.hooks.log_event)(event, fields);
    }

    fn live(&self, name: &str) -> Option<cops_procscan::Session> {
        cops_procscan::find_sessions(&self.env.scan_cfg, CpuMode::Skip)
            .sessions
            .into_iter()
            .find(|s| s.name == name)
    }
}

impl BrainPorts for RealBrainPorts<'_> {
    fn running(&mut self, name: &str) -> bool {
        self.live(name).is_some()
    }

    fn session_waiting(&mut self, name: &str) -> String {
        match self.live(name) {
            Some(s) if s.cli == "claude" => {
                owner_dialog::session_waiting_for(&self.env.scan_cfg, s.pid)
            }
            _ => String::new(),
        }
    }

    fn ensure_workspace(&mut self) -> Result<(), String> {
        (self.hooks.ensure_workspace)()
    }

    fn workspace(&mut self) -> String {
        self.env.workspace.to_string_lossy().into_owned()
    }

    fn provider(&mut self, brain_cli: &str) -> Provider {
        let cli = Cli::parse(brain_cli);
        Provider {
            cli: cli.name().to_string(),
            default_model: self.providers.default_model_for(cli),
            default_effort: self.providers.default_effort_for(cli),
            permission_modes: cli
                .permission_modes()
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }

    fn ucli_opts(&mut self, model: &str, workspace: &str) -> (Map<String, Value>, String, String) {
        (self.hooks.ucli_opts)(model, workspace)
    }

    fn now(&mut self) -> f64 {
        cops_state::now()
    }

    fn record_instance(
        &mut self,
        name: &str,
        cwd: &str,
        cli: &str,
        model: &str,
        mode: &str,
        effort: &str,
    ) {
        let l = Launch {
            cli: cli.to_string(),
            model: model.to_string(),
            permission_mode: mode.to_string(),
            effort: effort.to_string(),
            cli_opts: Default::default(),
        };
        let _ = record_instance_in(self.env.docs, name, cwd, &l);
    }

    fn spawn_locked(&mut self, req: &SpawnReq) -> Result<String, SpawnErr> {
        let t = Duration::from_secs_f64(GUARD_LOCK_ACQUIRE_TIMEOUT);
        let guard = match &self.env.guard_path {
            Some(p) => GuardLock::acquire_at(p, t),
            None => GuardLock::acquire(t),
        }
        .map_err(|e| lock_err(&e))?;
        let sreq = start_request(req, &self.env.spec, self.launcher.detect_display());
        let out = spawn_session(self.deps, self.launcher, &sreq);
        drop(guard);
        match out {
            Ok(started) => {
                // bekçi iş parçacığı uzun yaşayan süreçte bırakılır (Python `daemon=False` kısa ömürlü çağıranda join ister; motor sürekli çalışır)
                drop(started.watchdog);
                Ok(started.kind)
            }
            Err(f) => Err(spawn_err(&f)),
        }
    }

    fn mark_started(&mut self, name: &str, cli: &str, model: &str, mode: &str, effort: &str) {
        let l = Launch {
            cli: cli.to_string(),
            model: model.to_string(),
            permission_mode: mode.to_string(),
            effort: effort.to_string(),
            cli_opts: Default::default(),
        };
        let _ = Instances::new(self.env.docs).mark_started(name, &l);
    }

    fn wait_ready(&mut self, name: &str, cli: &str) -> bool {
        let provider = Cli::parse(cli);
        let tmux = self.env.tmux.clone();
        let started = std::time::Instant::now();
        let sleeper = &mut self.sleeper;
        wait_ready_with(
            READY_TIMEOUT_SECONDS,
            READY_MIN_SECONDS,
            &mut || {
                if !tmux.has_session(name).unwrap_or(false) {
                    return None;
                }
                tmux.capture_plain(name, 20).ok()
            },
            &|text| provider.screen_busy(text),
            &mut || started.elapsed().as_secs_f64(),
            &mut |s| sleeper(s),
        )
    }

    fn scan_invalidate(&mut self) {}

    fn log_event(&mut self, event: &str, fields: Vec<(&str, Value)>) {
        self.log(event, fields);
    }

    fn verify_mcp(&mut self, since: f64) -> bool {
        let file = self.env.mcp_file.clone();
        let sleeper = &mut self.sleeper;
        brainws::verify_brain_mcp(
            self.env.mcp_check,
            self.env.mcp_wait_seconds,
            since,
            &mut || brainws::read_brain_mcp(&file),
            &mut cops_state::now,
            &mut |s| sleeper(s),
        )
    }

    fn notify(&mut self, text: &str) {
        if let Some(n) = self.notifier.as_mut() {
            n(text);
            return;
        }
        if let Some(p) = ntfy::plan(
            &self.env.claudeops_dir,
            &self.env.sid,
            &self.env.cfg_topic,
            text,
            "",
        ) {
            let _ = ntfy::send(&p);
        }
    }

    fn close_note(&mut self) -> bool {
        let (open, ho) = (self.hooks.close_counts)();
        brainws::brain_close_note(&self.env.workspace, open, &ho, cops_state::now())
    }

    fn act_stop(&mut self, name: &str) -> Value {
        (self.stop)(name)
    }

    fn sleep(&mut self, secs: f64) {
        (self.sleeper)(secs);
    }
}

impl BrainCfg {
    /// `steward_config(sid)` (`cops_state::steward_settings::StewardConfig`) -> `brain_start/stop`ın baktığı alanlar.
    pub fn from_config(c: &cops_state::steward_settings::StewardConfig) -> BrainCfg {
        BrainCfg {
            sid: c.str_of("sid").to_string(),
            role: c.str_of("role").to_string(),
            enabled: c.bool_of("enabled"),
            brain_name: c.str_of("brain_name").to_string(),
            brain_cli: c.str_of("brain_cli").to_string(),
            brain_model: c.str_of("brain_model").to_string(),
            brain_effort: c.str_of("brain_effort").to_string(),
            brain_permission: c.str_of("brain_permission").to_string(),
        }
    }
}

/// Kimlik başına `_ctx(sid).lock` (motor tick'i ve beyin başlat/durdur aynı kilidi paylaşır). Canlı bağda `copsd` motorun kendi kilit
/// kayıt defterini [`BrainControl::new`]e `lock_of` olarak verir; yoksa [`BrainLocks`] kendi defterini tutar.
#[derive(Default)]
pub struct BrainLocks(Mutex<HashMap<String, Arc<Mutex<()>>>>);

impl BrainLocks {
    pub fn get(&self, sid: &str) -> Arc<Mutex<()>> {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.entry(sid.to_string()).or_default().clone()
    }
}

/// SÜREÇ GENELİ kimlik kilidi defteri: motor tick'i ([`with_tick_lock`]) ve uçların `BrainControl`ü (`realports_brainwire`) AYNI defteri
/// kullanır (Python `_ctx(sid).lock`; orada `RLock`, burada `Mutex`: tick'in İÇİNDEN `BrainControl::start/start_plain/control` ÇAĞRILMAZ,
/// yoksa motor kendini kilitler; tick'teki beyin eylemleri kilit almayan [`BrainControl::start_in_tick`]i kullanır).
pub fn process_brain_locks() -> Arc<BrainLocks> {
    static G: std::sync::OnceLock<Arc<BrainLocks>> = std::sync::OnceLock::new();
    G.get_or_init(Default::default).clone()
}

/// `with _ctx(sid).lock: tick(...)`: `f` kimliğin kilidi tutulurken koşar; başka kimlik beklemez.
pub fn with_tick_lock<T>(sid: &str, f: impl FnOnce() -> T) -> T {
    let l = process_brain_locks().get(sid);
    let _g = l.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

type LockOf = Box<dyn Fn(&str) -> Arc<Mutex<()>> + Send + Sync>;
type CfgOf = Box<dyn Fn(&str) -> Option<BrainCfg> + Send + Sync>;
type WithPorts = Box<dyn Fn(&str, &mut dyn FnMut(&mut dyn BrainPorts)) + Send + Sync>;

/// `SetPorts::brain_control` + `CtlPorts::brain_start` gerçek gövdesi: `with _ctx(sid).lock: brain_start/brain_stop(steward_config(sid))`.
/// Gövdeler tek satırlık devirlerdir (`fn brain_control(&self, sid, start) { self.brain.control(sid, start) }`,
/// `fn brain_start(&self, sid) { self.brain.start(sid) }`): bu yapı bir `RealBrainPorts` kuran `with_ports` kapanışını ve kimlik ayarını verir.
/// `None` = Python'a devret (kimlik ayarı yok / `brain_start` Python'da istisna fırlatırdı); devir ayar yazımı ya da beyin açma ÖNCESİ.
pub struct BrainControl {
    lock_of: LockOf,
    cfg_of: CfgOf,
    /// `RealBrainPorts`ı (borçlu bağımlılıklarla) kurup `f`ye verir.
    with_ports: WithPorts,
}

impl BrainControl {
    pub fn new(lock_of: LockOf, cfg_of: CfgOf, with_ports: WithPorts) -> BrainControl {
        BrainControl {
            lock_of,
            cfg_of,
            with_ports,
        }
    }

    fn locked<T>(
        &self,
        sid: &str,
        f: impl FnOnce(&BrainCfg, &mut dyn BrainPorts) -> Option<T>,
    ) -> Option<T> {
        let cfg = (self.cfg_of)(sid)?;
        let lock = (self.lock_of)(sid);
        let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
        self.run(sid, &cfg, f)
    }

    /// Gövde, kilitsiz (kilidi çağıran tutar).
    fn run<T>(
        &self,
        sid: &str,
        cfg: &BrainCfg,
        f: impl FnOnce(&BrainCfg, &mut dyn BrainPorts) -> Option<T>,
    ) -> Option<T> {
        let mut f = Some(f);
        let mut out = None;
        (self.with_ports)(sid, &mut |p| {
            if let Some(f) = f.take() {
                out = f(cfg, p);
            }
        });
        out
    }

    /// `brain_start(cfg, fresh)`, tick'in İÇİNDEN: kimliğin kilidini çağıran ([`with_tick_lock`]) zaten tutar, burada yeniden
    /// alınmaz (Python `RLock`).
    pub fn start_in_tick(&self, sid: &str, fresh: bool) -> Option<cops_state::Json> {
        let cfg = (self.cfg_of)(sid)?;
        self.run(sid, &cfg, |cfg, p| {
            let v = brainlife::brain_start(cfg, p, fresh, false).ok()?;
            cops_state::Json::parse(&cops_steward_core::pyc::json_dumps(&v)).ok()
        })
    }

    /// `http_brain` (`brainlife::brain_control`).
    pub fn control(&self, sid: &str, start: bool) -> Option<cops_state::Json> {
        self.locked(sid, |cfg, p| brainlife::brain_control(start, cfg, p))
    }

    /// `run_tour`un `brain_start(cfg)` (fresh=False: koşan beyin yeniden açılmaz). `Err`/bilinmeyen kimlik = `None`.
    pub fn start_plain(&self, sid: &str) -> Option<cops_state::Json> {
        self.locked(sid, |cfg, p| {
            let v = brainlife::brain_start(cfg, p, false, false).ok()?;
            cops_state::Json::parse(&cops_steward_core::pyc::json_dumps(&v)).ok()
        })
    }

    /// `up`: `brain_start(steward_config(sid))` (`fresh=True`); `Err` (Python istisnası) = `None`.
    pub fn start(&self, sid: &str) -> Option<cops_state::Json> {
        self.locked(sid, |cfg, p| {
            let v = brainlife::brain_start(cfg, p, true, false).ok()?;
            cops_state::Json::parse(&cops_steward_core::pyc::json_dumps(&v)).ok()
        })
    }
}

/// `touch_brain_mcp` için `brain_mcp` yolu çifti (root, dosya) yardımcısı.
pub fn mcp_paths(root: &Path) -> (PathBuf, PathBuf) {
    (
        root.to_path_buf(),
        root.join(cops_steward_core::consts_gen::BRAIN_MCP_FILE),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_ready_needs_three_calm_polls_and_min_seconds() {
        let mut t = 0.0_f64;
        let mut n = 0;
        // sleep zamanı ilerletir; clock okumaları sabit
        let clock = std::cell::RefCell::new(0.0_f64);
        let r = wait_ready_with(
            60.0,
            6.0,
            &mut || {
                n += 1;
                Some("ekran hazır".to_string())
            },
            &|_| false,
            &mut || *clock.borrow(),
            &mut |s| {
                *clock.borrow_mut() += s;
                t += s;
            },
        );
        assert!(r);
        // min 6 sn: 3 sakin yoklama yetmez, 6. sn'de döner
        assert!((6.0..=7.0).contains(&t), "{t}");
        assert_eq!(n as f64, t);
    }

    #[test]
    fn wait_ready_busy_or_missing_pane_never_ready_until_timeout() {
        let clock = std::cell::RefCell::new(0.0_f64);
        let busy = wait_ready_with(
            5.0,
            1.0,
            &mut || Some("esc to interrupt".into()),
            &|t| t.contains("esc to interrupt"),
            &mut || *clock.borrow(),
            &mut |s| *clock.borrow_mut() += s,
        );
        assert!(!busy);
        *clock.borrow_mut() = 0.0;
        let gone = wait_ready_with(
            5.0,
            1.0,
            &mut || None,
            &|_| false,
            &mut || *clock.borrow(),
            &mut |s| *clock.borrow_mut() += s,
        );
        assert!(!gone);
        *clock.borrow_mut() = 0.0;
        let blank = wait_ready_with(
            5.0,
            1.0,
            &mut || Some("  \n ".into()),
            &|_| false,
            &mut || *clock.borrow(),
            &mut |s| *clock.borrow_mut() += s,
        );
        assert!(!blank);
    }

    #[test]
    fn busy_interrupt_resets_calm_streak() {
        let clock = std::cell::RefCell::new(0.0_f64);
        let mut i = 0;
        let r = wait_ready_with(
            60.0,
            0.0,
            &mut || {
                i += 1;
                Some(if i == 3 { "busy" } else { "ok" }.to_string())
            },
            &|t| t == "busy",
            &mut || *clock.borrow(),
            &mut |s| *clock.borrow_mut() += s,
        );
        assert!(r);
        // 1,2 sakin; 3 meşgul (sıfırla); 4,5,6 sakin => 6. yoklamada hazır
        assert_eq!(i, 6);
    }

    #[test]
    fn spawn_failures_map_like_python() {
        let e = SpawnFailure::Error {
            class: "OSError".into(),
            message: "boom".into(),
        };
        assert_eq!(spawn_err(&e), SpawnErr::Other("OSError: boom".into()));
        assert_eq!(
            lock_err(&GuardLockError::Timeout("guard.lock timeout".into())),
            SpawnErr::Timeout("guard.lock timeout".into())
        );
    }

    #[test]
    fn record_and_mark_started_write_steward_instance() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = StateDocs::new(cops_state::StateDir::at(tmp.path()));
        let l = Launch {
            cli: "claude".into(),
            model: "m1".into(),
            permission_mode: "auto".into(),
            effort: "medium".into(),
            cli_opts: Default::default(),
        };
        assert!(record_instance_in(&docs, "degnekci", "/ws", &l));
        let got = Instances::new(&docs).get("degnekci").unwrap();
        assert_eq!(got.get("origin").and_then(|v| v.as_str()), Some("steward"));
        assert_eq!(got.get("cwd").and_then(|v| v.as_str()), Some("/ws"));
        assert_eq!(got.get("blueprint"), Some(&cops_state::Json::Null));
        let l2 = Launch {
            model: "m2".into(),
            ..l
        };
        Instances::new(&docs).mark_started("degnekci", &l2).unwrap();
        let got = Instances::new(&docs).get("degnekci").unwrap();
        assert_eq!(got.get("model").and_then(|v| v.as_str()), Some("m2"));
        assert!(got
            .get("last_started_at")
            .is_some_and(|v| v.as_f64().is_some()));
    }

    #[test]
    fn start_request_carries_brain_spec_and_fresh() {
        let spec = BrainSpec {
            name: "cops-steward".into(),
            command: "/r/py/cops".into(),
            args: vec!["mcp-steward".into()],
            allowed_tools: vec!["steward_overview".into()],
        };
        let mut o = Map::new();
        o.insert("service".into(), Value::from("claude"));
        let req = SpawnReq {
            name: "degnekci",
            cwd: "/ws",
            model: "m",
            mode: "auto",
            effort: "medium",
            fresh: true,
            cli: "ucli",
            cli_opts: Some(Some(&o)),
        };
        let s = start_request(&req, &spec, ":1".into());
        assert_eq!(s.display.as_deref(), Some(":1"));
        assert!(s.force_new && !s.dry_run && !s.hidden);
        assert_eq!(s.cli, "ucli");
        assert_eq!(s.cli_opts.as_ref(), Some(&o));
        let m = s.mcp_server.unwrap();
        assert_eq!(
            (m.name.as_str(), m.args.len(), m.allowed_tools.len()),
            ("cops-steward", 1, 1)
        );
        let none = SpawnReq {
            cli_opts: Some(None),
            ..req
        };
        assert!(start_request(&none, &spec, String::new())
            .cli_opts
            .is_none());
    }

    struct Fake {
        running: bool,
        log: Vec<String>,
    }
    impl BrainPorts for Fake {
        fn running(&mut self, _: &str) -> bool {
            self.running
        }
        fn session_waiting(&mut self, _: &str) -> String {
            String::new()
        }
        fn ensure_workspace(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn workspace(&mut self) -> String {
            "/ws".into()
        }
        fn provider(&mut self, _: &str) -> Provider {
            Provider {
                cli: "claude".into(),
                default_model: "m".into(),
                default_effort: "e".into(),
                permission_modes: vec!["auto".into()],
            }
        }
        fn ucli_opts(&mut self, m: &str, _: &str) -> (Map<String, Value>, String, String) {
            (Map::new(), m.into(), String::new())
        }
        fn now(&mut self) -> f64 {
            1.0
        }
        fn record_instance(&mut self, n: &str, _: &str, _: &str, _: &str, _: &str, _: &str) {
            self.log.push(format!("record {n}"));
        }
        fn spawn_locked(&mut self, _: &SpawnReq) -> Result<String, SpawnErr> {
            self.log.push("spawn".into());
            Ok("tmux".into())
        }
        fn mark_started(&mut self, n: &str, _: &str, _: &str, _: &str, _: &str) {
            self.log.push(format!("mark {n}"));
        }
        fn wait_ready(&mut self, _: &str, _: &str) -> bool {
            true
        }
        fn scan_invalidate(&mut self) {}
        fn log_event(&mut self, e: &str, _: Vec<(&str, Value)>) {
            self.log.push(format!("event {e}"));
        }
        fn verify_mcp(&mut self, _: f64) -> bool {
            true
        }
        fn notify(&mut self, _: &str) {}
        fn close_note(&mut self) -> bool {
            true
        }
        fn act_stop(&mut self, _: &str) -> Value {
            self.log.push("stop".into());
            serde_json::json!({"ok": true})
        }
        fn sleep(&mut self, _: f64) {}
    }

    fn control(
        running: bool,
        known: bool,
        locks: Arc<BrainLocks>,
    ) -> (BrainControl, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let l2 = locks.clone();
        let c = BrainControl::new(
            Box::new(move |sid| l2.get(sid)),
            Box::new(move |sid| {
                known.then(|| BrainCfg {
                    sid: sid.into(),
                    role: String::new(),
                    enabled: true,
                    brain_name: "degnekci".into(),
                    brain_cli: "claude".into(),
                    brain_model: String::new(),
                    brain_effort: String::new(),
                    brain_permission: String::new(),
                })
            }),
            Box::new(move |_, f| {
                let mut p = Fake {
                    running,
                    log: vec![],
                };
                f(&mut p);
                s2.lock().unwrap().extend(p.log);
            }),
        );
        (c, seen)
    }

    #[test]
    fn brain_control_runs_start_stop_under_sid_lock() {
        let locks = Arc::new(BrainLocks::default());
        let (c, seen) = control(false, true, locks.clone());
        let v = c.control("default", true).unwrap();
        assert_eq!(v.get("started"), Some(&cops_state::Json::Bool(true)));
        assert_eq!(
            seen.lock().unwrap().join(","),
            "record degnekci,spawn,mark degnekci,event brain_start"
        );
        let (c2, seen2) = control(true, true, locks.clone());
        let v = c2.control("default", false).unwrap();
        assert_eq!(v.get("ok"), Some(&cops_state::Json::Bool(true)));
        assert!(seen2.lock().unwrap().contains(&"stop".to_string()));
        // `up`: çalışan beyin = started:false
        let v = c2.start("default").unwrap();
        assert_eq!(
            (v.get("ok").cloned(), v.get("started").cloned()),
            (
                Some(cops_state::Json::Bool(true)),
                Some(cops_state::Json::Bool(false))
            )
        );
        // kimlik ayarı yok: Python'a devir (hiçbir şey çalışmaz)
        let (c3, seen3) = control(false, false, locks.clone());
        assert!(c3.control("default", true).is_none() && c3.start("default").is_none());
        assert!(seen3.lock().unwrap().is_empty());
        // kilit tutuluyorken başlatma bekler
        let g = locks.get("default");
        let held = g.lock().unwrap();
        let (c4, seen4) = control(false, true, locks.clone());
        let t = std::thread::spawn(move || c4.control("default", true));
        std::thread::sleep(Duration::from_millis(150));
        assert!(seen4.lock().unwrap().is_empty());
        drop(held);
        assert!(t.join().unwrap().is_some());
    }

    #[test]
    fn start_in_tick_does_not_take_the_held_sid_lock() {
        let sid = "start_in_tick_test";
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (c, seen) = control(false, true, process_brain_locks());
            let v = with_tick_lock(sid, || {
                (c.start_in_tick(sid, false), c.start_in_tick(sid, true))
            });
            let _ = tx.send((v, seen.lock().unwrap().len()));
        });
        let ((plain, fresh), n) = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("tick içinden beyin açma kilitlendi");
        for v in [plain, fresh] {
            assert_eq!(
                v.unwrap().get("started"),
                Some(&cops_state::Json::Bool(true))
            );
        }
        assert!(n >= 8);
    }

    #[test]
    fn brain_cfg_from_steward_config() {
        let st = cops_state::settings::Settings::from_text(Some(
            r#"{"steward": {"brain_cli": "ucli", "enabled": true}}"#,
        ));
        let cfg = BrainCfg::from_config(&st.steward_config("default").unwrap());
        assert_eq!(
            (
                cfg.sid.as_str(),
                cfg.brain_cli.as_str(),
                cfg.brain_name.as_str()
            ),
            ("default", "ucli", "degnekci")
        );
        assert!(cfg.enabled);
    }

    #[test]
    fn mcp_paths_use_brain_file() {
        let (r, f) = mcp_paths(Path::new("/x/steward"));
        assert_eq!(r, Path::new("/x/steward"));
        assert_eq!(f, Path::new("/x/steward/brain_mcp.json"));
    }
}

#[cfg(test)]
mod process_lock_tests {
    use super::*;

    #[test]
    fn tick_lock_blocks_same_sid_only_and_registry_is_process_wide() {
        // benzersiz kimlikler: süreç geneli defter başka testlerle paylaşılır
        let (a, b) = ("tick_lock_a_test", "tick_lock_b_test");
        assert!(Arc::ptr_eq(&process_brain_locks(), &process_brain_locks()));
        with_tick_lock(a, || {
            let la = process_brain_locks().get(a);
            assert!(
                la.try_lock().is_err(),
                "tick sürerken aynı kimlik kilitli olmalı"
            );
            let lb = process_brain_locks().get(b);
            assert!(lb.try_lock().is_ok(), "başka kimlik beklememeli");
        });
        assert!(
            process_brain_locks().get(a).try_lock().is_ok(),
            "tick bitince bırakılmalı"
        );
    }
}
