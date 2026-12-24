//! `POST /api/layout` gerçek dış dünyası: `cops_ep_session::layout::{Env, LayoutEnv}` uygulaması (Python `layout._run`,
//! `web._missing_layout_deps`, `web._screen_locked`, `spawn.detect_display`). `cops-cli`ye bağlanmaz; ekran kilidi
//! kapısı `cops-cli/src/watch/sys.rs::screen_locked`in küçük yeniden yazımıdır.

use cops_ep_session::layout::{Env, LayoutEnv};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Python `shutil.which` (yalnız PATH araması): yürütülebilir düz dosya.
fn which(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|d| {
        let p = d.join(name);
        std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// `argv`yi çalıştırır; stdout'u en çok `limit` süre bekler (zaman aşımında YALNIZ kendi çocuğu öldürülür), `None` = hata/zaman aşımı.
/// `env`: `Some(..)` ise ortam TEMİZLENİP yalnız bu çiftler verilir; `None` = ortam miras.
fn run_capture(argv: &[&str], env: Option<&[(&str, String)]>, limit: Duration) -> Option<String> {
    let (prog, args) = argv.split_first()?;
    let mut cmd = Command::new(prog);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(pairs) = env {
        cmd.env_clear();
        for (k, v) in pairs {
            cmd.env(k, v);
        }
    }
    let mut child = cmd.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        buf
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() >= limit {
                    // yalnız kendi başlattığımız wmctrl/xdotool çocuğu
                    #[allow(clippy::disallowed_methods)]
                    let _ = child.kill();
                    let _ = child.wait();
                    // Torunlar borunun yazma ucunu tutuyorsa okuyucu bitmeyebilir: beklemeden bırak.
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
    let buf = reader.join().ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Gerçek [`Env`] + [`LayoutEnv`].
#[derive(Debug, Default, Clone, Copy)]
pub struct RealLayoutEnv;

impl Env for RealLayoutEnv {
    fn run(&self, argv: &[&str], display: &str) -> String {
        let pairs = [
            ("DISPLAY", display.to_string()),
            ("HOME", std::env::var("HOME").unwrap_or_default()),
            ("PATH", std::env::var("PATH").unwrap_or_default()),
        ];
        run_capture(argv, Some(&pairs), Duration::from_secs(10))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    fn sleep(&self, secs: f64) {
        if secs > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(secs));
        }
    }

    fn ps_pid_comm(&self) -> String {
        // Python: zaman aşımsız `ps -eo pid,comm`; burada da ortam miras, hata = "".
        run_capture(&["ps", "-eo", "pid,comm"], None, Duration::from_secs(30)).unwrap_or_default()
    }
}

impl LayoutEnv for RealLayoutEnv {
    fn missing_layout_deps(&self) -> Vec<String> {
        ["wmctrl", "xdotool"]
            .iter()
            .filter(|d| !which(d))
            .map(|d| (*d).to_string())
            .collect()
    }

    /// `web._screen_locked`: Python `None` (belirsiz) burada `false` (çağıran yalnız `True`yu reddeder).
    fn screen_locked(&self) -> bool {
        let user = cops_ep_session::graphical::current_user();
        let limit = Duration::from_secs(5);
        let Some(ls) = run_capture(&["loginctl", "--no-legend", "list-sessions"], None, limit)
        else {
            return false;
        };
        let Some(sid) = ls.lines().find_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.get(2) == Some(&user.as_str())).then(|| f[0].to_string())
        }) else {
            return false;
        };
        run_capture(
            &["loginctl", "show-session", &sid, "-p", "LockedHint"],
            None,
            limit,
        )
        .is_some_and(|o| o.contains("LockedHint=yes"))
    }

    /// `spawn.detect_display`: ortam DISPLAY, yoksa :1 / :0 soketi, yoksa ":1".
    fn detect_display(&self) -> String {
        if let Ok(d) = std::env::var("DISPLAY") {
            if !d.is_empty() {
                return d;
            }
        }
        for d in [":1", ":0"] {
            let n = &d[1..];
            if Path::new(&format!("/tmp/.X{n}-lock")).exists()
                || Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
            {
                return d.to_string();
            }
        }
        ":1".to_string()
    }

    fn display_env_set(&self) -> bool {
        std::env::var("DISPLAY").is_ok_and(|d| !d.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_strips_stdout_and_ignores_missing_command() {
        let e = RealLayoutEnv;
        assert_eq!(e.run(&["echo", "  merhaba "], ":9"), "merhaba");
        assert_eq!(e.run(&["cops-yok-boyle-komut-xyz"], ":9"), "");
    }

    #[test]
    fn run_passes_only_display_home_path() {
        let out = RealLayoutEnv.run(
            &["sh", "-c", "echo $DISPLAY; echo ${COPSD_LAYOUT_PROBE:-yok}"],
            ":7",
        );
        assert_eq!(out, ":7\nyok");
    }

    #[test]
    fn which_finds_sh_not_nonsense() {
        assert!(which("sh"));
        assert!(!which("cops-yok-boyle-komut-xyz"));
    }
}
