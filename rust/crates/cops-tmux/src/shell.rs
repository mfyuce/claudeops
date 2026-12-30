//! Oturum yaşam döngüsü: kabuk komut parçaları, doğrudan açma, hayalet tespiti, kapatma.

use std::env;
use std::ffi::{CString, OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::proc::{cmdline, pid_childless};
use crate::runner::{addressable, escape_arg, exact_target, format_literal, Call, Tmux};
use crate::text::{py_splitlines, py_strip};
use crate::TmuxError;

/// Python `_GHOST_SHELLS`.
pub const GHOST_SHELLS: [&str; 4] = ["bash", "sh", "zsh", "dash"];
/// Python `GHOST_MIN_AGE_SECONDS`.
pub const GHOST_MIN_AGE_SECONDS: f64 = 30.0;

/// Python `_SPAWN_TAIL`: penceresiz açılışın kuyruğu. `: claudeops-spawn` etkisizdir, pane'in panelce açıldığını söyler
/// (`#{pane_start_command}`; pane'le doğar, elle açılmış oturuma sonradan yapışamaz).
const SPAWN_TAIL: &str = "; : claudeops-spawn; exec bash";
const GHOST_FORMAT: &str = "#{pane_current_command}\t#{session_created}\t#{pane_pid}\t#{m:*claudeops-spawn*,#{pane_start_command}}";

/// Python `shlex.quote`.
pub fn shell_quote(s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !s.is_empty() && s.chars().all(safe) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

/// Python `tmux_available`: `PATH`te çalıştırılabilir `tmux` var mı.
pub fn tmux_available() -> bool {
    let path = env::var_os("PATH").unwrap_or_else(|| "/bin:/usr/bin".into());
    executable_on_path(&path, "tmux")
}

/// Python `shutil.which`: boş `PATH`te arama yok; çalıştırılabilirlik BU sürecin `access(X_OK)` sonucudur.
fn executable_on_path(path: &OsStr, program: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    env::split_paths(path).any(|dir| {
        // Boş `PATH` elemanı çalışma dizinidir.
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let file = dir.join(program);
        let Ok(c_path) = CString::new(file.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: NUL ile biten geçerli dizge; yan etkisiz sorgu.
        file.is_file() && unsafe { libc::access(c_path.as_ptr(), libc::X_OK) } == 0
    })
}

/// Python `tmux_conf_path`: çekirdek `py/` dizinindeki paketli yapılandırma. Dosya orada KALMALI
/// (`tmux-strip.conf` başlatıcıyı ona göre bulur).
pub fn tmux_conf_path(core_py_dir: &Path) -> PathBuf {
    // Python `Path(__file__).resolve().parent / "data" / "tmux.conf"`: yalnız paket dizini çözülür, dosyanın kendisi
    // (bağ olsa da) çözülmez.
    let package = core_py_dir.join("claudeops");
    package
        .canonicalize()
        .unwrap_or(package)
        .join("data")
        .join("tmux.conf")
}

impl Tmux {
    fn shell_base(&self) -> String {
        self.base_argv()
            .iter()
            .map(|a| shell_quote(a))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// gnome-terminal komutuna eklenen bash parçası (burada ÇALIŞTIRILMAZ): varsa bağlan, yoksa oluştur (`-A`).
    /// Hedeflenemeyen ad `BadArgument` (Python `ValueError`): `-A` başka oturuma bağlanırdı.
    pub fn new_session_shell_fragment(
        &self,
        conf: &str,
        name: &str,
        cwd: &str,
        inner: &str,
    ) -> Result<String, TmuxError> {
        if !addressable(name) {
            return Err(TmuxError::BadArgument("name"));
        }
        // TBD#450: bağlı olmayan istemcinin açtığı oturumda pane PATH'i istemcinin PATH'idir (`-e PATH=` ezemez):
        // süzülmüş PATH kabuk atamasıyla istemciye verilir (Python `_client_path`)
        let path = client_path(process_path().as_deref());
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("PATH={} ", shell_quote(&path))
        };
        Ok(format!(
            "{prefix}{} -f {} new-session -A -s {} -c {} -x 100 -y 30 {}",
            self.shell_base(),
            shell_quote(conf),
            // `;` ile biten argv elemanı tmux komut ayıracı (TBD#366 P4): `\;` literal verir.
            shell_quote(&escape_arg(name)),
            shell_quote(&escape_arg(&format_literal(cwd))),
            shell_quote(&escape_arg(inner))
        ))
    }

    /// VAR OLAN oturuma yeni pencere bağlayan bash parçası. Hedeflenemeyen ad `BadArgument` (Python `ValueError`).
    pub fn attach_shell_fragment(&self, conf: &str, name: &str) -> Result<String, TmuxError> {
        Ok(format!(
            "{} -f {} attach-session -t {}",
            self.shell_base(),
            shell_quote(conf),
            shell_quote(&exact_target(name)?)
        ))
    }

    /// Penceresiz doğrudan açma (Python `tmux_spawn_direct`). `envs` sürecin TÜM çevresidir (miras yok). `inner` tek
    /// argv elemanıdır (tmux kabukta çalıştırır); CLI çıkınca `exec bash` oturumu açık tutar.
    pub fn spawn_direct<I, K, V>(
        &self,
        conf: &Path,
        name: &str,
        cwd: &str,
        inner: &str,
        envs: I,
    ) -> Result<(), TmuxError>
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<OsString>,
        V: Into<OsString>,
    {
        let mut envs: Vec<(OsString, OsString)> = envs
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        // Hedeflenemeyen adla oturum açılmaz: sonraki her işlem başka oturuma giderdi (TBD#366).
        if !addressable(name) {
            return Err(TmuxError::BadArgument("name"));
        }
        let conf = conf.to_str().ok_or(TmuxError::BadArgument("conf"))?;
        let command = format!("{inner}{SPAWN_TAIL}");
        // TBD#450: istemcinin PATH'i pane PATH'i olur; `envs` PATH'i (yoksa süreç PATH'i) süzülür (Python `_client_path`)
        let given = envs
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.to_string_lossy().into_owned());
        let path = client_path(given.or_else(process_path).as_deref());
        if !path.is_empty() {
            envs.retain(|(k, _)| k != "PATH");
            envs.push(("PATH".into(), path.into()));
        }
        // `;` ile biten ad/cwd tmux'ta komut ayıracı olurdu ("unknown command: -c", TBD#366 P4).
        let (name, cwd) = (escape_arg(name), escape_arg(&format_literal(cwd)));
        let args = [
            "-f",
            conf,
            "new-session",
            "-d",
            "-A",
            "-s",
            &name,
            "-c",
            &cwd,
            "-x",
            "100",
            "-y",
            "30",
            &command,
        ];
        self.exec(
            Call {
                env: Some(&envs),
                ..Call::new(&args)
            },
            self.timeout,
        )
        .map(drop)
    }

    /// Oturumu kapatır. Yalnız kapatma modülü (Python `kill.py` karşılığı) ve hayalet temizliği çağırır: süreç/pencere
    /// temizliği ve devir kuralları ORADADIR.
    pub fn kill_session(&self, name: &str) -> Result<(), TmuxError> {
        if crate::proc::pane_id_of(name).is_some() {
            return Err(TmuxError::BadArgument("name")); // pane hedefi oturumu (shell'i) kapatırdı
        }
        self.run(&["kill-session", "-t", &exact_target(name)?])
            .map(drop)
    }

    /// CLI'si çıkmış, `exec bash` ile canlı kalan oturum mu: TÜM pane'leri panel açmış ([`SPAWN_TAIL`]; elle açılmış oturum,
    /// pencere ya da bölme taşımaz), her birinde yalnız kuyruğun kabuğu (`bash`, alt süreçsiz) kalmış VE oturum
    /// [`GHOST_MIN_AGE_SECONDS`]ten eski. Her belirsizlik `false` (dokunma). `now` verilmezse şimdi.
    pub fn ghost_session(&self, name: &str, now: Option<f64>) -> bool {
        // `-u`: C yerelinde sekme `_` olurdu (TBD#366 P5).
        let Ok(out) = exact_target(name).and_then(|target| {
            self.text_utf8(&["list-panes", "-s", "-t", &target, "-F", GHOST_FORMAT])
        }) else {
            return false;
        };
        let now = now.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64())
        });
        ghost_rows(&out, now, left_shell)
    }
}

/// Kuyruğun çalıştırdığı `bash`in kendisi mi, alt süreçsiz mi; okunamazsa `false`.
fn left_shell(pid: &str) -> bool {
    let Ok(id) = pid.parse() else {
        return false;
    };
    cmdline(id).is_some_and(|argv| argv == ["bash"]) && pid_childless(pid)
}

/// `komut\toluşma\tpid\tpanelin mi` satırlarından hayalet kararı.
fn ghost_rows(out: &str, now: f64, left_shell: impl Fn(&str) -> bool) -> bool {
    if !now.is_finite() {
        return false;
    }
    let rows: Vec<Vec<&str>> = py_splitlines(out)
        .into_iter()
        .filter(|l| !py_strip(l).is_empty())
        .map(|l| l.split('\t').collect())
        .collect();
    if rows.is_empty() || rows.iter().any(|r| r.len() != 4 || r[3] != "1") {
        return false;
    }
    let mut oldest = f64::INFINITY;
    for (i, row) in rows.iter().enumerate() {
        // Python `float()` = Unicode boşluk kırpma (U+001C..U+001F hariç), `str::trim` ile aynı.
        let Ok(created) = row[1].trim().parse::<f64>() else {
            return false;
        };
        // `nan`/`inf` yaş kanıtı değildir: belirsizlik `false`.
        if !created.is_finite() {
            return false;
        }
        if i == 0 || created < oldest {
            oldest = created;
        }
    }
    if !rows.iter().all(|r| GHOST_SHELLS.contains(&r[0])) || (now - oldest) < GHOST_MIN_AGE_SECONDS
    {
        return false;
    }
    rows.iter().all(|r| left_shell(r[2]))
}

/// Süreç PATH'i. UTF-8 olmayan girdi kayıplı çevrilir: bozulan yol var olmayacağından süzgeçte atılır.
fn process_path() -> Option<String> {
    std::env::var_os("PATH").map(|v| v.to_string_lossy().into_owned())
}

/// Oturumu açan tmux istemcisine verilecek süzülmüş PATH (TBD#450); güvenilir girdi yoksa "" (dokunulmaz).
///
/// py: tmux_backend._client_path
fn client_path(path: Option<&str>) -> String {
    cops_state::paths::trusted_path_env(path.unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_000_000.0;

    fn ghost(out: &str, childless: bool) -> bool {
        ghost_rows(out, NOW, |_| childless)
    }

    #[test]
    fn old_bare_bash_is_ghost() {
        assert!(ghost("bash\t999900\t42\t1\n", true));
    }

    #[test]
    fn non_finite_time_is_not_ghost() {
        for created in ["nan", "inf", "-inf"] {
            assert!(
                !ghost(&format!("bash\t{created}\t42\t1\n"), true),
                "{created}"
            );
        }
        assert!(!ghost("bash\t999900\t42\t1\nbash\tnan\t43\t1\n", true));
        assert!(!ghost_rows("bash\t999900\t42\t1\n", f64::NAN, |_| true));
        assert!(!ghost_rows("bash\t999900\t42\t1\n", f64::INFINITY, |_| {
            true
        }));
    }

    #[test]
    fn which_matches_python_on_empty_path_and_permissions() {
        use std::os::unix::fs::PermissionsExt;
        // Boş `PATH`: çalışma dizinindeki dosya aranmaz (cwd = crate dizini, `Cargo.toml` var).
        assert!(!executable_on_path(OsStr::new(""), "Cargo.toml"));
        assert!(executable_on_path(OsStr::new("/bin:/usr/bin"), "sh"));
        let dir = std::env::temp_dir().join(format!("cops-tmux-which-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tmux");
        std::fs::write(&file, "").unwrap();
        // Yalnız "diğerleri" çalıştırabilir: sahibi olan bu süreç çalıştıramaz (root hariç).
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o601)).unwrap();
        let found = executable_on_path(dir.as_os_str(), "tmux");
        std::fs::remove_dir_all(&dir).unwrap();
        // SAFETY: yan etkisiz sistem sorgusu.
        assert_eq!(found, unsafe { libc::getuid() } == 0);
    }

    #[test]
    fn live_cli_is_not_ghost() {
        assert!(!ghost("claude\t999900\t42\t1\n", true));
    }

    #[test]
    fn young_session_is_not_ghost() {
        assert!(!ghost("bash\t999995\t42\t1\n", true));
    }

    #[test]
    fn bash_with_child_is_not_ghost() {
        assert!(!ghost("bash\t999900\t42\t1\n", false));
    }

    #[test]
    fn empty_or_garbage_is_not_ghost() {
        for out in [
            "",
            "bash\n",
            "bash\tx\t42\t1\n",
            "bash\t999900\t42\n",
            "bash\t999900\t42\t1\textra\n",
        ] {
            assert!(!ghost(out, true), "{out:?}");
        }
    }

    #[test]
    fn pane_not_opened_by_the_panel_is_not_ghost() {
        for mark in ["0", "", "#{m:x}"] {
            assert!(!ghost(&format!("bash\t999900\t42\t{mark}\n"), true));
        }
        assert!(!ghost("bash\t999900\t42\t1\nbash\t999900\t43\t0\n", true));
    }

    #[test]
    fn mixed_panes_are_not_ghost() {
        assert!(!ghost("bash\t999900\t42\t1\nnode\t999900\t43\t1\n", true));
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("abc_1-./:=@%+,"), "abc_1-./:=@%+,");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("we'ird"), "'we'\"'\"'ird'");
        assert_eq!(shell_quote("ş"), "'ş'");
    }
}
