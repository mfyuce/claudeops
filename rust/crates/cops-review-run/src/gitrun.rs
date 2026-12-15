//! D6: git/gh/glab alt süreç kapısı (Python `review_store._run`). Kabuk YOK, ortam TEMİZ (yalnız güvenilir `PATH`, `LC_ALL=C` ve
//! açıkça verilen/izin listesindeki değişkenler; `GIT_*` kendiliğinden geçmez), stdin `/dev/null`, zaman aşımında YALNIZ bu çağrının
//! başlattığı çocuk öldürülür (grup/PID taraması YOK). Hepsi `Send + Sync`: tick iş parçacığına verilir (docs/rs-c9.md §4).
//! Sonuç yorumlaması [`run_cmd`] içindedir ve Python `_run` ile aynıdır (saf; testte sahte [`Exec`]).
use cops_review_core::py;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Bir alt sürecin ham sonucu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecOut {
    /// Çıkış kodu (sinyalle öldüyse `-sinyal`, Python `returncode`) + yakalanan çıktılar.
    Done {
        code: i32,
        stdout: String,
        stderr: String,
    },
    /// `subprocess.TimeoutExpired`.
    Timeout,
    /// `OSError` (ikili yok, çalıştırılamıyor).
    OsError,
}

/// Alt süreç kapısı. Gerçek: [`RealExec`]; testte kehanetli sahte.
pub trait Exec: Send + Sync {
    fn exec(&self, argv: &[String], timeout: Duration) -> ExecOut;
}

/// `review_store._run(argv, timeout)`: `(çıkış kodu, kırpılmış çıktı)`. Başlatılamama `(1, "oserror")`, zaman aşımı `(1, "timeout")`;
/// kod sıfır değilse ve stderr doluysa çıktıya `\n` + stderr eklenir.
pub fn run_cmd(ex: &dyn Exec, argv: &[&str], timeout: Duration) -> (i32, String) {
    let v: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
    run_argv(ex, &v, timeout)
}

pub fn run_argv(ex: &dyn Exec, argv: &[String], timeout: Duration) -> (i32, String) {
    match ex.exec(argv, timeout) {
        ExecOut::Timeout => (1, "timeout".into()),
        ExecOut::OsError => (1, "oserror".into()),
        ExecOut::Done {
            code,
            stdout,
            stderr,
        } => {
            let mut out = py::strip(&stdout).to_string();
            if code != 0 && !py::strip(&stderr).is_empty() {
                out = py::strip(&format!("{out}\n{}", py::strip(&stderr))).to_string();
            }
            (code, out)
        }
    }
}

/// Güvenli varsayılan zaman aşımları (Python sabitleri).
pub const RUN_TIMEOUT: Duration = Duration::from_secs(15);
pub const GIT_TIMEOUT: Duration = Duration::from_secs(120);
pub const PUSH_TIMEOUT: Duration = Duration::from_secs(180);

/// `gh`/`glab`/`git` için ortam izin listesi (`HOME`: kimlik yapılandırması; `SSH_AUTH_SOCK`: ssh ile push; belirteçler yalnız
/// görünürlük sorgusu için). `GIT_*` BİLEREK yok (çocuk başka depoya yönlenmesin); gerekirse [`RealExec::with_env`].
const PASS_ENV: [&str; 8] = [
    "HOME",
    "XDG_CONFIG_HOME",
    "SSH_AUTH_SOCK",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GLAB_TOKEN",
    "GITLAB_TOKEN",
    "GH_HOST",
];

/// Gerçek uygulayıcı.
#[derive(Debug, Clone)]
pub struct RealExec {
    path_env: String,
    env: Vec<(String, String)>,
}

impl RealExec {
    /// Açık `PATH` ve ek ortam; `LC_ALL=C` kendiliğinden eklenir.
    pub fn new(path_env: &str, env: Vec<(String, String)>) -> RealExec {
        RealExec {
            path_env: path_env.to_string(),
            env,
        }
    }

    /// Süreç ortamından: güvenilir `PATH` + izin listesindeki değişkenler.
    pub fn from_process_env() -> RealExec {
        let path = cops_state::paths::trusted_path_env(&std::env::var("PATH").unwrap_or_default());
        let env = PASS_ENV
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| ((*k).to_string(), v)))
            .collect();
        RealExec::new(&path, env)
    }

    pub fn with_env(mut self, k: &str, v: &str) -> RealExec {
        self.env.retain(|(n, _)| n != k);
        self.env.push((k.to_string(), v.to_string()));
        self
    }

    /// `argv[0]`ı yalnız bu nesnenin `PATH`inde ara (kabuk yok; göreli ad ortamdan değil buradan çözülür).
    fn resolve(&self, prog: &str) -> Option<String> {
        use std::os::unix::fs::PermissionsExt;
        if prog.contains('/') {
            return Some(prog.to_string());
        }
        self.path_env
            .split(':')
            .filter(|d| !d.is_empty())
            .find_map(|d| {
                let p = Path::new(d).join(prog);
                let m = std::fs::metadata(&p).ok()?;
                (m.is_file() && m.permissions().mode() & 0o111 != 0)
                    .then(|| p.to_string_lossy().into_owned())
            })
    }
}

fn drain<R: Read + Send + 'static>(r: Option<R>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = r {
            let _ = r.read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    rx
}

impl Exec for RealExec {
    fn exec(&self, argv: &[String], timeout: Duration) -> ExecOut {
        let Some((prog, rest)) = argv.split_first() else {
            return ExecOut::OsError;
        };
        let Some(bin) = self.resolve(prog) else {
            return ExecOut::OsError;
        };
        let mut cmd = Command::new(bin);
        cmd.args(rest)
            .env_clear()
            .env("PATH", &self.path_env)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        let Ok(mut child) = cmd.spawn() else {
            return ExecOut::OsError;
        };
        let (rx_o, rx_e) = (drain(child.stdout.take()), drain(child.stderr.take()));
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => break None,
            }
        };
        let Some(st) = status else {
            // Gerekçeli istisna (rust/clippy.toml): `child` bu çağrının açtığı ve henüz biçilmemiş çocuğu; `Child::kill` yalnız o
            // sürece gider (Python `subprocess.run(timeout)` de yalnız çocuğu öldürür): grup, PID taraması, `pkill` YOK.
            #[allow(clippy::disallowed_methods)]
            let _ = child.kill();
            let _ = child.wait();
            // torun boruyu tutuyorsa sonsuza dek asılma
            let _ = rx_o.recv_timeout(Duration::from_secs(2));
            let _ = rx_e.recv_timeout(Duration::from_secs(1));
            return ExecOut::Timeout;
        };
        use std::os::unix::process::ExitStatusExt;
        let code = st.code().or_else(|| st.signal().map(|s| -s)).unwrap_or(-1);
        let out = rx_o
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_default();
        let err = rx_e
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_default();
        ExecOut::Done {
            code,
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(ExecOut);
    impl Exec for Fixed {
        fn exec(&self, _: &[String], _: Duration) -> ExecOut {
            self.0.clone()
        }
    }

    #[test]
    fn run_cmd_joins_stderr_only_on_failure() {
        let ok = Fixed(ExecOut::Done {
            code: 0,
            stdout: " a \n".into(),
            stderr: "warn".into(),
        });
        assert_eq!(run_cmd(&ok, &["x"], RUN_TIMEOUT), (0, "a".into()));
        let bad = Fixed(ExecOut::Done {
            code: 2,
            stdout: "o\n".into(),
            stderr: " e \n".into(),
        });
        assert_eq!(run_cmd(&bad, &["x"], RUN_TIMEOUT), (2, "o\ne".into()));
        let bad2 = Fixed(ExecOut::Done {
            code: 2,
            stdout: "".into(),
            stderr: "e".into(),
        });
        assert_eq!(run_cmd(&bad2, &["x"], RUN_TIMEOUT), (2, "e".into()));
        assert_eq!(
            run_cmd(&Fixed(ExecOut::Timeout), &["x"], RUN_TIMEOUT),
            (1, "timeout".into())
        );
        assert_eq!(
            run_cmd(&Fixed(ExecOut::OsError), &["x"], RUN_TIMEOUT),
            (1, "oserror".into())
        );
    }

    #[test]
    fn real_exec_runs_sh_and_times_out() {
        let ex = RealExec::new("/usr/bin:/bin", vec![]);
        let r = ex.exec(
            &[
                "sh".into(),
                "-c".into(),
                "printf out; printf err >&2; exit 3".into(),
            ],
            Duration::from_secs(10),
        );
        assert_eq!(
            r,
            ExecOut::Done {
                code: 3,
                stdout: "out".into(),
                stderr: "err".into()
            }
        );
        let t = ex.exec(
            &["sh".into(), "-c".into(), "exec sleep 30".into()],
            Duration::from_millis(100),
        );
        assert_eq!(t, ExecOut::Timeout);
        assert_eq!(
            ex.exec(&["yok-boyle-bir-ikili".into()], Duration::from_secs(1)),
            ExecOut::OsError
        );
    }
}
