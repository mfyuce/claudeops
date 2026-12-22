//! `files.py`: `os.path.realpath` benzeri çözüm, `_resolve_within_roots`, `_resolve_file` (`resolve_download`).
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

/// `_resolve_within_roots`: gerçek yol, köklerden birinin altında (ya da kendisi) ise. Göreli (ve boş) `path` = `None`:
/// Python göreli yolu KENDİ süreç dizinine göre çözer, copsd'nin dizini başka olabilir; kancalar `None`da Python'a bırakır.
pub fn within_roots(path: &str, roots: &[(String, String)]) -> Option<PathBuf> {
    if !Path::new(path).is_absolute() {
        return None;
    }
    let real = realpath(path)?;
    roots.iter().find_map(|(_, r)| {
        let rr = realpath(r)?;
        real.starts_with(&rr).then(|| real.clone())
    })
}

/// `_resolve_file`: `Err` kodları `forbidden` / `not_found` / `too_large`.
pub fn resolve_download(path: &str, roots: &[(String, String)]) -> Result<PathBuf, &'static str> {
    let real = within_roots(path, roots).ok_or("forbidden")?;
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

    #[test]
    fn relative_path_is_never_resolved_against_our_cwd() {
        let cwd = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let roots = vec![("project".to_string(), cwd.clone())];
        assert!(within_roots(&format!("{cwd}/Cargo.toml"), &roots).is_some());
        for rel in ["Cargo.toml", "./Cargo.toml", "src/../Cargo.toml", ".", ""] {
            assert_eq!(within_roots(rel, &roots), None, "{rel:?}");
            assert_eq!(resolve_download(rel, &roots), Err("forbidden"), "{rel:?}");
        }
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
        assert!(resolve_download(&p("proj/sub/a.txt"), &roots).is_ok());
        assert!(
            resolve_download(&p("proj/ok/a.txt"), &roots).is_ok(),
            "kök içi symlink"
        );
        assert_eq!(resolve_download(&p("proj/leak"), &roots), Err("forbidden"));
        assert_eq!(
            resolve_download(&p("proj/sub/../../out/secret"), &roots),
            Err("forbidden")
        );
        assert_eq!(
            resolve_download(&p("proj/sub/yok"), &roots),
            Err("not_found")
        );
        assert_eq!(
            resolve_download(&p("proj/sub"), &roots),
            Err("not_found"),
            "dizin"
        );
        assert_eq!(
            resolve_download(&p("outside-nonexistent"), &roots),
            Err("forbidden")
        );
        assert_eq!(
            resolve_download(&p("proj/sub/a.txt"), &[]),
            Err("forbidden")
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
