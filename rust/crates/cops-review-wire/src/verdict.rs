//! `web_steward._review_verdict_reader` gerçek uygulaması (`VerdictReader`): projenin SAHİBİNİN tek çalışan YEREL oturumunun son
//! asistan metni `(oturum adı, metin)`; sahip yok / uzak proje / sıfır ya da birden çok oturum = `None`.
//!
//! Oturum bulma `cops-procscan::find_sessions` (süreç taraması, CPU ölçümü YOK), oturum -> proje eşlemesi `gate::project_for_session`
//! (sahibin dünyası), metin `Live::last_assistant_text` (claude'da transkript SONDAN okunur, baştan ayrıştırma yok).
//! Python `_collect_views` fleet satırlarından da görünüm kurar (süreci bulunamayan ama "running" kayıt boş metinli görünümdür):
//! burada süreci bulunamayan oturum hiç sayılmaz; sonuç `None` ya da boş metin, ikisi de doğrulama uygulamaz (kapalı yön).
use crate::settings::WireCore;
use cops_procscan::{find_sessions, CpuMode};
use cops_providers::Cli;
use cops_review_run::side::VerdictReader;
use cops_state::{StateDir, StateDocs};
use cops_steward_engine::gate::{project_for_session, GateEnv};
use cops_steward_engine::reader::Reader;
use std::collections::HashSet;
use std::sync::Arc;

pub struct WireVerdictReader {
    core: Arc<WireCore>,
}

impl WireVerdictReader {
    pub fn new(core: Arc<WireCore>) -> WireVerdictReader {
        WireVerdictReader { core }
    }
}

impl VerdictReader for WireVerdictReader {
    fn read(&self, project: &str) -> Option<(String, String)> {
        let dir = self.core.dir().to_path_buf();
        let r = Reader::new(&dir);
        let settings = r.settings().ok()?;
        let idx = r.ownership_index(&settings).ok()?;
        let owner = idx.owners.get(project).filter(|o| !o.is_empty())?.clone();
        if idx.hosts.contains_key(project) {
            return None; // uzak proje: yerel oturum yok (v1)
        }
        let cfg = r.config(&settings, &owner).ok()?;
        let projects = r.projects(&owner).ok()?;
        let state = r.state(&owner).unwrap_or_default();
        let world = r.world(&owner, &cfg, &idx, &state, None);
        let docs = StateDocs::new(StateDir::at(&dir));
        let inst = cops_state::instances::Instances::new(&docs);
        let blueprint_of = |n: &str| -> Option<String> {
            inst.get(n)
                .and_then(|j| {
                    j.get("blueprint")
                        .and_then(|b| b.as_str().map(str::to_string))
                })
                .filter(|b| !b.is_empty())
        };
        let none = HashSet::new();
        let env = GateEnv {
            sid: &owner,
            cfg: &cfg,
            role: "",
            world: &world,
            projects: &projects,
            known_hosts: &none,
            fresh_auto: &none,
            fresh_human: &none,
            blueprint_of: &blueprint_of,
            now: 0.0,
        };
        let scan_cfg =
            cops_procscan::Config::for_dirs(std::path::Path::new(self.core_home()), &dir);
        let scan = find_sessions(&scan_cfg, CpuMode::Skip);
        let mine: Vec<_> = scan
            .sessions
            .iter()
            .filter(|s| project_for_session(&env, &s.name).is_some_and(|p| p.name == project))
            .collect();
        let [s] = mine.as_slice() else { return None };
        let text = self.core.with_live(|live| {
            live.last_assistant_text(Cli::parse(&s.cli), &s.cwd, s.sid.as_deref())
        })?;
        Some((s.name.clone(), text))
    }
}

impl WireVerdictReader {
    fn core_home(&self) -> &str {
        self.core.home()
    }
}
