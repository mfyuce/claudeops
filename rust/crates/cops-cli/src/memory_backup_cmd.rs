//! `cops memory-backup` (CLI-4; Python `commands/memory_backup.py` `run` + `run_prv` + `render_prv`). Çekirdek `cops-periodic::memory_prv`.
//!
//! Rust'ta: varsayılan plan, `--dry-run`, `--apply` (ikisi birlikteyse dry-run kazanır), `--only AD,AD` (yalnız tam yazılmış
//! seçenek adları). Python'a devir (aynı argv): `--mark-public`, `--unmark-public` (ayar yazar), `--legacy-repo`, `-h/--help`,
//! kısaltılmış seçenek, konumsal/tanınmayan her biçim, kontrol karakterli `--only` değeri; çalışma anında `memory_prv`
//! [`Unsupported`](cops_periodic::schedule::Unsupported) verirse de (okunamayan roster/ayar, tanınmayan işaret türü...).
//! `--apply` önce yan etkisiz bir plan turu koşar: Rust'ın bilmediği bir durum yazmadan ÖNCE yakalanır ve Python'a bırakılır.

use cops_periodic::memory_prv::{marks_from_json, render_prv, run_prv, Ctx, Sys};
use cops_state::json::Json;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MbArgs {
    /// `--apply` verildi VE `--dry-run` verilmedi.
    pub apply: bool,
    pub only: Vec<String>,
}

/// `None` = Python'a.
pub fn parse(args: &[String]) -> Option<MbArgs> {
    let (mut apply, mut dry, mut only) = (false, false, String::new());
    let mut it = args.iter();
    while let Some(t) = it.next() {
        match t.as_str() {
            "--apply" => apply = true,
            "--dry-run" => dry = true,
            "--only" => {
                let v = it.next()?;
                if v.starts_with('-') {
                    return None;
                }
                only = v.clone();
            }
            s => only = s.strip_prefix("--only=")?.to_string(),
        }
    }
    // Python `str.strip()` \x1c-\x1f'i de boşluk sayar, Rust `trim` saymaz: kontrol karakterinde karar Python'un
    if only.chars().any(char::is_control) {
        return None;
    }
    Some(MbArgs {
        apply: apply && !dry,
        only: only
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
    })
}

/// `settings.json` `memory_prv_public` (Python `public_marks`). Okunamayan/bozuk/tanınmayan = `None` (Python'a).
fn marks(claudeops_dir: &Path) -> Option<BTreeMap<String, String>> {
    let text = match std::fs::read_to_string(claudeops_dir.join("settings.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(BTreeMap::new()),
        Err(_) => return None,
        Ok(t) => t,
    };
    if text.trim().is_empty() {
        return Some(BTreeMap::new());
    }
    let doc = Json::parse(&text).ok()?;
    let raw = match &doc {
        Json::Object(m) => m.get("memory_prv_public"),
        _ => None,
    };
    marks_from_json(raw).ok()
}

/// `Ok((stdout, çıkış kodu))`; `Err` = Python'a (hiçbir şey yazılmadı).
pub fn run(
    a: &MbArgs,
    home: &Path,
    claudeops_dir: &Path,
    sys: &dyn Sys,
) -> Result<(String, i32), &'static str> {
    let marks = marks(claudeops_dir).ok_or("memory_prv_public okunamadı")?;
    let cx = Ctx {
        sys,
        home: home.to_path_buf(),
    };
    let root = cx.projects_root();
    if a.apply {
        run_prv(&cx, &root, false, &a.only, None, &marks)
            .map_err(|_| "memory_prv: plan Rust'un bilmediği durum")?;
    }
    let (ents, failed) = run_prv(&cx, &root, a.apply, &a.only, None, &marks)
        .map_err(|_| "memory_prv: Rust'un bilmediği durum")?;
    Ok((
        format!("{}\n", render_prv(&ents, a.apply)),
        i32::from(failed > 0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Option<MbArgs> {
        parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn accepted_forms() {
        assert_eq!(p(&[]), Some(MbArgs::default()));
        assert!(p(&["--apply"]).unwrap().apply);
        assert!(!p(&["--apply", "--dry-run"]).unwrap().apply);
        assert!(!p(&["--dry-run", "--apply"]).unwrap().apply);
        assert_eq!(p(&["--only", "a, b,,c"]).unwrap().only, ["a", "b", "c"]);
        assert_eq!(p(&["--only=a", "--only", "b"]).unwrap().only, ["b"]);
        assert_eq!(p(&["--only", ""]).unwrap().only, Vec::<String>::new());
        assert!(p(&["--only=", "--apply"]).unwrap().apply);
    }

    #[test]
    fn everything_else_is_delegated() {
        for v in [
            &["-h"][..],
            &["--help"],
            &["--mark-public", "x"],
            &["--unmark-public=x"],
            &["--legacy-repo"],
            &["--app"],
            &["--dry"],
            &["--o", "x"],
            &["--only"],
            &["--only", "--apply"],
            &["--only", "-x"],
            &["--apply=1"],
            &["x"],
            &["--"],
            &["-"],
            &["--only", "a\u{1c}b"],
            &["--only", "a\tb"],
        ] {
            assert_eq!(p(v), None, "{v:?}");
        }
    }
}
