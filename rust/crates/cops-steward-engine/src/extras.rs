//! `_lessons(cfg)` ve `_advance_candidates(cfg)` G/Ç ucu (C8b dilim 3d), SALT OKUMA. Saf gövdeler C8a
//! (`lessons::read_lessons`, `advance::candidates`). Uzak projelerin TODO'su okunmaz (uzak okuma dilim 3g): uzak aday
//! `remote_todo_of` "" ile gelir ve satırda `remote_views` boşluğu zaten durur.
use crate::reader::{Doc, Reader};
use crate::todofs::{CwdOf, TODO_MAX_BYTES};
use cops_steward_core::advance::{candidates, todo_status_text};
use cops_steward_core::lessons::{read_lessons, target_project, Lesson, LESSONS_FILE};
use cops_steward_core::types::{Config, World};
use serde_json::Value;
use std::path::Path;

/// py: `_lessons`: hedef kapalıysa boş; reviewer kimliklerinin `ucli-lessons.md` satırları.
pub fn lessons(reader: &Reader, cfg: &Config, reviewers: &[String]) -> Vec<Lesson> {
    if target_project(&Value::String(cfg.lessons_project.clone())).is_empty() {
        return Vec::new();
    }
    let texts: Vec<Option<String>> = reviewers
        .iter()
        .map(|r| {
            std::fs::read(reader.root(r).join(LESSONS_FILE))
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        })
        .collect();
    let refs: Vec<Option<&str>> = texts.iter().map(Option::as_deref).collect();
    read_lessons(&refs)
}

/// py: steward_advance._in_main_checkout: `root` bir git worktree'si ve `real` onun ANA checkout'unun kökündeki dosya mı (dışa
/// aktarım worktree'nin belge bağını izleyip ana kopyaya yazar, P5-07).
fn in_main_checkout(real: &Path, root: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(root.join(".git")) else {
        return false;
    };
    let (Some(gitdir), Some(home)) = (text.trim().strip_prefix("gitdir: "), real.parent()) else {
        return false;
    };
    let trees = home.join(".git/worktrees");
    std::fs::canonicalize(gitdir).is_ok_and(|g| g.starts_with(&trees) && g != trees)
}

/// py: steward_advance.todo_status ("open" | "done" | "missing")
pub fn todo_status(path: &str, cwd: &str, fid: &str) -> String {
    if path.is_empty() || cwd.is_empty() {
        return "missing".into();
    }
    let (Ok(real), Ok(root)) = (
        std::fs::canonicalize(path),
        std::fs::canonicalize(Path::new(cwd)),
    ) else {
        return "missing".into();
    };
    let ok = ((real.starts_with(&root) && real != root) || in_main_checkout(&real, &root))
        && std::fs::metadata(&real).is_ok_and(|m| m.len() <= TODO_MAX_BYTES);
    match std::fs::read(&real) {
        Ok(b) if ok => todo_status_text(&String::from_utf8_lossy(&b), fid).into(),
        _ => "missing".into(),
    }
}

/// `remote_todo_of(proje, kimlik)`: uzak TODO satır durumu ("" = okunamadı).
pub type RemoteTodoFn<'a> = &'a dyn Fn(&str, &str) -> String;

/// py: `_advance_candidates`: yalnız `advance_findings` açık kimlikte. `Err` = reviewer bulguları okunamadı: tick'in ilerletme adımı
/// boş sayar, kapatma planı (`closectx`) "bekleyen yok" ile karıştırmaz (py `strict=True`).
pub fn advance_candidates(
    reader: &Reader,
    cfg: &Config,
    reviewers: &[String],
    world: &World,
    cwd_of: CwdOf<'_>,
    remote_todo: Option<RemoteTodoFn<'_>>,
) -> Result<Vec<Doc>, String> {
    if !cfg.advance_findings {
        return Ok(Vec::new());
    }
    let mut data = Vec::new();
    for r in reviewers {
        data.push(Value::Object(reader.findings_map(r)?));
    }
    let host_of = |n: &str| world.hosts.get(n).cloned().unwrap_or_default();
    let no_remote_todo = |_: &str, _: &str| String::new();
    let remote_todo: RemoteTodoFn<'_> = remote_todo.unwrap_or(&no_remote_todo);
    let local_todo = |path: &str, cwd: &str, fid: &str| todo_status(path, cwd, fid);
    Ok(candidates(
        &data,
        cwd_of,
        Some(&host_of),
        Some(remote_todo),
        &local_todo,
    ))
}
