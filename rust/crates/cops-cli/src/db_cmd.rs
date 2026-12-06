//! `cops db status` / `cops db export [--out DOSYA]` (CLI-1; Python `commands/db_cmd.py`). Salt okunur DB açılışı.
//!
//! Python'a devir (hiçbir şey yazılmaz): `--drift`, `import`, `migrate-to-pg`, `materialize`; `CLAUDEOPS_DB_URL` dolu;
//! DB dosyası yok ya da şeması 2 değil (Python oluşturur/göç eder); göreli `--out` (Python `py/` dizinine göre çözer);
//! UTF-8 olmayan ya da sıra dışı karakterli ad (Python liste gösterimi); DB okuma hatası.

use cops_state::Store;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum DbArgs {
    Status,
    Export { out: Option<String> },
}

/// `None` = Python'a.
pub fn parse(args: &[String]) -> Option<DbArgs> {
    match args {
        [] => Some(DbArgs::Status),
        [s] if s == "status" => Some(DbArgs::Status),
        [e] if e == "export" => Some(DbArgs::Export { out: None }),
        [e, o, v] if e == "export" && o == "--out" && !v.starts_with('-') && v.starts_with('/') => {
            Some(DbArgs::Export {
                out: Some(v.clone()),
            })
        }
        _ => None,
    }
}

/// Python `repr(list[str])` (yalnız güvenli adlar).
fn py_list_repr(names: &[String]) -> Option<String> {
    let mut parts = Vec::new();
    for n in names {
        if !n
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b' '))
        {
            return None;
        }
        parts.push(format!("'{n}'"));
    }
    Some(format!("[{}]", parts.join(", ")))
}

/// Salt okunur açılış; Python'un yazacağı/oluşturacağı her durumda `None`.
fn open(claudeops_dir: &str, db_url: Option<&str>) -> Option<(Store, String)> {
    if db_url.is_some_and(|u| !u.trim().is_empty()) {
        return None;
    }
    let path = crate::pyenv::join(claudeops_dir, "claudeops.db");
    let st = Store::open_read_only(Path::new(&path)).ok()?;
    (st.schema() == cops_state::store::SCHEMA_VERSION).then_some((st, path))
}

/// `now_stamp`: `%Y%m%d_%H%M%S` (yerel). Dönüş: stdout metni; `Err` = Python'a.
pub fn run(
    a: &DbArgs,
    claudeops_dir: &str,
    db_url: Option<&str>,
    now_stamp: &dyn Fn() -> Option<String>,
) -> Result<String, &'static str> {
    let (st, path) = open(claudeops_dir, db_url).ok_or("DB Rust'ın açamadığı durumda")?;
    match a {
        DbArgs::Status => {
            let docs = st.list_docs("").map_err(|_| "belge listesi")?;
            let tsv = st.tsv_files().map_err(|_| "tsv listesi")?;
            let streams = st.list_streams().map_err(|_| "akış listesi")?;
            let tsv = py_list_repr(&tsv).ok_or("sıra dışı tsv adı")?;
            Ok(format!(
                "db: {path}  şema v{}\nbelge: {}  tsv dosyası: {tsv}  günlük akışı: {}\n",
                st.schema_version().map_err(|_| "şema")?,
                docs.len(),
                streams.len()
            ))
        }
        DbArgs::Export { out } => {
            let out: PathBuf = match out {
                Some(o) => PathBuf::from(o),
                None => PathBuf::from(crate::pyenv::join(
                    &crate::pyenv::join(claudeops_dir, "backups"),
                    &format!("db-export-{}.json", now_stamp().ok_or("saat")?),
                )),
            };
            let data = st.export_all().map_err(|_| "dışa aktarım")?;
            let n = |k: &str| data.get(k).and_then(|v| v.as_object()).map(|m| m.len());
            let (d, t, l) = (n("docs"), n("tsv"), n("logs"));
            let (Some(d), Some(t), Some(l)) = (d, t, l) else {
                return Err("dışa aktarım biçimi");
            };
            let shown = out.to_str().ok_or("UTF-8 olmayan yol")?.to_string();
            cops_state::fsutil::atomic_write_json(&out, &data, Some(0o600))
                .map_err(|_| "yazılamadı")?;
            Ok(format!("yazıldı: {shown}  belge={d} tsv={t} akış={l}\n"))
        }
    }
}

/// `datetime.now().strftime("%Y%m%d_%H%M%S")` (yerel saat).
pub fn local_stamp(now: f64) -> Option<String> {
    // SAFETY: `tm` sıfırlanmış yığın değişkeni; `strftime` sınırlı tampona yazar.
    unsafe {
        let t = now as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        let mut buf = [0 as libc::c_char; 32];
        let n = libc::strftime(buf.as_mut_ptr(), buf.len(), c"%Y%m%d_%H%M%S".as_ptr(), &tm);
        (n > 0).then(|| {
            buf[..n]
                .iter()
                .map(|&c| char::from(c as u8))
                .collect::<String>()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parse_forms() {
        assert_eq!(parse(&[]), Some(DbArgs::Status));
        assert_eq!(parse(&s(&["status"])), Some(DbArgs::Status));
        assert_eq!(parse(&s(&["export"])), Some(DbArgs::Export { out: None }));
        assert!(parse(&s(&["export", "--out", "/tmp/x.json"])).is_some());
        for bad in [
            &["status", "--drift"][..],
            &["export", "--out", "rel.json"],
            &["export", "--out=/x"],
            &["export", "--out"],
            &["export", "--out", "-x"],
            &["import", "f"],
            &["materialize"],
            &["-h"],
        ] {
            assert_eq!(parse(&s(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn list_repr() {
        assert_eq!(py_list_repr(&[]).unwrap(), "[]");
        assert_eq!(
            py_list_repr(&s(&["models.tsv", "roster.tsv"])).unwrap(),
            "['models.tsv', 'roster.tsv']"
        );
        assert_eq!(py_list_repr(&s(&["it's"])), None);
    }
}
