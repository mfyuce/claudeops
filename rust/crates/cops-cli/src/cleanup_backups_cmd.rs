//! `cops cleanup-backups` (CLI-4 devamı; Python `commands/cleanup_backups.py` `plan` + `_is_live` + `run`), YALNIZ salt okunur
//! dry-run kipi. Rust hiçbir dosya yazmaz/silmez/taşımaz.
//!
//! Rust'ta: `cleanup-backups [--keep N | --keep=N]` (N = isteğe bağlı `-` + en çok 9 ASCII rakam; son değer kazanır).
//! Python'a devir (aynı argv): `--apply` (arşivleyen/silen kip, KASITLI taşınmaz), `-h/--help`, kısaltılmış seçenek, `--keep`
//! değeri bu biçim dışı (`+5`, ` 5`, `5_0`, unicode rakam, uzun sayı), eksik değer, tanınmayan her argüman; UTF-8 olmayan
//! dosya adı (listelemede ya da ağaçta) ve çözülemeyen kök.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Python `LIVE_NAMES` / `LIVE_SUFFIXES` / `RECENT_SECONDS` / `_WALK_MAX`.
const LIVE_NAMES: [&str; 1] = ["chat-mirror"];
const LIVE_SUFFIXES: [&str; 2] = [".sh", ".py"];
const RECENT_SECONDS: f64 = 3.0 * 86400.0;
const WALK_MAX: usize = 20000;

/// `None` = Python'a.
pub fn parse(args: &[String]) -> Option<i64> {
    let mut keep: i64 = 10;
    let mut it = args.iter();
    while let Some(t) = it.next() {
        let v = if t == "--keep" {
            it.next()?.as_str()
        } else {
            t.strip_prefix("--keep=")?
        };
        keep = plain_int(v)?;
    }
    Some(keep)
}

fn plain_int(v: &str) -> Option<i64> {
    let d = v.strip_prefix('-').unwrap_or(v);
    if d.is_empty() || d.len() > 9 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}

/// Python `os.path.getmtime` (izleyerek): `st_mtime` = sn + ns*1e-9.
fn mtime(p: &Path) -> Option<f64> {
    let m = fs::metadata(p).ok()?;
    Some(m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9)
}

/// `Err(())` = UTF-8 olmayan ad (Python'a).
fn is_live(path: &Path, name: &str, now: f64) -> Result<bool, ()> {
    if LIVE_NAMES.contains(&name) || LIVE_SUFFIXES.iter().any(|s| name.ends_with(s)) {
        return Ok(true);
    }
    let cut = now - RECENT_SECONDS;
    let Some(top) = mtime(path) else {
        return Ok(true); // Python: OSError -> canlı say
    };
    if top >= cut {
        return Ok(true);
    }
    if !fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false) {
        return Ok(false);
    }
    // os.walk: dizin listesi okunamazsa yok sayılır; sembolik bağlı dizinler dolaşılmaz ve dosya sayılmaz.
    let mut n = 0usize;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd {
            let Ok(ent) = ent else {
                // listeleme ortasında hata: Python'un os.walk'ı nerede keseceğini bilmiyoruz
                return Err(());
            };
            ent.file_name().to_str().ok_or(())?;
            let p = ent.path();
            let is_link = ent.file_type().map(|t| t.is_symlink()).unwrap_or(false);
            let is_dir = fs::metadata(&p).map(|m| m.is_dir()).unwrap_or(false);
            if is_dir {
                if !is_link {
                    stack.push(p);
                }
                continue;
            }
            n += 1;
            if n > WALK_MAX {
                return Ok(true);
            }
            if mtime(&p).is_some_and(|t| t >= cut) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// (tutulacaklar, arşivlenecekler); Python `plan`. `Err` = Python'a.
pub fn plan(dir: &Path, keep: i64, now: f64) -> Result<(Vec<String>, Vec<String>), &'static str> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Ok((vec![], vec![]));
    };
    let mut items: Vec<(f64, String)> = Vec::new();
    for ent in rd {
        let ent = ent.map_err(|_| "backups listelenemedi")?;
        let name = ent
            .file_name()
            .into_string()
            .map_err(|_| "UTF-8 olmayan dosya adı")?;
        let p = ent.path();
        if name.ends_with(".tar.gz")
            || fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink())
            || is_live(&p, &name, now).map_err(|()| "UTF-8 olmayan ad ya da okuma hatası")?
        {
            continue;
        }
        if let Some(t) = mtime(&p) {
            items.push((t, name));
        }
    }
    items.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    let keep = usize::try_from(keep.max(0)).unwrap_or(0).min(items.len());
    let old = items.split_off(keep);
    Ok((
        items.into_iter().map(|t| t.1).collect(),
        old.into_iter().map(|t| t.1).collect(),
    ))
}

/// `Ok((stdout, çıkış kodu))`; `Err` = Python'a (hiçbir şey yazılmadı).
pub fn run(keep: i64, claudeops_dir: &str, now: f64) -> Result<(String, i32), &'static str> {
    let d = crate::pyenv::join(claudeops_dir, "backups");
    let (kept, old) = plan(Path::new(&d), keep, now)?;
    let mut out = format!("  {d}: {} kalır, {} arşivlenecek\n", kept.len(), old.len());
    if !old.is_empty() {
        for n in &old {
            out.push_str(&format!("  [dry-run] {n}\n"));
        }
        out.push_str("  uygulamak için --apply\n");
    }
    Ok((out, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Option<i64> {
        parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn accepted_forms() {
        assert_eq!(p(&[]), Some(10));
        assert_eq!(p(&["--keep", "3"]), Some(3));
        assert_eq!(p(&["--keep=0"]), Some(0));
        assert_eq!(p(&["--keep", "-2"]), Some(-2));
        assert_eq!(p(&["--keep=-2"]), Some(-2));
        assert_eq!(p(&["--keep", "007"]), Some(7));
        assert_eq!(p(&["--keep=1", "--keep", "4"]), Some(4));
    }

    #[test]
    fn everything_else_is_delegated() {
        for v in [
            &["--apply"][..],
            &["--keep", "1", "--apply"],
            &["-h"],
            &["--help"],
            &["--kee", "1"],
            &["--ke=1"],
            &["--keep"],
            &["--keep="],
            &["--keep", "+5"],
            &["--keep", " 5"],
            &["--keep", "5_0"],
            &["--keep", "٣"],
            &["--keep", "1.5"],
            &["--keep", "1234567890"],
            &["--keep", "--apply"],
            &["--keep", "-"],
            &["x"],
            &["--"],
        ] {
            assert_eq!(p(v), None, "{v:?}");
        }
    }
}
