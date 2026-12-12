//! `py/claudeops/orch_store.py`: koşu (`runs/<id>.json`) ve taslak (`draft.json`) kalıcılığı. Belge adı = durum dizinine
//! göre yol (`orchestration/runs/<id>`), `orchestration/` öneki DB-hazır (Python `DB_READY_PREFIXES`). Kimsenin çağırmadığı
//! kütüphane; `list_runs` dizin listelemesi dosya aynasına bağlıdır (Python aynı).

use cops_state::fsutil::write_corrupt_copy;
use cops_state::statedocs::{StateDocs, WriteError};
use cops_state::{Json, Map, StateDir};
use std::path::{Path, PathBuf};

pub struct OrchStore<'a> {
    pub docs: &'a StateDocs,
    pub dir: &'a StateDir,
}

/// Python `_run_path` güvenlik denetimi (`/`, `\`, `..`, NUL, boş).
pub fn safe_run_id(run_id: &str) -> bool {
    !(run_id.is_empty()
        || run_id.contains('/')
        || run_id.contains('\\')
        || run_id.contains("..")
        || run_id.contains('\0'))
}

impl OrchStore<'_> {
    pub fn orch_dir(&self) -> PathBuf {
        self.dir.join("orchestration")
    }
    pub fn runs_dir(&self) -> PathBuf {
        self.orch_dir().join("runs")
    }
    pub fn draft_path(&self) -> PathBuf {
        self.orch_dir().join("draft.json")
    }

    pub fn run_path(&self, run_id: &str) -> Option<PathBuf> {
        safe_run_id(run_id).then(|| self.runs_dir().join(format!("{run_id}.json")))
    }

    /// `_keep_corrupt`: bozuk belgenin 0600 kopyası `<yol>.corrupt`; hata yutulur.
    fn keep_corrupt(path: &Path) {
        if let Ok(raw) = std::fs::read(path) {
            let mut p = path.as_os_str().to_owned();
            p.push(".corrupt");
            let _ = write_corrupt_copy(Path::new(&p), &raw);
        }
    }

    /// `_load_json(path, default)`.
    fn load_json(&self, path: &Path) -> Option<Json> {
        let name = self.docs.name_for(path);
        self.docs
            .read_with(&name, path, true, Some(&Self::keep_corrupt))
            .into_option()
    }

    fn write_json(&self, path: &Path, obj: &Json) -> Result<(), WriteError> {
        let name = self.docs.name_for(path);
        self.docs.write(&name, path, obj, Some(0o600)).map(|_| ())
    }

    /// `save_run(dict)`: `id` metin ve güvenli olmalı, yoksa `Err("invalid run id: ...")`.
    pub fn save_run(&self, run: &Json) -> Result<(), String> {
        let rid = run.get("id");
        let path = match rid {
            Some(Json::Str(s)) => self.run_path(s),
            _ => None,
        };
        let Some(path) = path else {
            return Err(format!(
                "invalid run id: {}",
                cops_state::pycompat::repr(rid.unwrap_or(&Json::Null))
            ));
        };
        self.write_json(&path, run).map_err(|e| e.to_string())
    }

    /// `load_run`: nesne değilse `None`.
    pub fn load_run(&self, run_id: &str) -> Option<Json> {
        let path = self.run_path(run_id)?;
        self.load_json(&path)
            .filter(|v| matches!(v, Json::Object(_)))
    }

    /// `list_runs(limit)`: dosya adına göre azalan sıra, yalnız `.json`, nesne olanlar, en çok `limit`.
    pub fn list_runs(&self, limit: usize) -> Vec<Json> {
        let Ok(rd) = std::fs::read_dir(self.runs_dir()) else {
            return vec![];
        };
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort_by(|a, b| b.cmp(a));
        let mut out = Vec::new();
        for n in names {
            if !n.ends_with(".json") {
                continue;
            }
            if let Some(v) = self.load_json(&self.runs_dir().join(&n)) {
                if matches!(v, Json::Object(_)) {
                    out.push(v);
                }
            }
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    pub fn save_draft(&self, participants: &[Json]) -> Result<(), String> {
        let mut m = Map::new();
        m.insert("participants".into(), Json::Array(participants.to_vec()));
        self.write_json(&self.draft_path(), &Json::Object(m))
            .map_err(|e| e.to_string())
    }

    /// `load_draft`: `participants` liste değilse boş.
    pub fn load_draft(&self) -> Vec<Json> {
        match self.load_json(&self.draft_path()) {
            Some(Json::Object(m)) => match m.get("participants") {
                Some(Json::Array(a)) => a.clone(),
                _ => vec![],
            },
            _ => vec![],
        }
    }

    /// `run_dir`: geçersiz kimlik `Err("geçersiz run_id: ...")`; dosya sistemine dokunmaz.
    pub fn run_dir(&self, run_id: &str) -> Result<PathBuf, String> {
        if !safe_run_id(run_id) {
            return Err(format!(
                "geçersiz run_id: {}",
                cops_state::pycompat::repr_str(run_id)
            ));
        }
        Ok(self.runs_dir().join(run_id))
    }
}
