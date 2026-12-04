//! Kompozisyon kökü: spawn yolunun SÜREÇ BAŞINA TEK örnekleri (Python'da modül düzeyi durum). Maliyet defteri
//! (`ucli_cost._RESERVED`, `_CACHE`), SearXNG yöneticisi, `--help` önbelleği, model kaynakları (`ModelSources`:
//! agy/codex/ucli liste önbellekleri), başlık önbelleği (`MetaCache`), tanı günlüğü. Panel/copsd süreci bunu BİR kez
//! kurar ve her spawn'da aynı örneği verir; iki örnek iki ayrı başlatma payı tablosu demektir (tavan aşılabilir).
//!
//! Bağlayan uç (copsd `_start`): [`SpawnRuntime::probe`] + [`SpawnRuntime::launcher`] + [`SpawnRuntime::agy_sids`]
//! (`ProcScan`) ile `SpawnDeps` kurar, [`crate::real::start::start`] çağırır (kilit + spawn + bekleme + pay iadesi), ayar
//! kaydında [`SpawnRuntime::settings_saved`], canlı okumalarda [`SpawnRuntime::clock`] (`Zone::Local`).

use crate::bg_work::{Clock as LiveClock, Zone};
use crate::claude_resume::MetaCache;
use crate::model_sources::ModelSources;
use crate::probe::Paths;
use crate::real::diaglog::DiagLog;
use crate::real::docs::{DocAgySidStore, DocStore};
use crate::real::help::HelpCache;
use crate::real::launch::{GnomeTerminal, SystemClock};
use crate::real::ledger::{file_cost_settings, system_clock, CostLedger, CostSettings};
use crate::real::modelio::RealModelIo;
use crate::real::pathexec;
use crate::real::probe::{HomeProjects, ProjectDirs, RealDeps, RealProbe};
use crate::real::searxng::{ManagedSearch, Provision};
use crate::real::startup_desktop::X11Desktop;
use crate::real::Env;
use crate::spawn_exec::{Launcher, SpawnTmux};
use std::sync::Arc;

/// [`SpawnRuntime::build`] girdileri. Yalnız `paths`, `env`, `python` ve `docs` zorunlu.
pub struct RuntimeParts {
    pub paths: Paths,
    /// Panel sürecinin ortamı (Python `os.environ`).
    pub env: Env,
    /// SearXNG ayrık kurulumunu (`-m claudeops searxng provision`) çalıştıracak, PANEL SERVİSİNİN KENDİ Python'u
    /// (Python'da `sys.executable`; ör. yuhem `py/.venv/bin/python3`, ulak_31 `/usr/bin/python3`).
    pub python: String,
    /// Süreç başına tek belge deposu (rs/state `StateDocs` -> [`crate::real::docs::StateDocStore`]).
    pub docs: Arc<dyn DocStore>,
    /// Panelin loopback portu (`ucli_agents._PANEL_PORT`).
    pub panel_port: Option<u16>,
    /// None = `settings.json` dosyasından ([`file_cost_settings`]; her çağrıda okunur).
    pub cost_settings: Option<CostSettings>,
    /// None = [`DiagLog::from_env`] (aynasız). `db` kipinde çağıran `StateDocStore::diag_mirror`lı günlüğü verir.
    pub diag: Option<DiagLog>,
}

impl RuntimeParts {
    pub fn new(
        paths: Paths,
        env: Env,
        python: impl Into<String>,
        docs: Arc<dyn DocStore>,
    ) -> RuntimeParts {
        RuntimeParts {
            paths,
            env,
            python: python.into(),
            docs,
            panel_port: None,
            cost_settings: None,
            diag: None,
        }
    }
}

pub struct SpawnRuntime {
    pub ledger: Arc<CostLedger>,
    pub search: Arc<ManagedSearch>,
    pub help: Arc<HelpCache>,
    pub models: Arc<ModelSources>,
    pub meta: Arc<MetaCache>,
    pub diag: DiagLog,
    paths: Paths,
    env: Env,
    docs: Arc<dyn DocStore>,
    projects: Arc<dyn ProjectDirs>,
    panel_port: Option<u16>,
    /// Masaüstü yönlendirmesinin okuduğu ayar dosyası (`spawn_desktop`).
    settings_json: String,
}

impl SpawnRuntime {
    /// Süreç başına BİR kez çağrılır.
    pub fn build(parts: RuntimeParts) -> SpawnRuntime {
        let RuntimeParts {
            paths,
            env,
            python,
            docs,
            panel_port,
            cost_settings,
            diag,
        } = parts;
        let diag = diag.unwrap_or_else(|| DiagLog::from_env(&paths, &env));
        let settings = cost_settings.unwrap_or_else(|| file_cost_settings(paths.settings_json()));
        let provision = Provision::python(&python, &paths.repo_dir);
        let sink: Arc<DiagLog> = Arc::new(diag.clone());
        let ledger = {
            let cwd = std::env::current_dir()
                .map_or_else(|_| "/".into(), |p| p.to_string_lossy().into_owned());
            let usage = paths.ucli_usage_dir();
            let own = paths.usage_write_dir(&usage, &|p| pathexec::realpath(p, &cwd));
            CostLedger::new(usage, settings).with_write_dir(own)
        };
        let search = ManagedSearch::new(
            &paths.home,
            &paths.claudeops_dir,
            env.clone(),
            diag.clone(),
            provision,
        );
        let models = ModelSources::new(Arc::new(
            RealModelIo::new(&paths, env.clone(), docs.clone()).with_diag(sink.clone()),
        ));
        SpawnRuntime {
            ledger: Arc::new(ledger),
            search: Arc::new(search),
            help: Arc::new(HelpCache::default().with_diag(sink)),
            models: Arc::new(models),
            meta: Arc::new(MetaCache::default()),
            projects: Arc::new(HomeProjects::new(&paths.home)),
            settings_json: paths.settings_json(),
            diag,
            paths,
            env,
            docs,
            panel_port,
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn env(&self) -> &Env {
        &self.env
    }

    /// Bu örneklerle [`RealDeps`] (hepsi paylaşılan `Arc`).
    pub fn deps(&self) -> RealDeps {
        RealDeps {
            docs: self.docs.clone(),
            projects: self.projects.clone(),
            cost: self.ledger.clone(),
            search: self.search.clone(),
            help: self.help.clone(),
            panel_port: self.panel_port,
        }
    }

    /// Gerçek [`RealProbe`] (panel portu, paylaşılan defter/arama/`--help` önbelleği, ajan defteri reddi bu günlüğe).
    /// Ucuzdur: spawn başına kurulabilir, durumu yukarıdaki paylaşılan örneklerdedir.
    pub fn probe(&self) -> RealProbe {
        RealProbe::new(self.paths.clone(), self.env.clone(), self.deps())
            .with_diag(Arc::new(self.diag.clone()))
    }

    /// Öğrenilen agy kimliği deposu (`ProcScan`ın yazdığı; reddedilen kilit bu günlüğe).
    pub fn agy_sids(&self) -> DocAgySidStore {
        DocAgySidStore::new(&self.paths, self.docs.clone()).with_diag(Arc::new(self.diag.clone()))
    }

    /// Canlı okumaların saati (`Live::clock`): `time.time()` + sürecin yerel dilimi (saat dilimsiz damga Python
    /// `datetime.timestamp()` gibi).
    pub fn clock(&self) -> LiveClock {
        LiveClock {
            now: system_clock()(),
            zone: Zone::Local,
        }
    }

    /// Ayar kaydedildi (`web` ayar kaydı `ucli_cost.invalidate()`): tavan/önbellek süresi hemen yeniden okunur.
    pub fn settings_saved(&self) {
        self.ledger.invalidate();
    }

    /// Başlatma payını geri ver (`ucli_cost.release`); [`crate::real::start`] bunu kendisi yapar, yalnız başka yoldan
    /// başlatıp açılmadığını gören çağıran için.
    pub fn release(&self, session: &str) {
        self.ledger.release(session);
    }

    /// Gerçek pencere, saat ve günlükle [`Launcher`]; tmux uygulayıcısını çağıran verir (`CopsTmux`).
    pub fn launcher(&self, tmux: Arc<dyn SpawnTmux>) -> Launcher {
        Launcher {
            tmux,
            terminal: Arc::new(GnomeTerminal::new(self.env.clone()).with_desktop(
                self.settings_json.clone(),
                Arc::new(X11Desktop::new(self.env.clone())),
            )),
            clock: Arc::new(SystemClock),
            diag: Arc::new(self.diag.clone()),
            parent_env: self.env.vars(),
        }
    }
}
