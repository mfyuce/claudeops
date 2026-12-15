//! `cops db status` / `cops db export [--out DOSYA]` (CLI-1; Python `commands/db_cmd.py`). Salt okunur DB açılışı.
//!
//! Python'a devir (hiçbir şey yazılmaz): `--drift`, `import`, `migrate-to-pg`, `materialize`; `CLAUDEOPS_DB_URL` dolu;
//! DB dosyası yok ya da şeması 2 değil (Python oluşturur/göç eder); göreli `--out` (Python `py/` dizinine göre çözer);
//! UTF-8 olmayan ya da sıra dışı karakterli ad (Python liste gösterimi); DB okuma hatası.

use cops_state::{Json, Store};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum DbArgs {
    Status,
    /// `status --drift`.
    Drift,
    Export {
        out: Option<String>,
    },
    /// `materialize [AD...] [--apply]`.
    Materialize {
        names: Vec<String>,
        apply: bool,
    },
}

/// `None` = Python'a.
pub fn parse(args: &[String]) -> Option<DbArgs> {
    match args {
        [] => Some(DbArgs::Status),
        [s] if s == "status" => Some(DbArgs::Status),
        [s, d] if s == "status" && d == "--drift" => Some(DbArgs::Drift),
        [m, rest @ ..] if m == "materialize" => {
            let apply = rest.iter().filter(|a| *a == "--apply").count();
            let names: Vec<String> = rest.iter().filter(|a| *a != "--apply").cloned().collect();
            // argparse: `--apply` konumsuz; yinelenen/başka seçenek/`--` Python'a. Yalnız güvenli belge adları.
            // argparse `nargs="*"`: adlar bitişik olmalı; `--apply` yalnız başta ya da sonda (arada olursa "unrecognized")
            let apply_ok = apply == 0
                || (apply == 1
                    && (rest.first().is_some_and(|l| l == "--apply")
                        || rest.last().is_some_and(|l| l == "--apply")));
            (apply_ok && names.iter().all(|n| safe_doc_name(n))).then_some(DbArgs::Materialize {
                names,
                apply: apply == 1,
            })
        }
        [e] if e == "export" => Some(DbArgs::Export { out: None }),
        [e, o, v] if e == "export" && o == "--out" && !v.starts_with('-') && v.starts_with('/') => {
            Some(DbArgs::Export {
                out: Some(v.clone()),
            })
        }
        _ => None,
    }
}

/// `doc_path`ın reddetmeyeceği, biçimi sade ad: harf/rakam/`._-/`; boş, `.`, `..` bileşeni ve baştaki `/` yok.
fn safe_doc_name(n: &str) -> bool {
    !n.is_empty()
        && !n.starts_with('-')
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'))
        && n.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

/// `doc_path(name, base)`: `base/AD.json`. `None` = Python'a (base yok, sembolik bağ, UTF-8 olmayan yol).
fn doc_path(base: &Path, name: &str) -> Option<PathBuf> {
    let joined = base.join(format!("{name}.json"));
    // sembolik bağ içeren yol Python'da realpath ile çözülür: farklıysa Python'a
    let mut probe = joined.clone();
    loop {
        if probe.exists() || probe.symlink_metadata().is_ok() {
            break;
        }
        if !probe.pop() {
            return None;
        }
    }
    (std::fs::canonicalize(&probe).ok()? == probe).then_some(joined)
}

/// Python `json.load` ile aynı sonucu vermeyeceği kesin olmayan dosya içeriği (NaN/Infinity, UTF-8 dışı).
fn read_file_json(path: &Path) -> Option<Option<Json>> {
    let Ok(bytes) = std::fs::read(path) else {
        return Some(None);
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return None;
    };
    if text.contains("NaN") || text.contains("Infinity") {
        return None;
    }
    match Json::parse_lossy(&text) {
        Ok((v, false)) => Some(Some(v)),
        Ok((_, true)) => None,
        Err(_) => Some(None),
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
) -> Result<(String, i32), &'static str> {
    let (st, path) = open(claudeops_dir, db_url).ok_or("DB Rust'ın açamadığı durumda")?;
    match a {
        DbArgs::Drift | DbArgs::Materialize { .. } => {
            let base = std::fs::canonicalize(claudeops_dir).map_err(|_| "taban dizin")?;
            let base = base.to_str().ok_or("UTF-8 olmayan yol")?;
            drift_or_materialize(a, &st, &path, Path::new(base))
        }
        _ => run_basic(a, &st, &path, claudeops_dir, now_stamp).map(|t| (t, 0)),
    }
}

fn run_basic(
    a: &DbArgs,
    st: &Store,
    path: &str,
    claudeops_dir: &str,
    now_stamp: &dyn Fn() -> Option<String>,
) -> Result<String, &'static str> {
    match a {
        DbArgs::Drift | DbArgs::Materialize { .. } => Err("unreachable"),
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

fn drift_or_materialize(
    a: &DbArgs,
    st: &Store,
    path: &str,
    base: &Path,
) -> Result<(String, i32), &'static str> {
    let all = st.list_docs("").map_err(|_| "belge listesi")?;
    let mut out = String::new();
    match a {
        DbArgs::Drift => {
            // status satırları (aynı `Status` çıktısı) + drift
            out.push_str(&run_basic(&DbArgs::Status, st, path, "", &|| None)?);
            let (mut eq, mut bad) = (0usize, Vec::new());
            for name in &all {
                let state = match doc_path(base, name) {
                    None if !safe_doc_name(name) => "okunamadi",
                    None => return Err("belge yolu"),
                    Some(p) if !p.exists() => "dosya_yok",
                    Some(p) => match read_file_json(&p).ok_or("dosya içeriği")? {
                        None => "okunamadi",
                        Some(v) => {
                            let dv = st.get_doc(name).map_err(|_| "belge")?.ok_or("belge yok")?;
                            if v.py_eq(&dv) {
                                "eşit"
                            } else {
                                "fark"
                            }
                        }
                    },
                };
                if state == "eşit" {
                    eq += 1;
                } else {
                    bad.push((name, state));
                }
            }
            for (n, s) in &bad {
                if !safe_doc_name(n) {
                    return Err("sıra dışı belge adı");
                }
                out.push_str(&format!("  {s}: {n}\n"));
            }
            out.push_str(&format!("drift: {eq} eşit, {} farklı/eksik\n", bad.len()));
            Ok((out, i32::from(!bad.is_empty())))
        }
        DbArgs::Materialize { names, apply } => {
            let names: Vec<&String> = if names.is_empty() {
                all.iter().collect()
            } else {
                names.iter().collect()
            };
            let (mut written, mut todo, mut same_n) = (0usize, 0usize, 0usize);
            for name in names {
                if !safe_doc_name(name) {
                    return Err("sıra dışı belge adı");
                }
                let p = doc_path(base, name).ok_or("belge yolu")?;
                let shown = p.to_str().ok_or("UTF-8 olmayan yol")?.to_string();
                if !all.contains(name) {
                    out.push_str(&format!("  yok: {name} -> {shown}\n"));
                    continue;
                }
                let obj = st.get_doc(name).map_err(|_| "belge")?.ok_or("belge yok")?;
                let same = match read_file_json(&p).ok_or("dosya içeriği")? {
                    Some(v) => v.py_eq(&obj),
                    None => false,
                };
                if same {
                    same_n += 1;
                } else if *apply {
                    cops_state::fsutil::atomic_write_json(&p, &obj, Some(0o600))
                        .map_err(|_| "yazılamadı")?;
                    out.push_str(&format!("  yazıldı: {name} -> {shown}\n"));
                    written += 1;
                } else {
                    out.push_str(&format!("  yazılacak: {name} -> {shown}\n"));
                    todo += 1;
                }
            }
            out.push_str(&format!(
                "{}: {written} yazıldı, {todo} yazılacak, {same_n} eşit{}\n",
                if *apply { "YAZILDI" } else { "KURU" },
                if *apply || todo == 0 {
                    ""
                } else {
                    "; --apply ile yaz"
                }
            ));
            Ok((out, 0))
        }
        _ => Err("unreachable"),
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
        assert_eq!(parse(&s(&["status", "--drift"])), Some(DbArgs::Drift));
        assert_eq!(
            parse(&s(&["materialize", "a", "--apply"])),
            Some(DbArgs::Materialize {
                names: s(&["a"]),
                apply: true
            })
        );
        for bad in [
            &["status", "--drift", "x"][..],
            &["materialize", "a", "--apply", "b"],
            &["materialize", "../x"],
            &["export", "--out", "rel.json"],
            &["export", "--out=/x"],
            &["export", "--out"],
            &["export", "--out", "-x"],
            &["import", "f"],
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
