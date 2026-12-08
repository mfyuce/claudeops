//! C7 `usage_refresh` bağı (`cops_periodic::usage_refresh::Source`): argv/ayrıştırıcı/"giriş yok" metni `cops-providers`tan, güven
//! diyaloğu `cops-ep-session`dan, tmux/ANSI `cops-tmux`tan; API anahtarlıları `api_balance` (`byok.ucli` + `ucli_cost` özeti).
//! Yalıtık durum dizininde orkestratör bu bağın hiçbir yöntemini çağırmaz (`live_dir` = `<HOME>/.claude/claudeops`).
//! Çalıştırılan ikili HER ZAMAN `env`in `PATH`inden çözülmüş yoldur: çözülemeyen çıplak ad koşturulmaz.
use crate::periodic_hooks::NoSpawn;
use cops_ep_session::trust::{self, Trust, TrustIo};
use cops_periodic::api_balance::{self, CurlNet, Net};
use cops_periodic::usage_fresh::{self, Entry};
use cops_periodic::usage_refresh::{Provider, Source, UsageHooks};
use cops_periodic::usage_tui::{self, Pane, Timing, TuiEnv};
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::ledger::{file_cost_settings, CostLedger};
use cops_providers::real::probe::HomeProjects;
use cops_providers::real::{pathexec, Env, RealDeps, RealProbe};
use cops_providers::{Cli, ModelCatalog, Paths, Providers, Settings};
use cops_state::json::{Json, Map};
use cops_state::{StateDir, StateDocs};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Bağın dış dünyası; [`Config::system`] canlı değerler.
pub struct Config {
    pub state_dir: PathBuf,
    pub home: String,
    /// İkili arama (`PATH`) ortamı.
    pub env: Env,
    pub net: Box<dyn Net + Send + Sync>,
    /// `tui.live_dir` yalıtım denetiminin canlı dizinidir.
    pub tui: TuiEnv,
    pub timing: Timing,
    pub fresh_timeout: Duration,
}

impl Config {
    pub fn system(state_dir: &Path, home: &str) -> Config {
        let mut tui = TuiEnv::system(state_dir.to_path_buf());
        tui.live_dir = Path::new(&format!("{home}/.claude/claudeops")).to_path_buf();
        Config {
            state_dir: state_dir.to_path_buf(),
            home: home.to_string(),
            env: Env::process(),
            net: Box::new(CurlNet),
            tui,
            timing: Timing::default(),
            fresh_timeout: usage_fresh::TIMEOUT,
        }
    }

    /// `None`: dizinler UTF-8 değil (iş "bağı yok" der).
    pub fn hooks(mut self) -> Option<UsageHooks> {
        let paths = Paths {
            claudeops_dir: self.state_dir.to_str()?.to_string(),
            home: self.home.clone(),
            // İkili çözümü depo dizinini kullanmaz.
            repo_dir: String::new(),
        };
        self.tui.state_dir = self.state_dir.clone();
        let docs = Arc::new(StateDocs::new(StateDir::at(&self.state_dir)));
        let probe = RealProbe::new(
            paths.clone(),
            self.env.clone(),
            RealDeps {
                docs: Arc::new(StateDocStore::new(docs.clone())),
                projects: Arc::new(HomeProjects::new(&paths.home)),
                cost: Arc::new(NoSpawn),
                search: Arc::new(NoSpawn),
                help: Arc::new(HelpCache::default()),
                panel_port: None,
            },
        );
        let live_dir = self.tui.live_dir.clone();
        let bind = Bind {
            cfg: self,
            paths,
            probe,
            docs,
        };
        Some(UsageHooks::new(Arc::new(bind), live_dir))
    }
}

struct Bind {
    cfg: Config,
    paths: Paths,
    probe: RealProbe,
    docs: Arc<StateDocs>,
}

/// Güven diyaloğu G/Ç'si geçici pane üstünde (Python `trust_dialog.handle(..)` çağrısı, `strip` = kimlik).
struct TrustPane<'a, 'b>(&'a Pane<'b>);

impl TrustIo for TrustPane<'_, '_> {
    fn capture(&self, _: &str) -> Option<String> {
        self.0.capture()
    }
    fn send_key(&self, _: &str, key: &str) -> bool {
        self.0.send_key(key)
    }
    fn send_raw(&self, _: &str, text: &str) -> bool {
        self.0.send_raw(text)
    }
    fn strip(&self, text: &str) -> String {
        text.to_string()
    }
    fn log(&self, event: &str, _: &str) {
        self.0.log(event)
    }
    fn alive(&self) -> bool {
        true
    }
    fn sleep(&self, secs: f64) {
        self.0.sleep(secs)
    }
}

/// `false` = "unregistered" (Yes seçilemedi): okuma iptal.
fn handle_trust(p: &Pane, wait: f64, step: f64) -> bool {
    trust::handle(&TrustPane(p), p.name(), true, wait, step, 3) != Trust::Unregistered
}

fn parser(cli: Cli) -> impl Fn(&str) -> Option<Vec<Entry>> {
    move |text| {
        cli.parse_fresh_usage(text).map(|v| {
            v.into_iter()
                .map(|e| (e.label, e.percent, e.detail))
                .collect()
        })
    }
}

impl Bind {
    /// `argv[0]` yerine `PATH`ten çözülmüş yol; çözülemezse `None` (koşturulmaz).
    fn resolve(&self, argv: Option<&Vec<String>>) -> Option<Vec<String>> {
        let mut argv = argv?.clone();
        let first = argv.first_mut()?;
        *first = pathexec::which(&self.cfg.env, first)?;
        Some(argv)
    }

    /// `ucli_cost.state()`.
    fn cost_state(&self) -> Option<Json> {
        let base = self.paths.ucli_usage_dir();
        let cwd: String =
            std::env::current_dir().map_or_else(|_| "/".into(), |p| p.to_string_lossy().into());
        let own = self
            .paths
            .usage_write_dir(&base, &|p| pathexec::realpath(p, &cwd));
        let ledger = CostLedger::new(base, file_cost_settings(self.paths.settings_json()))
            .with_write_dir(own);
        Json::parse(&ledger.state(cops_state::now(), true).to_string()).ok()
    }
}

impl Source for Bind {
    fn providers(&self) -> Vec<Provider> {
        // Ayar her koşuda taze okunur (Python `load_settings`).
        let settings = Settings::from_json(
            &std::fs::read_to_string(self.paths.settings_json()).unwrap_or_default(),
        );
        let catalog = ModelCatalog::default();
        let providers = Providers {
            settings: &settings,
            catalog: &catalog,
            paths: &self.paths,
            probe: &self.probe,
        };
        Cli::ALL
            .into_iter()
            .map(|cli| Provider {
                name: cli.name().to_string(),
                has_usage: cli.usage_command().is_some(),
                fresh_argv: providers.usage_fresh_argv(cli),
                tui_argv: providers.usage_fresh_tui_argv(cli),
            })
            .collect()
    }

    fn fresh(&self, p: &Provider) -> Option<Json> {
        let cli = Cli::parse(&p.name);
        let parse = parser(cli);
        let auth = |text: &str| cli.usage_auth_missing(text);
        let reader = usage_fresh::Reader {
            argv: self.resolve(p.fresh_argv.as_ref())?,
            parse: &parse,
            auth_missing: &auth,
            strip_ansi: &cops_tmux::strip_ansi,
        };
        let transcripts = Path::new(&self.cfg.home).join(".claude/projects/-tmp");
        usage_fresh::read(
            &reader,
            self.cfg.fresh_timeout,
            &transcripts,
            cops_state::now(),
        )
    }

    fn tui(&self, p: &Provider) -> Option<Json> {
        let cli = Cli::parse(&p.name);
        let parse = parser(cli);
        let reader = usage_tui::Reader {
            name: cli.name(),
            argv: self.resolve(p.tui_argv.as_ref())?,
            command: cli.usage_command(),
            parse: &parse,
            is_trust_dialog: &trust::is_trust_dialog,
            handle_trust: &handle_trust,
        };
        usage_tui::run_once(&reader, &self.cfg.tui, &self.cfg.timing, &|event, data| {
            self.docs.diag_log_with(event, data)
        })
    }

    fn installed(&self, program: &str) -> bool {
        pathexec::which(&self.cfg.env, program).is_some()
    }

    fn api(&self) -> Result<Map, String> {
        let settings = cops_state::settings::load(&StateDir::at(&self.cfg.state_dir));
        // `(byok or {}).get("ucli") or {}`; doğru değerli sözlük olmayan = Python istisnası (satır yok).
        let byok = match settings.get("byok").and_then(|b| b.get("ucli")) {
            Some(Json::Object(m)) => m.clone(),
            Some(x) if x.truthy() => return Err("byok.ucli sözlük değil".into()),
            _ => Map::new(),
        };
        api_balance::collect(&byok, self.cost_state().as_ref(), self.cfg.net.as_ref())
    }
}
