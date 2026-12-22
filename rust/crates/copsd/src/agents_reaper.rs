//! Ajan reaper'ının GÖLGE bağı (`cops-ep-agents::lifecycle`, `docs/rs-proc.md` Dalga 4). Python `ucli-agents-reaper` SÜRER;
//! Rust aynı 30 sn döngüsünde yalnız ne yapacağını tanı günlüğüne (`ucli_agents_shadow_*`) yazar: defter, oturum ve token'a
//! dokunmaz. Kip sabit [`ReapMode::Shadow`]dur ([`Active`](ReapMode::Active) bu modülde YOK; `send|stop|start` diliminden önce
//! açılmaz). Anahtar: durum dizininde [`AGENTS_REAPER_ACTIVATION_FILE`] (açılışta bakılır, varsayılan KAPALI), yalnız tek
//! kullanıcıda. Geri dönüş: dosyayı sil + yeniden başlat.
//!
//! Python reaper da açık olduğundan bir çocuğu Python önce "stopped" işaretlerse Rust onu görmez: günlükte karşılığı
//! olmayan Python olayı hata değildir; tersi (Python'da karşılığı olmayan `shadow_*`) incelenir.
use crate::routes::RouteCtx;
use cops_ep_agents::lifecycle::{
    reap, should_reap, LifecycleEnv, OnAgentsEnv, REAP_INTERVAL_SECONDS,
};
use cops_ep_agents::real_env::RealAgentsEnv;
use cops_ep_agents::{AgentOps, AgentsEnv, Misses, ReapMode, ReapOutcome, StopErr};
use cops_providers::real::agents::AgentRegistry;
pub use cops_session_svc::AGENTS_REAPER_ACTIVATION_FILE;
use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Duration;

type SessionsFn = Box<dyn Fn() -> Result<HashSet<String>, String> + Send>;
type LogFn = Box<dyn Fn(&str, &[(&str, String)]) + Send>;
/// (olay, alanlar) anahtarı.
type Seen = HashSet<(String, Vec<String>)>;

/// Gölge kipinde hiçbir yan etki çağrılmaz; yine de çağrılırsa reddeder (kapalı yön).
struct NoOps;

impl AgentOps for NoOps {
    fn send(&self, _: &str, _: &str) -> Result<(), String> {
        Err("shadow".into())
    }
    fn stop(&self, _: &str) -> Result<(), StopErr> {
        Err(StopErr::Failed("shadow".into()))
    }
    fn notify_status_changed(&self) {}
}

/// Gölge süpürücü durumu. Aynı bulgu her 30 sn'de yeniden yazılmaz: yalnız bir önceki turda olmayan olaylar günlüğe gider.
pub struct ShadowReaper {
    env: RealAgentsEnv,
    sessions: SessionsFn,
    log: LogFn,
    misses: Misses,
    last: RefCell<Seen>,
    now_seen: RefCell<Seen>,
}

impl LifecycleEnv for ShadowReaper {
    fn registry(&self) -> &AgentRegistry {
        self.env.registry()
    }
    fn sessions(&self) -> Result<HashSet<String>, String> {
        (self.sessions)()
    }
    fn now(&self) -> f64 {
        AgentsEnv::now(&self.env)
    }
    fn cost_usd(&self, name: &str) -> f64 {
        OnAgentsEnv(&self.env).cost_usd(name)
    }
    fn enabled(&self) -> bool {
        OnAgentsEnv(&self.env).enabled()
    }
    fn diag(&self, event: &str, fields: &[(&str, String)]) {
        let key = (
            event.to_string(),
            fields.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>(),
        );
        let new = !self.last.borrow().contains(&key);
        self.now_seen.borrow_mut().insert(key);
        if new {
            (self.log)(event, fields);
        }
    }
}

impl ShadowReaper {
    pub fn new(env: RealAgentsEnv, sessions: SessionsFn, log: LogFn) -> ShadowReaper {
        ShadowReaper {
            env,
            sessions,
            log,
            misses: Misses::new(),
            last: RefCell::default(),
            now_seen: RefCell::default(),
        }
    }

    /// Python döngüsünün bir adımı (uyku hariç): [`should_reap`] ise gölge `reap`. Bloklayıcı G/Ç (dosya + /proc).
    pub fn tick(&self) -> Option<ReapOutcome> {
        if !should_reap(self) {
            return None;
        }
        let out = reap(self, &NoOps, &self.misses, ReapMode::Shadow);
        *self.last.borrow_mut() = self.now_seen.take();
        Some(out)
    }
}

/// Etkinleştirme dosyası + tek kullanıcı + oturum çekirdeği varsa döngüyü başlatır. Tokio çalışma zamanı içinde çağrılır.
pub fn start(ctx: &RouteCtx) {
    if !ctx.state_dir.join(AGENTS_REAPER_ACTIVATION_FILE).is_file() {
        return;
    }
    let refuse = |why: &str| eprintln!("copsd: ajan reaper gölgesi kapalı: {why}");
    if ctx.multi_user {
        return refuse("yerel uç yetki kancası takılı");
    }
    let svc = match ctx.shared_session_svc() {
        Ok(s) => s,
        Err(why) => return refuse(why),
    };
    let paths = svc.rt.paths().clone();
    let env = crate::agents_hook::real_env(svc.clone(), Box::new(HashSet::new));
    let sessions: SessionsFn = Box::new(move || crate::agents_hook::scan_names(&paths));
    let log: LogFn = Box::new(move |event, fields| {
        let fields: Vec<(&str, serde_json::Value)> = fields
            .iter()
            .map(|(k, v)| (*k, serde_json::Value::from(v.as_str())))
            .collect();
        svc.rt.diag.log(event, &fields);
    });
    let reaper = ShadowReaper::new(env, sessions, log);
    eprintln!("copsd: ajan reaper gölgesi açık (yalnız izler)");
    // Kendi iş parçacığı (Python daemon thread'i gibi): yürütücüyü tutmaz, süreçle birlikte biter.
    let r = std::thread::Builder::new()
        .name("ucli-agents-shadow".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs_f64(REAP_INTERVAL_SECONDS));
            reaper.tick();
        });
    if let Err(e) = r {
        refuse(&e.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cops_providers::real::docs::StateDocStore;
    use cops_providers::real::help::HelpCache;
    use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
    use cops_providers::Paths;
    use cops_state::{Backend, StateDir, StateDocs};
    use std::sync::{Arc, Mutex};

    struct OpenGate;
    impl CostGate for OpenGate {
        fn check_and_reserve(&self, _: &str) -> Result<(), cops_providers::cost::CostRefusal> {
            Ok(())
        }
        fn release(&self, _: &str) {}
    }
    struct NoSearch;
    impl SearchUrl for NoSearch {
        fn search_url(&self, _: &str, _: bool) -> Option<String> {
            None
        }
    }

    type Lines = Arc<Mutex<Vec<String>>>;

    fn reaper(
        dir: &std::path::Path,
        running: Result<Vec<&'static str>, ()>,
    ) -> (ShadowReaper, Lines) {
        let paths = Paths {
            claudeops_dir: dir.join("state").to_string_lossy().into_owned(),
            home: dir.join("home").to_string_lossy().into_owned(),
            repo_dir: dir.to_string_lossy().into_owned(),
        };
        let docs =
            StateDocs::isolated(StateDir::at(&paths.claudeops_dir), Some(Backend::Files), "");
        let deps = RealDeps {
            docs: Arc::new(StateDocStore::new(Arc::new(docs))),
            projects: Arc::new(HomeProjects::new(&paths.home)),
            cost: Arc::new(OpenGate),
            search: Arc::new(NoSearch),
            help: Arc::new(HelpCache::default()),
            panel_port: None,
        };
        let probe = RealProbe::new(
            paths.clone(),
            cops_providers::real::Env::fixed::<String, String>([]),
            deps,
        );
        let env = RealAgentsEnv::new(paths, Arc::new(probe), Box::new(HashSet::new));
        let lines = Lines::default();
        let l = lines.clone();
        let sessions: SessionsFn = Box::new(move || {
            running
                .clone()
                .map(|v| v.into_iter().map(String::from).collect())
                .map_err(|()| "proc".to_string())
        });
        let log: LogFn = Box::new(move |e, f| {
            let f: Vec<&str> = f.iter().map(|(_, v)| v.as_str()).collect();
            l.lock().unwrap().push(format!("{e} {}", f.join(",")));
        });
        (ShadowReaper::new(env, sessions, log), lines)
    }

    fn registry(dir: &std::path::Path) -> std::path::PathBuf {
        let state = dir.join("state");
        std::fs::create_dir_all(state.join("ucli_agent_tokens")).unwrap();
        std::fs::write(state.join("ucli_agent_tokens/dad"), "t").unwrap();
        let file = state.join("ucli_agents.json");
        std::fs::write(
            &file,
            r#"{"parents": {"dad": {}}, "children": {"dad_aj1": {"parent": "dad", "status": "running", "created": 1}}}"#,
        )
        .unwrap();
        file
    }

    #[test]
    fn missing_parent_is_logged_once_and_nothing_is_written() {
        let d = tempfile::tempdir().unwrap();
        let file = registry(d.path());
        let before = std::fs::read(&file).unwrap();
        let (r, lines) = reaper(d.path(), Ok(vec!["dad_aj1"]));
        for _ in 0..4 {
            assert!(r.tick().unwrap().closed.is_empty());
        }
        assert_eq!(
            *lines.lock().unwrap(),
            ["ucli_agents_shadow_parent_closed dad"]
        );
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert!(d.path().join("state/ucli_agent_tokens/dad").is_file());
    }

    #[test]
    fn discovery_failure_and_disabled_setting_report_nothing() {
        let d = tempfile::tempdir().unwrap();
        registry(d.path());
        let (r, lines) = reaper(d.path(), Err(()));
        for _ in 0..3 {
            assert_eq!(r.tick(), Some(ReapOutcome::default()));
        }
        std::fs::write(
            d.path().join("state/settings.json"),
            r#"{"ucli_agents": "off"}"#,
        )
        .unwrap();
        // canlı çocuk varken ayar kapalı olsa da süpürülür; hepsi durunca kapanır
        assert_eq!(r.tick(), Some(ReapOutcome::default()));
        std::fs::write(d.path().join("state/ucli_agents.json"), "{}").unwrap();
        assert_eq!(r.tick(), None);
        assert!(lines.lock().unwrap().is_empty());
    }

    #[test]
    fn parent_closed_shadow_hook_needs_switch_and_only_logs() {
        let d = tempfile::tempdir().unwrap();
        let file = registry(d.path());
        let before = std::fs::read(&file).unwrap();
        let state = d.path().join("state");
        let paths = Paths {
            claudeops_dir: state.to_string_lossy().into_owned(),
            home: d.path().to_string_lossy().into_owned(),
            repo_dir: d.path().to_string_lossy().into_owned(),
        };
        let log = state.join("diag.log").to_string_lossy().into_owned();
        let hook = cops_session_svc::shadow_parent_closed_hook(
            state.clone(),
            paths,
            cops_providers::real::diaglog::DiagLog::new(log.clone()),
        );
        hook("dad");
        assert!(!std::path::Path::new(&log).exists());
        std::fs::write(state.join(AGENTS_REAPER_ACTIVATION_FILE), "").unwrap();
        hook("other");
        assert!(!std::path::Path::new(&log).exists());
        hook("dad");
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.contains("ucli_agents_shadow_parent_closed") && text.contains("dad_aj1"));
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
}
