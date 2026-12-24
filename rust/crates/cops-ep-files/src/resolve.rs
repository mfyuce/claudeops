//! `files.py`: `os.path.realpath` benzeri çözüm, `_resolve_within_roots`, `_resolve_file` (`resolve_download`).
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

pub const MAX_DOWNLOAD_BYTES: u64 = 200 * 1024 * 1024;

/// Python `os.path.realpath` (strict değil): var olan bileşenlerde symlink çözülür, olmayanlar sözcüksel eklenir.
pub fn realpath(p: &str) -> Option<PathBuf> {
    let abs = if Path::new(p).is_absolute() {
        PathBuf::from(p)
    } else {
        std::env::current_dir().ok()?.join(p)
    };
    let mut todo: Vec<std::ffi::OsString> = abs
        .components()
        .rev()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_os_string()),
            Component::ParentDir => Some("..".into()),
            _ => None,
        })
        .collect();
    let mut out = PathBuf::from("/");
    let mut links = 0;
    while let Some(c) = todo.pop() {
        if c == ".." {
            out.pop();
            continue;
        }
        let next = out.join(&c);
        match std::fs::symlink_metadata(&next) {
            Ok(m) if m.file_type().is_symlink() => {
                links += 1;
                if links > 40 {
                    return None; // Python: döngü = çözmeden bırakır; burada reddet (daha sıkı)
                }
                let t = std::fs::read_link(&next).ok()?;
                if t.is_absolute() {
                    out = PathBuf::from("/");
                }
                for comp in t.components().rev() {
                    match comp {
                        Component::Normal(n) => todo.push(n.to_os_string()),
                        Component::ParentDir => todo.push("..".into()),
                        _ => {}
                    }
                }
            }
            _ => out = next,
        }
    }
    Some(out)
}

/// `files._SECRET_BASENAMES`: durum dizini altında bu adlar (panel token'ı, uzak hostlar, byok anahtarları) asla çözülmez.
const SECRET_BASENAMES: [&str; 3] = ["web.token", "hosts.json", "settings.json"];

///
/// `files._is_secret`: ya adı ve yeri öyle, ya da o dosyalardan birinin (symlink ise) gerçek hedefi. Durum dizini
/// çözülemiyorsa (döngü) kapalı yöne: adı sır olan her yol reddedilir.
pub fn is_secret(path: &Path, state_dir: &Path) -> bool {
    let named = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| SECRET_BASENAMES.contains(&n));
    let Some(state) = state_dir.to_str().and_then(realpath) else {
        return named;
    };
    (named && path.starts_with(&state))
        || SECRET_BASENAMES.iter().any(|n| {
            let target = state.join(n);
            target.to_str().and_then(realpath).as_deref() == Some(path)
        })
}

/// `files._closed_state_path`: durum dizininin altındaki her şey kapalı; yalnız kökü onun İÇİNDE olan oturum kendi
/// kökünü görür. Durum dizini çözülemiyorsa kapalı yöne.
fn closed_state_path(real: &Path, roots: &[(String, String)], state_dir: &Path) -> bool {
    let Some(state) = state_dir.to_str().and_then(realpath) else {
        return true;
    };
    real.starts_with(&state)
        && !roots
            .iter()
            .filter_map(|(_, r)| realpath(r))
            .any(|inner| inner != state && inner.starts_with(&state) && real.starts_with(&inner))
}

/// `files._holds_state_dir`: durum dizini bu klasör ya da içinde; silmek/taşımak sırları korumanın dışına çıkarır.
pub fn holds_state_dir(path: &Path, state_dir: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
        && state_dir
            .to_str()
            .and_then(realpath)
            .is_none_or(|d| d.starts_with(path))
}

/// `_resolve_within_roots`: gerçek yol, köklerden birinin altında (ya da kendisi) ise. Göreli (ve boş) `path` copsd'nin
/// dizinine değil İLK köke göre çözülür (`files._absolute`); kök yoksa `None`. `state_dir` (`CLAUDEOPS_DIR`) altındaki
/// sır dosyaları kök içinde olsa da `None`.
pub fn within_roots(path: &str, roots: &[(String, String)], state_dir: &Path) -> Option<PathBuf> {
    let abs = if Path::new(path).is_absolute() {
        path.to_string()
    } else {
        Path::new(&roots.first()?.1)
            .join(path)
            .to_str()?
            .to_string()
    };
    let real = realpath(&abs)?;
    if is_secret(&real, state_dir) || closed_state_path(&real, roots, state_dir) {
        return None;
    }
    roots.iter().find_map(|(_, r)| {
        let rr = realpath(r)?;
        real.starts_with(&rr).then(|| real.clone())
    })
}

fn fd_path(f: &File) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd())).ok()
}

/// `files.open_resolved`: [`within_roots`]un döndürdüğü GERÇEK yolu okumak için açar. Doğrulama ile açma arasında bir ara
/// dizin symlink'e çevrilmişse açılan dosya başka yerdedir: açıldıktan SONRA tanıtıcının yolu `real` ile karşılaştırılır (F4).
pub fn open_resolved(real: &Path) -> Result<File, &'static str> {
    for attempt in 0..3 {
        let f = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(real)
            .map_err(|_| "not_found")?;
        let opened = match fd_path(&f) {
            Some(p) => p,
            None => real.to_str().and_then(realpath).ok_or("not_found")?,
        };
        if opened != real {
            let mut replaced = real.as_os_str().to_os_string();
            replaced.push(" (deleted)");
            if opened.as_os_str() == replaced && attempt < 2 {
                continue; // arada atomik yazımla (`rename`) yenilendi
            }
            return Err("forbidden");
        }
        return match f.metadata() {
            Ok(m) if m.is_file() => Ok(f),
            _ => Err("not_found"),
        };
    }
    Err("not_found")
}

/// `files._pinned_parent`: üst dizin BİR KEZ açılıp yolu denetlenir; yazımın tamamı [`PinnedParent::path`]
/// (`/proc/self/fd/<n>/<ad>`) üzerinden yapılır. Değer yaşadığı sürece geçerli.
pub struct PinnedParent {
    _dir: File,
    path: PathBuf,
}

impl PinnedParent {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// `None` = dizin açılamadı ya da artık doğrulanan yerde değil.
pub fn pin_parent(real: &Path) -> Option<PinnedParent> {
    let parent = real.parent()?;
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(parent)
        .ok()?;
    let opened = fd_path(&dir);
    if opened
        .clone()
        .or_else(|| parent.to_str().and_then(realpath))?
        != parent
    {
        return None;
    }
    let path = match opened {
        Some(_) => {
            PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(real.file_name()?)
        }
        None => real.to_path_buf(),
    };
    Some(PinnedParent { _dir: dir, path })
}

/// `_resolve_file`: `Err` kodları `forbidden` / `not_found` / `too_large`.
pub fn resolve_download(
    path: &str,
    roots: &[(String, String)],
    state_dir: &Path,
) -> Result<PathBuf, &'static str> {
    let real = within_roots(path, roots, state_dir).ok_or("forbidden")?;
    let m = std::fs::metadata(&real).map_err(|_| "not_found")?;
    if !m.is_file() {
        return Err("not_found");
    }
    if m.len() > MAX_DOWNLOAD_BYTES {
        return Err("too_large");
    }
    Ok(real)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// Kök dışı bir durum dizini (sır denetimi devreye girmesin).
    fn nostate() -> &'static Path {
        Path::new("/nonexistent-state")
    }

    #[test]
    fn relative_path_is_resolved_against_the_first_root_not_our_cwd() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("a.txt"), "x").unwrap();
        let roots = vec![("project".to_string(), root.to_str().unwrap().to_string())];
        for rel in ["a.txt", "./a.txt", "src/../a.txt"] {
            assert_eq!(
                within_roots(rel, &roots, nostate()),
                Some(root.join("a.txt")),
                "{rel:?}"
            );
        }
        assert_eq!(within_roots("", &roots, nostate()), Some(root.clone()));
        assert_eq!(within_roots("../x", &roots, nostate()), None);
        assert_eq!(within_roots("Cargo.toml", &[], nostate()), None, "kök yok");
        assert_eq!(
            resolve_download("Cargo.toml", &roots, nostate()),
            Err("not_found"),
            "copsd'nin dizinindeki dosya değil"
        );
    }

    #[test]
    fn state_secrets_are_never_resolved() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let state = root.join("state");
        std::fs::create_dir_all(state.join("sub")).unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();
        for n in SECRET_BASENAMES {
            std::fs::write(state.join(n), "s").unwrap();
            std::fs::write(state.join("sub").join(n), "s").unwrap();
            std::fs::write(root.join("other").join(n), "x").unwrap();
        }
        std::fs::write(state.join("diag.log"), "x").unwrap();
        symlink(state.join("web.token"), root.join("other/alias")).unwrap();
        let roots = vec![("project".to_string(), root.to_str().unwrap().to_string())];
        for n in SECRET_BASENAMES {
            for rel in [format!("state/{n}"), format!("state/sub/{n}")] {
                assert_eq!(within_roots(&rel, &roots, &state), None, "{rel}");
                let abs = root.join(&rel);
                assert_eq!(
                    resolve_download(abs.to_str().unwrap(), &roots, &state),
                    Err("forbidden"),
                    "{rel}"
                );
            }
            assert!(within_roots(&format!("other/{n}"), &roots, &state).is_some());
        }
        assert_eq!(within_roots("other/alias", &roots, &state), None);
        assert_eq!(within_roots("state/diag.log", &roots, &state), None); // durum dizini tümden kapalı
    }

    #[test]
    fn swapped_intermediate_dir_is_refused_after_validation() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        for dir in ["proj/sub", "out"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("proj/sub/a.txt"), "ic").unwrap();
        std::fs::write(root.join("out/a.txt"), "dis").unwrap();
        let real = root.join("proj/sub/a.txt");
        assert!(open_resolved(&real).is_ok());
        let pin = pin_parent(&real).expect("sabitlenir");
        // doğrulamadan sonra ara dizin kök dışına giden symlink olur
        std::fs::rename(root.join("proj/sub"), root.join("proj/eski")).unwrap();
        symlink(root.join("out"), root.join("proj/sub")).unwrap();
        assert_eq!(open_resolved(&real).err(), Some("forbidden"));
        assert!(pin_parent(&real).is_none());
        // önceden sabitlenen dizine yazım eski dizinde kalır
        std::fs::write(pin.path(), "yeni").unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("out/a.txt")).unwrap(),
            "dis"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("proj/eski/a.txt")).unwrap(),
            "yeni"
        );
    }

    #[test]
    fn roots_symlinks_and_limits() {
        let d = std::env::temp_dir().join(format!("c6b{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("proj/sub")).unwrap();
        std::fs::create_dir_all(d.join("out")).unwrap();
        std::fs::write(d.join("proj/sub/a.txt"), "x").unwrap();
        std::fs::write(d.join("out/secret"), "s").unwrap();
        symlink(d.join("out/secret"), d.join("proj/leak")).unwrap();
        symlink(d.join("proj/sub"), d.join("proj/ok")).unwrap();
        let roots = vec![(
            "project".to_string(),
            d.join("proj").to_string_lossy().into_owned(),
        )];
        let p = |s: &str| d.join(s).to_string_lossy().into_owned();
        assert!(resolve_download(&p("proj/sub/a.txt"), &roots, nostate()).is_ok());
        assert!(
            resolve_download(&p("proj/ok/a.txt"), &roots, nostate()).is_ok(),
            "kök içi symlink"
        );
        assert_eq!(
            resolve_download(&p("proj/leak"), &roots, nostate()),
            Err("forbidden")
        );
        assert_eq!(
            resolve_download(&p("proj/sub/../../out/secret"), &roots, nostate()),
            Err("forbidden")
        );
        assert_eq!(
            resolve_download(&p("proj/sub/yok"), &roots, nostate()),
            Err("not_found")
        );
        assert_eq!(
            resolve_download(&p("proj/sub"), &roots, nostate()),
            Err("not_found"),
            "dizin"
        );
        assert_eq!(
            resolve_download(&p("outside-nonexistent"), &roots, nostate()),
            Err("forbidden")
        );
        assert_eq!(
            resolve_download(&p("proj/sub/a.txt"), &[], nostate()),
            Err("forbidden")
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
