//! `LiveFacts`: çalışan YEREL oturumların süreç/transkript olguları (`web_steward._collect_views` L1559-1612), SALT OKUMA.
//! Oturum bulma `cops-procscan`, sağlayıcı okumaları `cops-providers::Live`, ekran `cops-tmux` (yalnız `capture-pane`),
//! altı ilkel [`crate::facts`]. Her okuma Python'daki `except Exception` yedeğiyle aynı değere düşer.
use crate::facts;
use crate::views::LocalFacts;
use cops_procscan::procfs::ProcFs;
use cops_procscan::status::Probe;
use cops_procscan::{find_sessions, Config, CpuMode, Session};
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::cost::CostRefusal;
use cops_providers::live::Live;
use cops_providers::probe::Paths;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::probe::{CostGate, HomeProjects, SearchUrl};
use cops_providers::real::{Env, RealDeps, RealProbe};
use cops_providers::settings::Settings;
use cops_providers::Cli;
use cops_state::{StateDir, StateDocs};
use cops_steward_core::consts_gen::SUBAGENT_QUIET_SECONDS;
use cops_tmux::Tmux;
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::sync::Arc;

type Doc = Map<String, Value>;

struct NoSpawn;
impl CostGate for NoSpawn {
    fn check_and_reserve(&self, _: &str) -> Result<(), CostRefusal> {
        Err(CostRefusal::Unverifiable("salt okuma".into()))
    }
    fn release(&self, _: &str) {}
}
impl SearchUrl for NoSpawn {
    fn search_url(&self, _: &str, _: bool) -> Option<String> {
        None
    }
}

pub struct LiveFacts {
    cfg: Config,
    paths: Paths,
    probe: RealProbe,
    settings: Settings,
    procs: ProcFs,
    ancestry: Probe,
    tmux: Tmux,
}

impl LiveFacts {
    /// `home`/`state_dir` = `$HOME` ve claudeops durum dizini (`cfg` ile tutarlı).
    pub fn new(cfg: Config, home: &str, state_dir: &str, tmux: Tmux) -> LiveFacts {
        let paths = Paths {
            claudeops_dir: state_dir.to_string(),
            home: home.to_string(),
            repo_dir: String::new(),
        };
        let docs = Arc::new(StateDocs::new(StateDir::at(state_dir)).into_read_only());
        let probe = RealProbe::new(
            paths.clone(),
            Env::process(),
            RealDeps {
                docs: Arc::new(StateDocStore::new(docs)),
                projects: Arc::new(HomeProjects::new(home)),
                cost: Arc::new(NoSpawn),
                search: Arc::new(NoSpawn),
                help: Arc::new(HelpCache::default()),
                panel_port: None,
            },
        )
        .with_proc_root(cfg.proc_root.to_string_lossy().into_owned());
        let settings = Settings::from_json(
            &std::fs::read_to_string(paths.settings_json()).unwrap_or_default(),
        );
        LiveFacts {
            procs: ProcFs::new(&cfg.proc_root, cfg.uid),
            ancestry: Probe::new(&cfg),
            cfg,
            paths,
            probe,
            settings,
            tmux,
        }
    }

    /// Dışarıdan (`realports_handover`) `Live` bağlamı: aynı gerçek parçalar, tek kopya.
    pub fn with_live<R>(&self, now: f64, f: impl FnOnce(&Live<'_>) -> R) -> R {
        f(&self.live(now))
    }

    /// `RealHandoverIo` için üç gerçek parça.
    pub fn refs(&self) -> cops_session_svc::handover_io::LiveRefs<'_> {
        cops_session_svc::handover_io::LiveRefs {
            paths: &self.paths,
            settings: &self.settings,
            probe: &self.probe,
        }
    }

    pub fn scan_config(&self) -> &Config {
        &self.cfg
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn live(&self, now: f64) -> Live<'_> {
        Live {
            settings: &self.settings,
            paths: &self.paths,
            probe: &self.probe,
            clock: Clock {
                now,
                zone: Zone::Local,
            },
        }
    }

    /// Satırlardaki ÇALIŞAN yerel oturumların olguları (ad -> olgu). Taranamayan oturum atlanır (görünüm varsayılanda kalır).
    pub fn facts(&self, rows: &[Doc], now: f64) -> IndexMap<String, LocalFacts> {
        let scan = find_sessions(&self.cfg, CpuMode::Skip);
        let by_name: IndexMap<&str, &Session> =
            scan.sessions.iter().map(|s| (s.name.as_str(), s)).collect();
        let mut out = IndexMap::new();
        for r in rows {
            let name = r.get("name").and_then(Value::as_str).unwrap_or("");
            if !r.get("running").is_some_and(cops_steward_core::pyc::truthy) {
                continue;
            }
            if let Some(s) = by_name.get(name) {
                out.insert(name.to_string(), self.one(s, now));
            }
        }
        out
    }

    /// py `_idle_confirmed_of(now)(name)`: yerel claude oturumunun KENDİ süreç kaydı `idle`, kendi transkriptinde
    /// `MANUAL_HOLD_ASK_SECONDS`ten eski sahip girdisi var ve açık diyalog yok. Bilinmeyen = `false`.
    pub fn idle_confirmed(&self, name: &str, now: f64) -> bool {
        let scan = find_sessions(&self.cfg, CpuMode::Skip);
        let Some(s) = scan.sessions.iter().find(|s| s.name == name) else {
            return false;
        };
        if s.cli != "claude" {
            return false;
        }
        let live = self.live(now);
        let Some(current) = live
            .session_file_sid(i64::from(s.pid))
            .filter(|c| !c.is_empty())
        else {
            return false;
        };
        if live.session_record_status(Some(&current)).as_deref() != Some("idle") {
            return false;
        }
        let mut convs: Vec<String> = vec![current.clone()];
        if let Some(x) = s.sid.as_deref().filter(|x| !x.is_empty() && *x != current) {
            convs.push(x.to_string());
        }
        let mut last = 0.0_f64;
        for conv in &convs {
            let path = live.jsonl_path_for(&s.cwd, Some(conv));
            let lines = live.tail_lines(path.as_deref());
            let (open, at) = facts::dialog_state(lines.iter().map(String::as_str));
            if open || (*conv == current && at <= 0.0) {
                return false;
            }
            last = last.max(at);
        }
        now - last >= cops_steward_core::consts_gen::MANUAL_HOLD_ASK_SECONDS as f64
    }

    /// py `_live_ho_done` konuşma kimliği: sürecin KENDİ kaydındaki konuşma, yalnız kayıt `idle` iken (kabuk açık `shell` de değil).
    /// Kayıt yok/doğrulanamıyor = `None`.
    pub fn idle_own_sid(&self, pid: u32, now: f64) -> Option<String> {
        let live = self.live(now);
        let sid = live
            .session_file_sid(i64::from(pid))
            .filter(|c| !c.is_empty())?;
        (live.session_record_status(Some(&sid)).as_deref() == Some("idle")).then_some(sid)
    }

    /// Oturumda tur sürüyor mu: claude'un KENDİ süreç kaydı (`busy`/`idle`/`shell`); kayıt yoksa ya da başka CLI'de ekran.
    pub fn busy(&self, s: &crate::localsess::LocalSess, now: f64) -> bool {
        let cli = Cli::parse(&s.cli);
        let live = self.live(now);
        if s.cli == "claude" {
            let status = live
                .session_file_sid(i64::from(s.pid))
                .filter(|c| !c.is_empty())
                .and_then(|c| live.session_record_status(Some(&c)));
            match status.as_deref() {
                Some("busy") => return true,
                Some("idle" | "shell") => return false,
                _ => {}
            }
        } else if let Some(b) = live.live_busy(cli, &s.cwd, s.sid.as_deref()) {
            return b;
        }
        let screen = self.tmux.capture_plain(&s.name, 20).unwrap_or_default();
        cli.screen_busy(&screen)
    }

    /// py `_shell_only_stale(cli, sid)`.
    pub fn shell_only_stale(&self, s: &crate::localsess::LocalSess, now: f64) -> bool {
        s.cli == "claude" && self.live(now).shell_only_stale(s.sid.as_deref(), now)
    }

    /// py `subagent_active_for(cwd, sid, name=, cli=)`: ekran/transkript arka plan işi ya da (claude) taze alt ajan transkripti.
    pub fn background_active(
        &self,
        name: &str,
        cli: &str,
        cwd: &str,
        sid: Option<&str>,
        now: f64,
    ) -> bool {
        let screen = self.tmux.capture_plain(name, 20).unwrap_or_default();
        self.live(now)
            .background_work(Cli::parse(cli), &screen, cwd, sid)
            .unwrap_or(0)
            > 0
            || (cli == "claude"
                && cops_procscan::transcript::jsonl_path_for(&self.cfg, cwd, sid).is_some_and(
                    |p| {
                        facts::subagent_dir_active(
                            &p.to_string_lossy(),
                            now,
                            SUBAGENT_QUIET_SECONDS,
                        )
                    },
                ))
    }

    #[allow(clippy::field_reassign_with_default)]
    fn one(&self, s: &Session, now: f64) -> LocalFacts {
        let live = self.live(now);
        let cli = Cli::parse(&s.cli);
        let sid = s.sid.as_deref();
        let mut f = LocalFacts::default();
        f.last_assistant = live
            .last_exchange(cli, &s.cwd, sid)
            .and_then(|e| e.assistant.as_str().map(str::to_string))
            .unwrap_or_default();
        f.last_activity = live
            .last_request_epoch(cli, &s.cwd, sid, Some(i64::from(s.pid)))
            .unwrap_or(0.0);
        let jsonl = cops_procscan::transcript::jsonl_path_for(&self.cfg, &s.cwd, sid);
        match s.cli.as_str() {
            "claude" => {
                f.context_tokens = sid
                    .filter(|x| !x.is_empty())
                    .and(jsonl.as_deref())
                    .and_then(facts::context_tokens)
            }
            "ucli" => f.context_tokens = live.live_context(cli, &s.cwd, sid),
            _ => {}
        }
        if s.cli == "claude" {
            let (waiting, since) = cops_procscan::owner_dialog::session_waiting(&self.cfg, s.pid);
            let path = jsonl.as_ref().map(|p| p.to_string_lossy().into_owned());
            let lines = live.tail_lines(path.as_deref());
            let (open, last) = facts::dialog_state(lines.iter().map(String::as_str));
            f.question_open = facts::question_open(open, &waiting);
            f.owner_input_at = last;
            f.waiting_for = waiting;
            f.waiting_since = since;
        }
        f.subagent_active = self.background_active(&s.name, &s.cli, &s.cwd, sid, now);
        f.shell_only_stale = s.cli == "claude"
            && sid.is_some_and(|x| !x.is_empty())
            && live.shell_only_stale(sid, now);
        f.started_at = self.ancestry.started_at(s.pid).unwrap_or(0.0);
        if s.cli == "ucli" {
            let st =
                live.read_status_file(&s.cwd, sid.filter(|x| !x.is_empty()).unwrap_or(&s.name));
            f.idle_since = facts::ucli_idle_since(st.as_ref().map(|p| p.to_value()).as_ref());
            let argv = self
                .procs
                .own(s.pid)
                .and_then(|p| p.try_cmdline().ok())
                .unwrap_or_default();
            f.cache_ttl = facts::ucli_cache_ttl(&argv, self.settings.ucli_cost_config().cache_ttl);
        }
        f
    }
}

impl crate::localsess::Local for LiveFacts {
    fn session(&mut self, name: &str) -> Option<crate::localsess::LocalSess> {
        find_sessions(&self.cfg, CpuMode::Skip)
            .sessions
            .into_iter()
            .find(|s| s.name == name)
            .map(|s| crate::localsess::LocalSess {
                name: s.name,
                cli: s.cli,
                cwd: s.cwd,
                sid: s.sid,
                pid: s.pid,
            })
    }
    fn tmux_backed(&mut self, pid: u32) -> bool {
        self.tmux.is_tmux_backed(pid)
    }
    fn pane_ansi(&mut self, name: &str) -> Option<String> {
        self.tmux.snapshot(name).ok().map(|s| s.text)
    }
    fn capture_plain(&mut self, name: &str) -> Option<String> {
        self.tmux.capture_plain(name, 2000).ok()
    }
    fn capture_ansi(&mut self, name: &str) -> Option<String> {
        self.tmux.capture(name, 2000).ok()
    }
    fn send_raw(&mut self, name: &str, data: &str) -> bool {
        self.tmux
            .send_raw(name, data, cops_tmux::MaskGuard::RefuseMasked)
            .is_ok()
    }
    fn send_text(&mut self, name: &str, text: &str, settle_secs: f64) -> bool {
        self.tmux
            .send_text(
                name,
                text,
                std::time::Duration::from_secs_f64(settle_secs),
                cops_tmux::MaskGuard::RefuseMasked,
            )
            .is_ok()
    }
    fn open_dialog_reason(&mut self, s: &crate::localsess::LocalSess) -> String {
        cops_procscan::owner_dialog::open_dialog_reason(
            &self.cfg,
            &s.cli,
            &s.cwd,
            s.sid.as_deref(),
            s.pid,
        )
    }
}
