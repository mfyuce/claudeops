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
use crate::brainlife::{BrainPorts, Provider, SpawnErr, SpawnReq};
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
use std::path::{Path, PathBuf};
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

    #[test]
    fn mcp_paths_use_brain_file() {
        let (r, f) = mcp_paths(Path::new("/x/steward"));
        assert_eq!(r, Path::new("/x/steward"));
        assert_eq!(f, Path::new("/x/steward/brain_mcp.json"));
    }
}
