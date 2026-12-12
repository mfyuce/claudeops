//! C7 dilim 14: `chat_dump.ingest_remote_archives` Rust'ta. `mir/<host>/*.tgz` (en yeni) -> `mir/<host>/extract/`. Arşiv GÜVENSİZ veridir:
//! yalnız düz dosya/dizin açılır, mutlak yol ve `..` reddedilir (üyeler atlanır), mod 0600/0700, aynı arşiv bir kez (`extract/.done` damgası).
//! Bozuk arşiv sağlam `extract/`ı silmez: önce `extract.new`e açılır, başarılıysa değiştirilir. Tar biçimi `tar` crate'inde (pax/GNU uzun adlar dahil).
//! Python karşılığı `py/claudeops/chat_dump.py::ingest_remote_archives`; parite `tests/chat_ingest.rs`.
//! Sapma: hata metni `HATA <tür>: <ayrıntı>` biçimini korur ama ayrıntı (Python istisna metni) birebir aynı DEĞİL; `.done` damgası aynıdır.
use crate::chat_dump::arch_stamp;
use cops_state::json::Json;
use indexmap::IndexMap;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// Python `os.path.normpath` (göreli ve mutlak adlar için yeterli kısım; yalnız güvenlik kararında kullanılır).
fn normpath(name: &[u8]) -> Vec<u8> {
    let abs = name.first() == Some(&b'/');
    let lead = if abs {
        if name.starts_with(b"//") && !name.starts_with(b"///") {
            2
        } else {
            1
        }
    } else {
        0
    };
    let mut st: Vec<&[u8]> = Vec::new();
    for c in name.split(|b| *b == b'/') {
        if c.is_empty() || c == b"." {
            continue;
        }
        if c == b".." {
            if st.last().is_some_and(|l| *l != b"..") {
                st.pop();
            } else if !abs {
                st.push(c);
            }
            continue;
        }
        st.push(c);
    }
    let mut out = vec![b'/'; lead];
    out.extend(st.join(&b'/'));
    if out.is_empty() {
        out.push(b'.');
    }
    out
}

fn unsafe_name(n: &[u8]) -> bool {
    n.starts_with(b"/") || n.starts_with(b"..") || n.split(|b| *b == b'/').any(|c| c == b"..")
}

fn mkdir_p(p: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
}

fn extract(tgz: &Path, ex: &Path) -> std::io::Result<i64> {
    let _ = std::fs::remove_dir_all(ex);
    std::fs::DirBuilder::new().mode(0o700).create(ex)?;
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(tgz)?);
    let mut ar = tar::Archive::new(gz);
    let mut n = 0i64;
    for e in ar.entries()? {
        let mut e = e?;
        let raw = e.path_bytes().into_owned();
        let name = normpath(&raw);
        let ty = e.header().entry_type();
        if unsafe_name(&name) || !(ty.is_file() || ty.is_dir()) {
            continue;
        }
        let dest: PathBuf = ex.join(std::ffi::OsStr::from_bytes(&name));
        if ty.is_dir() {
            mkdir_p(&dest)?;
            continue;
        }
        if let Some(p) = dest.parent() {
            mkdir_p(p)?;
        }
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&dest)?;
        std::io::copy(&mut e, &mut f)?;
        if let Ok(mt) = e.header().mtime() {
            let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mt));
        }
        n += 1;
    }
    // sonuna kadar oku: kesik gzip akışı burada hata verir (Python `tarfile` aynı: EOFError)
    let mut rest = Vec::new();
    ar.into_inner().read_to_end(&mut rest)?;
    Ok(n)
}

pub fn ingest_remote_archives(mir: &str) -> IndexMap<String, Json> {
    let mut out = IndexMap::new();
    let mut hosts: Vec<String> = std::fs::read_dir(mir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    hosts.sort();
    for host in hosts {
        let hd = Path::new(mir).join(&host);
        if !hd.is_dir() {
            continue;
        }
        let mut tgzs: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&hd)
            .map(|r| {
                r.flatten()
                    .filter(|e| {
                        let n = e.file_name().to_string_lossy().into_owned();
                        !n.starts_with('.') && n.ends_with(".tgz")
                    })
                    .filter_map(|e| {
                        e.metadata()
                            .ok()
                            .and_then(|m| m.modified().ok())
                            .map(|t| (t, e.path()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        tgzs.sort();
        let Some((_, tgz)) = tgzs.pop() else { continue };
        let ex_final = hd.join("extract");
        let Some(stamp) = arch_stamp(&tgz.to_string_lossy()) else {
            out.insert(host, Json::Str("HATA OSError: stat".into()));
            continue;
        };
        if std::fs::read_to_string(ex_final.join(".done")).is_ok_and(|d| d == stamp) {
            out.insert(host, Json::Str("atlandı".into()));
            continue;
        }
        let ex = hd.join("extract.new");
        let res = extract(&tgz, &ex).and_then(|n| {
            std::fs::write(ex.join(".done"), &stamp)?;
            let _ = std::fs::remove_dir_all(&ex_final);
            std::fs::rename(&ex, &ex_final)?;
            Ok(n)
        });
        match res {
            Ok(n) => {
                out.insert(host, Json::Int(n));
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&ex);
                let msg: String = format!("HATA {:?}: {e}", e.kind())
                    .chars()
                    .take(160)
                    .collect();
                out.insert(host, Json::Str(msg));
            }
        }
    }
    out
}
