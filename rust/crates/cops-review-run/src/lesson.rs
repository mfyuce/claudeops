//! `_write_lesson` (Python `web_review.py` 1459): Evren modeli review'u bitiremeyince ucli dersi `<kök>/ucli-lessons.md`ye eklenir.
//! `cops-steward-core`a BAĞLANMAZ (docs/rs-c9.md §4): `prune_lessons` burada küçük bir kopya (Python `steward_lessons`).
use crate::env::ReviewEnv;
use crate::text::tail;
use cops_review_core::targets::ReviewTarget;
use cops_state::fsutil::{atomic_write_text, FileLock};
use cops_state::json::Json;
use std::io::Write;
use std::path::Path;

pub const LESSONS_FILE: &str = "ucli-lessons.md";
pub const AUTO_TAG: &str = "- [otomatik] ";
/// `steward_lessons.FILE_MAX`.
pub const FILE_MAX: usize = 200;

/// `prune_lessons(text, keep)`: yalnız SON `keep` `AUTO_TAG` satırı kalır; öteki satırlar olduğu gibi.
pub fn prune_lessons(text: &str, keep: usize) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let auto: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with(AUTO_TAG))
        .map(|(i, _)| i)
        .collect();
    if keep == 0 || auto.len() <= keep {
        return text.to_string();
    }
    let drop: std::collections::BTreeSet<usize> =
        auto[..auto.len() - keep].iter().copied().collect();
    lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !drop.contains(i))
        .map(|(_, l)| *l)
        .collect()
}

/// Ders satırı (`ts` = `%Y-%m-%d %H:%M` yerel).
pub fn lesson_line(
    ts: &str,
    project: &str,
    model: &str,
    status: &str,
    error: &str,
    learned: &[String],
) -> String {
    format!(
        "- [otomatik] {ts} proje={project} model={model} durum={status} hata={}: ucli bu model/proje çiftinde review'u bitiremedi; nedenini araştır, TODO/TBD yap, düzelt.\n",
        tail(error, learned)
    )
}

/// Dersi yazar (eşzamanlı işler için `<dosya>.lock` altında ekle + kırp); her hata yutulur (Python `except Exception: pass`).
pub fn write_lesson(
    env: &dyn ReviewEnv,
    root: &str,
    project: &str,
    target: &ReviewTarget,
    status: &str,
    error: &str,
    learned: &[String],
) {
    let go = || -> std::io::Result<()> {
        let ts = crate::outcome::local_minute(env.now());
        let line = lesson_line(&ts, project, &target.model, status, error, learned);
        let path = format!("{root}/{LESSONS_FILE}");
        let _g = FileLock::acquire(Path::new(&path))?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?
            .write_all(line.as_bytes())?;
        if let Ok(b) = std::fs::read(&path) {
            let cur = String::from_utf8_lossy(&b).into_owned();
            let pruned = prune_lessons(&cur, FILE_MAX);
            if pruned != cur {
                let _ = atomic_write_text(Path::new(&path), &pruned, None);
            }
        }
        Ok(())
    };
    if go().is_ok() {
        env.settings().log_event(
            root,
            "review_ucli_lesson",
            vec![
                ("project".into(), Json::from(project)),
                ("model".into(), Json::from(target.model.as_str())),
                ("status".into(), Json::from(status)),
            ],
        );
    }
}
