//! D7: uzak projenin yerel kopyası ve proje HEAD'i (Python `review_remote.py` `is_git_dir`, `find_local_copy`, `prepare_copy`,
//! `eligible`; `web_review.project_head`). Git yalnız [`Exec`] kapısından (kabuk yok, ortam temiz, zaman aşımı); yerel kopyaya
//! YAZMA yok: `git status --porcelain` + `git pull --ff-only`. Python `subprocess.run` istisna iletilerini taklit eder
//! (`OSError`: `[Errno 2] No such file or directory: 'git'`, `TimeoutExpired`: `Command '[...]' timed out after 120 seconds`).
use crate::gitrun::{Exec, ExecOut};
use cops_review_core::py;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

/// `GIT_TIMEOUT_SECONDS` (review_remote).
pub const GIT_TIMEOUT_SECONDS: u64 = 120;
/// `DEFAULT_ROOTS`.
pub const DEFAULT_ROOTS: [&str; 2] = ["~/work/projects/tmp", "~/work/projects"];
/// `project_head` zaman aşımı.
pub const HEAD_TIMEOUT: Duration = Duration::from_secs(5);

/// `is_git_dir(path)`: dizin ve içinde `.git` (dizin ya da dosya, bağlantı izlenir) var.
pub fn is_git_dir(path: &str) -> bool {
    !path.is_empty() && Path::new(path).is_dir() && Path::new(path).join(".git").exists()
}

/// `os.path.expanduser` (yalnız `~` ve `~/...`; `home` boşsa olduğu gibi).
pub fn expanduser(p: &str, home: &str) -> String {
    if home.is_empty() {
        return p.to_string();
    }
    let h = home.trim_end_matches('/');
    if p == "~" {
        return if h.is_empty() { "/".into() } else { h.into() };
    }
    match p.strip_prefix("~/") {
        Some(rest) => format!("{h}/{rest}"),
        None => p.to_string(),
    }
}

/// `find_local_copy(name, roots)`: `<kök>/<ad>` biçiminde git deposu olan ilk dizin; yoksa "".
pub fn find_local_copy(name: &str, roots: &[&str], home: &str) -> String {
    for root in roots {
        let cand = py::path_join(&expanduser(root, home), &[name]);
        if is_git_dir(&cand) {
            return cand;
        }
    }
    String::new()
}

/// `eligible(choice_where, local_path)`: sahip yerel kopyayı seçti ve yol geçerli bir git deposu.
pub fn eligible(choice_where: &str, local_path: &str) -> bool {
    choice_where == "local" && is_git_dir(local_path)
}

/// Python `repr(str)`in yaygın biçimi (tek tırnak; içinde yalnız `'` varsa çift tırnak).
fn repr_str(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut o = String::new();
    o.push(q);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c == q => {
                o.push('\\');
                o.push(c);
            }
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

fn repr_list(v: &[String]) -> String {
    format!(
        "[{}]",
        v.iter().map(|s| repr_str(s)).collect::<Vec<_>>().join(", ")
    )
}

/// `prepare_copy(path)`: `(ok, ileti)`. Kirli çalışma ağacı ya da `--ff-only` başarısızlığı = DUR.
pub fn prepare_copy(ex: &dyn Exec, path: &str) -> (bool, String) {
    if !is_git_dir(path) {
        return (
            false,
            format!("yerel kopya git deposu değil ya da yok: {path}"),
        );
    }
    let git = |args: &[&str]| -> (i64, String) {
        let mut argv: Vec<String> = vec!["git".into(), "-C".into(), path.to_string()];
        argv.extend(args.iter().map(|a| (*a).to_string()));
        match ex.exec(&argv, Duration::from_secs(GIT_TIMEOUT_SECONDS)) {
            ExecOut::Done {
                code,
                stdout,
                stderr,
            } => (
                i64::from(code),
                py::strip(&format!("{stdout}{stderr}")).to_string(),
            ),
            ExecOut::Timeout => (
                1,
                format!(
                    "Command '{}' timed out after {GIT_TIMEOUT_SECONDS} seconds",
                    repr_list(&argv)
                ),
            ),
            ExecOut::OsError => (1, "[Errno 2] No such file or directory: 'git'".into()),
        }
    };
    let (rc, out) = git(&["status", "--porcelain"]);
    if rc != 0 {
        return (
            false,
            format!("git status başarısız: {}", py::tail(&out, 300)),
        );
    }
    if !out.is_empty() {
        return (
            false,
            "yerel kopyada kaydedilmemiş değişiklik var; review başlamadı (önce temizle ya da commit'le)".into(),
        );
    }
    let (rc, out) = git(&["pull", "--ff-only"]);
    if rc != 0 {
        return (
            false,
            format!(
                "git pull --ff-only başarısız (çakışma/ayrışma?): {}",
                py::tail(&out, 300)
            ),
        );
    }
    (true, py::tail(&out, 200).to_string())
}

static HEAD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9a-f]{7,64}$").expect("sabit kalıp"));

/// `project_head(cwd)`: projenin git HEAD'i (yerel klasör; "" = git değil/okunamadı).
pub fn project_head(ex: &dyn Exec, cwd: &str) -> String {
    if cwd.is_empty() || !Path::new(cwd).is_dir() {
        return String::new();
    }
    let argv: Vec<String> = ["git", "-C", cwd, "rev-parse", "HEAD"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    match ex.exec(&argv, HEAD_TIMEOUT) {
        ExecOut::Done { code, stdout, .. } => {
            let out = py::strip(&stdout);
            if code == 0 && HEAD_RE.is_match(out) {
                out.to_string()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repr_matches_python() {
        assert_eq!(repr_str("a b"), "'a b'");
        assert_eq!(repr_str("it's"), "\"it's\"");
        assert_eq!(repr_str("a\\b"), "'a\\\\b'");
        assert_eq!(
            repr_list(&["git".into(), "-C".into()]),
            "['git', '-C']".to_string()
        );
    }

    struct Fixed(ExecOut);
    impl Exec for Fixed {
        fn exec(&self, _: &[String], _: Duration) -> ExecOut {
            self.0.clone()
        }
    }

    #[test]
    fn exec_failures_use_python_exception_text() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join(".git")).unwrap();
        let p = d.path().to_str().unwrap();
        let (ok, m) = prepare_copy(&Fixed(ExecOut::Timeout), p);
        assert!(!ok);
        assert_eq!(
            m,
            format!(
                "git status başarısız: Command '['git', '-C', '{p}', 'status', '--porcelain']' timed out after 120 seconds"
            )
        );
        let (ok, m) = prepare_copy(&Fixed(ExecOut::OsError), p);
        assert!(!ok);
        assert_eq!(
            m,
            "git status başarısız: [Errno 2] No such file or directory: 'git'"
        );
        assert_eq!(project_head(&Fixed(ExecOut::Timeout), p), "");
        assert_eq!(project_head(&Fixed(ExecOut::OsError), p), "");
        let ok_head = ExecOut::Done {
            code: 0,
            stdout: "0123456789abcdef0123456789abcdef01234567\n".into(),
            stderr: String::new(),
        };
        assert_eq!(
            project_head(&Fixed(ok_head), p),
            "0123456789abcdef0123456789abcdef01234567"
        );
        let bad = ExecOut::Done {
            code: 0,
            stdout: "HEAD\n".into(),
            stderr: String::new(),
        };
        assert_eq!(project_head(&Fixed(bad), p), "");
    }

    #[test]
    fn expand() {
        assert_eq!(expanduser("~/x", "/h"), "/h/x");
        assert_eq!(expanduser("~", "/h/"), "/h");
        assert_eq!(expanduser("/a", "/h"), "/a");
        assert_eq!(expanduser("~u/x", "/h"), "~u/x");
    }
}
