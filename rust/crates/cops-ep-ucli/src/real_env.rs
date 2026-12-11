//! [`UcliEnv`]in GERÇEK uygulaması: `cops-providers` okuyucuları (onay defteri, `checks` kaydı, model kaynakları, ucli
//! sohbet dizinleri) ve `cops-state` oturum kayıtları. Hiçbir şey yazmaz. Ağ/alt süreç [`ModelSources`]in `ModelIo`sundadır
//! (testte sahte).

use crate::{to_py, Raised, UcliEnv};
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::pyjson::Py;
use cops_providers::real::approval::{ApprovalStore, INDEX_MAX_BYTES};
use cops_providers::real::{checks, fsio, pathexec};
use cops_providers::settings::Settings;
use cops_providers::ucli::{self, InstructionsCheck};
use cops_providers::{approval, ChatTurn, Live, LiveProbe, ModelSources, Paths};
use cops_state::instances::Instances;
use cops_state::StateDocs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

type SettingsFn = Box<dyn Fn() -> Settings + Send + Sync>;

/// Mod dosyası okuma sınırı (Python sınırsız).
const MODE_FILE_MAX_BYTES: u64 = 8 * 1024 * 1024;

pub struct RealUcliEnv {
    paths: Paths,
    settings: SettingsFn,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
    probe: Arc<dyn LiveProbe + Send + Sync>,
    models: Arc<ModelSources>,
    docs: Arc<StateDocs>,
    approvals: ApprovalStore,
}

fn wall_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

impl RealUcliEnv {
    /// `models`: süreç başına TEK [`ModelSources`] (önbellek süreç geneline aittir). `docs`: oturum kayıtlarının
    /// (`instances`) belge deposu.
    pub fn new(
        paths: Paths,
        probe: Arc<dyn LiveProbe + Send + Sync>,
        models: Arc<ModelSources>,
        docs: Arc<StateDocs>,
    ) -> RealUcliEnv {
        let path = paths.settings_json();
        RealUcliEnv {
            approvals: ApprovalStore::new(&paths),
            settings: Box::new(move || {
                Settings::from_json(&std::fs::read_to_string(&path).unwrap_or_default())
            }),
            clock: Box::new(wall_now),
            paths,
            probe,
            models,
            docs,
        }
    }

    pub fn with_clock(mut self, f: impl Fn() -> f64 + Send + Sync + 'static) -> RealUcliEnv {
        self.clock = Box::new(f);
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

    fn process_cwd() -> String {
        std::env::current_dir().map_or_else(|_| "/".into(), |p| p.to_string_lossy().into_owned())
    }
}

impl UcliEnv for RealUcliEnv {
    fn settings(&self) -> Settings {
        (self.settings)()
    }

    fn now(&self) -> f64 {
        (self.clock)()
    }

    fn service_models(&self, settings: &Settings, service: &str, key: &str) -> Vec<String> {
        self.models.service_models(settings, service, key)
    }

    fn instructions_check(&self, cwd: &str) -> InstructionsCheck {
        ucli::instructions_check(&*self.probe, cwd)
    }

    fn approval_index(&self) -> Vec<(String, Py)> {
        fsio::read_bytes(&self.approvals.index_path(), INDEX_MAX_BYTES)
            .and_then(|raw| approval::parse_index(&raw))
            .unwrap_or_default()
    }

    fn approval_pending(&self, run_key: &str, now: f64) -> Vec<Py> {
        self.approvals.pending(run_key, Some(now))
    }

    fn load_checks(&self) -> Result<Py, String> {
        let path = checks::registry_path(&self.paths.ucli_checks_root(), "")?;
        checks::load_registry(&path)
    }

    fn instance(&self, name: &str) -> Option<Py> {
        Instances::new(&self.docs).get(name).as_ref().map(to_py)
    }

    fn state_dir_for(&self, cwd: &str) -> String {
        let proc_cwd = Self::process_cwd();
        let realpath = |p: &str| pathexec::realpath(p, &proc_cwd);
        let root = self.paths.ucli_state_write_root(&realpath);
        ucli::state_dir_for(&root, &realpath(cwd))
    }

    fn read_mode_file(&self, path: &str) -> Option<Vec<u8>> {
        // `open(path)`: bağlantı izlenir; normal dosya dışı (FIFO bloklamasın) okunamaz sayılır
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MODE_FILE_MAX_BYTES {
            return None;
        }
        let mut data = Vec::new();
        file.take(MODE_FILE_MAX_BYTES + 1)
            .read_to_end(&mut data)
            .ok()?;
        (data.len() as u64 <= MODE_FILE_MAX_BYTES).then_some(data)
    }

    fn is_dir(&self, path: &str) -> bool {
        !path.contains('\0') && std::path::Path::new(path).is_dir()
    }

    fn list_chat_sessions(&self, cwd: &str) -> Result<Vec<String>, Raised> {
        let settings = self.settings();
        let dirs = self.live(&settings).chat_session_dirs(cwd);
        // `glob.glob(d/*.jsonl)`: gizli ad (`.` ile başlayan) eşleşmez; dizin okuma sırası korunur (eşit zamanda
        // sıralama kararlıdır, `sort(reverse=True)` gibi)
        let mut found: Vec<(f64, String)> = Vec::new();
        for d in &dirs {
            let Ok(entries) = std::fs::read_dir(d) else {
                continue;
            };
            for entry in entries.flatten() {
                let file = entry.file_name();
                let Some(file) = file.to_str() else {
                    continue;
                };
                let Some(stem) = file.strip_suffix(".jsonl") else {
                    continue;
                };
                if file.starts_with('.') {
                    continue;
                }
                let meta = std::fs::metadata(entry.path())
                    .map_err(|e| Raised(cops_providers::real::oserr::class_name(&e).to_string()))?;
                let mtime = meta.mtime() as f64 + meta.mtime_nsec() as f64 * 1e-9;
                found.push((mtime, stem.to_string()));
            }
        }
        found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut names: Vec<String> = Vec::new();
        for (_, n) in found {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        Ok(names)
    }

    fn chat_history(&self, cwd: &str, session: &str) -> Option<Vec<ChatTurn>> {
        let settings = self.settings();
        self.live(&settings).read_chat_history(cwd, session)
    }
}
