//! `RemoteOwnership` ve `RemoteQuestions` gerçek uygulamaları (docs/rs-c9.md bağlama listesi 7). Python karşılıkları:
//! `web_review.ownership()` (`sw.ownership_index(steward_ids())`, hata = boş indeks), `sw.load_projects(sid).get(ad)`,
//! `steward_config(sid).lang`, `sw.load_questions`, `sw.add_question(.., source="reviewer-where", options=..)`,
//! `sw.upsert_project(.., review_where="ask")` ve `set_notifier` bildiricisi.
pub mod front;
pub mod remote_io;
pub mod settings;
pub mod tickhost;
pub mod verdict;

pub use front::{http_cfg, tick_cfg, SharedNotifier, WireFront, WireHttpHost};
pub use remote_io::RealRemoteReviewIo;
pub use settings::{WireAgyEffort, WireCore, WireQuota, WireSettings};
pub use verdict::WireVerdictReader;
pub use tickhost::{copilot_reset_at, log_event_at, usage_provider, WireTickHost};

use cops_review_run::remote::ops::{
    OwnIndex, RemoteOwnership, RemoteProject, RemoteQuestion, RemoteQuestions,
};
use cops_steward_core::store::Ask;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::storewrite::{urandom_hex, StoreWriter};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Durum dizini (`CLAUDEOPS_DIR`) üzerinden sahiplik + proje kayıtları.
pub struct StewardOwnership {
    dir: PathBuf,
}

impl StewardOwnership {
    pub fn new(dir: &Path) -> StewardOwnership {
        StewardOwnership {
            dir: dir.to_path_buf(),
        }
    }
}

impl RemoteOwnership for StewardOwnership {
    fn index(&self) -> OwnIndex {
        let r = Reader::new(&self.dir);
        let Ok(s) = r.settings() else {
            return OwnIndex::default();
        };
        let Ok(i) = r.ownership_index(&s) else {
            return OwnIndex::default();
        };
        OwnIndex {
            owners: i.owners.into_iter().collect(),
            hosts: i.hosts.into_iter().collect(),
        }
    }

    fn project(&self, sid: &str, name: &str) -> Option<RemoteProject> {
        let p = Reader::new(&self.dir)
            .projects(sid)
            .ok()?
            .get(name)
            .cloned()?;
        Some(RemoteProject {
            review_where: p.review_where,
            local_path: p.local_path,
            host: p.host,
        })
    }

    fn lang(&self, sid: &str) -> String {
        let r = Reader::new(&self.dir);
        r.settings()
            .and_then(|s| r.config(&s, sid))
            .map(|c| c.lang)
            .ok()
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| "tr".into())
    }
}

/// Bildirici (`set_notifier`): `(sid, soru)`; bağlı değilse hiçbir şey.
pub type Notifier = Box<dyn Fn(&str, &RemoteQuestion) + Send + Sync>;

/// Soru deposu (`questions.json` + `projects.json`; dual/db kipine `StateDocs` uyar).
pub struct StewardQuestions {
    dir: PathBuf,
    notifier: Option<Notifier>,
}

impl StewardQuestions {
    pub fn new(dir: &Path) -> StewardQuestions {
        StewardQuestions {
            dir: dir.to_path_buf(),
            notifier: None,
        }
    }

    pub fn with_notifier(mut self, n: Notifier) -> StewardQuestions {
        self.notifier = Some(n);
        self
    }
}

fn rq(q: &cops_steward_core::types::Question) -> RemoteQuestion {
    RemoteQuestion {
        id: q.id.clone(),
        project: q.project.clone(),
        status: q.status.clone(),
        created_at: q.created_at,
        source: q.source.clone(),
    }
}

impl RemoteQuestions for StewardQuestions {
    fn load(&self, sid: &str) -> Result<Vec<RemoteQuestion>, String> {
        Ok(Reader::new(&self.dir)
            .questions(sid)?
            .iter()
            .map(rq)
            .collect())
    }

    fn add(
        &self,
        sid: &str,
        project: &str,
        text: &str,
        options: &[&str],
    ) -> Result<RemoteQuestion, String> {
        let w = StoreWriter::new(&self.dir, sid);
        let opts = json!(options);
        let ask = Ask {
            project,
            text,
            source: cops_review_run::remote::ops::ASK_SOURCE,
            options: &opts,
            routine: false,
            detail: "",
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        let (q, _kind) = w.add_question_ex(ask, now, &mut urandom_hex)?;
        Ok(rq(&q))
    }

    fn mark_asked(&self, sid: &str, project: &str) -> Result<(), String> {
        let w = StoreWriter::new(&self.dir, sid);
        let mut f = Map::new();
        f.insert("review_where".into(), Value::from("ask"));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        w.upsert_project_fields(project, f, now)
    }

    fn notify(&self, sid: &str, q: &RemoteQuestion) {
        if let Some(n) = &self.notifier {
            n(sid, q);
        }
    }
}
