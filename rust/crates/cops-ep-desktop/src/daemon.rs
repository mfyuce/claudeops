//! `remote_desktop.py` daemon yaşam döngüsü (`start`, `stop`, `status`, `current_port`, `current_token`)
//! ve `POST /api/desktop/start` / `POST /api/desktop/stop` HTTP kancaları.
//!
//! Sistem çağrıları (süreç başlatma, sinyal, `/proc` okuma, TCP port yoklama, saat/bekleme, ortam değişkenleri,
//! yapılandırma ve rastgele token üretimi) [`DaemonSys`] trait'i arkasındadır; testler sahte gerçekleme ve
//! geçici dizin kullanarak hiçbir gerçek süreci etkilemeden tüm yolları sınar.

use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, Map};
use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const START_PATH: &str = "/api/desktop/start";
pub const STOP_PATH: &str = "/api/desktop/stop";
/// Durum dizininde bu dosya varsa (açılışta) `POST /api/desktop/start|stop` Rust'ta kaydedilir; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_desktop_daemon";

pub const DEFAULT_PORT: u16 = 8877;
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(120);
pub const PORT_WAIT: Duration = Duration::from_secs(5);
pub const KILL_WAIT: Duration = Duration::from_secs(5);
pub const KILL_REAP_WAIT: Duration = Duration::from_secs(2);
pub const FOREIGN_PORT_WAIT: Duration = Duration::from_secs(3);
pub const POLL_INTERVAL: Duration = Duration::from_millis(100);
pub const PORT_CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
pub const METADATA_TIMEOUT: Duration = Duration::from_secs(15);
pub const SYSTEMCTL_TIMEOUT: Duration = Duration::from_secs(3);

pub const PID_FILE_NAME: &str = "remote_desktop.pid";
pub const TOKEN_FILE_NAME: &str = "remote_desktop.token";
pub const LOG_NAME: &str = "remote_desktop.log";
pub const LOG_MAX_BYTES: u64 = 1024 * 1024;
pub const X11_SOCKET_DIR: &str = "/tmp/.X11-unix";
pub const DAEMON_NAMES: [&str; 2] = ["uzakgoz", "screenshare"];

const BODY_LIMIT: usize = 2 * 1024 * 1024;
const LOG_TAIL_MAX_READ: u64 = 64 * 1024;

/// `settings.uzakgoz_config()` eşdeğeri.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UzakgozConfig {
    pub dir: Option<PathBuf>,
    pub bin: Option<PathBuf>,
    pub port: Option<u16>,
}

/// Çalışma zamanında güncel [`UzakgozConfig`] sağlayan geri çağırım.
pub type ConfigProvider = Arc<dyn Fn() -> UzakgozConfig + Send + Sync>;

/// `/ws` uyandırma çağrısı (`web.py` `_json_notify` -> `web_ws.notify_status_changed()`).
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// PID/token/ikili/X11/`/proc` yolları. Günlük yolu Python'daki gibi `token_file` üst dizininden türetilir.
#[derive(Debug, Clone)]
pub struct DaemonPaths {
    pub pid_file: PathBuf,
    pub token_file: PathBuf,
    pub local_bin: PathBuf,
    pub x11_socket_dir: PathBuf,
    pub proc_root: PathBuf,
}

impl DaemonPaths {
    pub fn from_dirs(state_dir: &Path, repo_dir: &Path) -> Self {
        Self {
            pid_file: state_dir.join(PID_FILE_NAME),
            token_file: state_dir.join(TOKEN_FILE_NAME),
            local_bin: repo_dir.join("bin").join("uzakgoz"),
            x11_socket_dir: PathBuf::from(X11_SOCKET_DIR),
            proc_root: PathBuf::from("/proc"),
        }
    }

    pub fn log_path(&self) -> PathBuf {
        self.token_file
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(LOG_NAME)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Check,
    Term,
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalError {
    NoSuchProcess,
    PermissionDenied,
    Other(i32),
}

#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug)]
pub enum CmdError {
    Timeout,
    Io(io::Error),
}

/// Başlatılan daemon çocuk süreci soyutlaması (`subprocess.Popen` eşdeğeri).
pub trait ChildProcess: Send {
    fn id(&self) -> u32;
    /// Çalışıyorsa `None`, çıktıysa çıkış kodu (Unix'te sinyalle sonlandıysa `-sig`).
    fn try_wait(&mut self) -> Option<i32>;
    /// `SIGTERM` gönderir.
    fn terminate(&mut self) -> io::Result<()>;
    /// `SIGKILL` gönderir.
    fn kill(&mut self) -> io::Result<()>;
    /// `timeout` süresince sürecin kapanmasını bekler; kapandıysa `true`, zaman aşımında `false`.
    fn wait_timeout(&mut self, timeout: Duration) -> bool;
}

/// Tüm sistem çağrılarını (süreç, sinyal, `/proc`, TCP port, saat, ortam, yapılandırma) kapsayan trait.
pub trait DaemonSys: Send + Sync {
    fn uzakgoz_config(&self) -> UzakgozConfig;
    fn env_vars(&self) -> BTreeMap<String, String>;
    fn now(&self) -> Duration;
    fn sleep(&self, dur: Duration);
    fn port_open(&self, port: u16, timeout: Duration) -> bool;
    fn send_signal(&self, pid: u32, sig: Signal) -> Result<(), SignalError>;
    fn current_uid(&self) -> u32;
    fn proc_dir_exists(&self, proc_root: &Path) -> bool;
    fn proc_list_pids(&self, proc_root: &Path) -> io::Result<Vec<u32>>;
    fn proc_uid(&self, proc_root: &Path, pid: u32) -> io::Result<u32>;
    fn proc_exe(&self, proc_root: &Path, pid: u32) -> io::Result<PathBuf>;
    fn proc_cmdline(&self, proc_root: &Path, pid: u32) -> io::Result<Vec<u8>>;
    fn realpath(&self, path: &Path) -> PathBuf;
    fn path_exists(&self, path: &Path) -> bool;
    fn is_file(&self, path: &Path) -> bool;
    fn is_writable(&self, path: &Path) -> bool;
    fn list_dir_names(&self, dir: &Path) -> io::Result<Vec<String>>;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    fn run_cmd(&self, argv: &[String], timeout: Duration) -> Result<CmdOutput, CmdError>;
    fn spawn_daemon(
        &self,
        binary: &Path,
        argv: &[String],
        env: &BTreeMap<String, String>,
        log_file: Option<File>,
    ) -> io::Result<Box<dyn ChildProcess>>;
    fn generate_token_hex32(&self) -> String;
}

struct RealChild {
    child: Child,
    cached_exit: Option<i32>,
}

fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|s| -s))
        .unwrap_or(-1)
}

impl ChildProcess for RealChild {
    fn id(&self) -> u32 {
        self.child.id()
    }

    fn try_wait(&mut self) -> Option<i32> {
        if let Some(code) = self.cached_exit {
            return Some(code);
        }
        if let Ok(Some(st)) = self.child.try_wait() {
            let code = exit_code(st);
            self.cached_exit = Some(code);
            return Some(code);
        }
        None
    }

    fn terminate(&mut self) -> io::Result<()> {
        if self.try_wait().is_some() {
            return Ok(());
        }
        let pid = self.child.id();
        if pid == 0 || pid > i32::MAX as u32 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid pid"));
        }
        // SAFETY: Geçerli, pozitif bir child PID'ine standart POSIX SIGTERM gönderilir.
        let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(err)
        }
    }

    fn kill(&mut self) -> io::Result<()> {
        if self.try_wait().is_some() {
            return Ok(());
        }
        self.child.kill()
    }

    fn wait_timeout(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.try_wait().is_some() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Üretim sistem çağrısı gerçeklemesi.
pub struct RealSys {
    epoch: Instant,
    config: ConfigProvider,
}

impl RealSys {
    pub fn new(config: ConfigProvider) -> Self {
        Self {
            epoch: Instant::now(),
            config,
        }
    }
}

impl DaemonSys for RealSys {
    fn uzakgoz_config(&self) -> UzakgozConfig {
        (self.config)()
    }

    fn env_vars(&self) -> BTreeMap<String, String> {
        std::env::vars().collect()
    }

    fn now(&self) -> Duration {
        self.epoch.elapsed()
    }

    fn sleep(&self, dur: Duration) {
        thread::sleep(dur);
    }

    fn port_open(&self, port: u16, timeout: Duration) -> bool {
        TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), timeout).is_ok()
    }

    fn send_signal(&self, pid: u32, sig: Signal) -> Result<(), SignalError> {
        if pid == 0 || pid > i32::MAX as u32 {
            return Err(SignalError::NoSuchProcess);
        }
        let signum = match sig {
            Signal::Check => 0,
            Signal::Term => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };
        // SAFETY: `pid` aralığı >0 ve <= i32::MAX olarak doğrulandı; `signum` geçerli POSIX sinyalidir.
        let rc = unsafe { libc::kill(pid as libc::pid_t, signum) };
        if rc == 0 {
            return Ok(());
        }
        match io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => Err(SignalError::NoSuchProcess),
            Some(libc::EPERM) => Err(SignalError::PermissionDenied),
            Some(e) => Err(SignalError::Other(e)),
            None => Err(SignalError::Other(0)),
        }
    }

    fn current_uid(&self) -> u32 {
        // SAFETY: `getuid()` yan etkisiz, her zaman başarılı POSIX çağrısıdır.
        unsafe { libc::getuid() }
    }

    fn proc_dir_exists(&self, proc_root: &Path) -> bool {
        proc_root.is_dir()
    }

    fn proc_list_pids(&self, proc_root: &Path) -> io::Result<Vec<u32>> {
        let mut pids = Vec::new();
        for entry in std::fs::read_dir(proc_root)? {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name();
            let Some(s) = name.to_str() else { continue };
            if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(pid) = s.parse::<u32>() {
                    pids.push(pid);
                }
            }
        }
        Ok(pids)
    }

    fn proc_uid(&self, proc_root: &Path, pid: u32) -> io::Result<u32> {
        std::fs::metadata(proc_root.join(pid.to_string())).map(|m| m.uid())
    }

    fn proc_exe(&self, proc_root: &Path, pid: u32) -> io::Result<PathBuf> {
        std::fs::read_link(proc_root.join(pid.to_string()).join("exe"))
    }

    fn proc_cmdline(&self, proc_root: &Path, pid: u32) -> io::Result<Vec<u8>> {
        std::fs::read(proc_root.join(pid.to_string()).join("cmdline"))
    }

    fn realpath(&self, path: &Path) -> PathBuf {
        if let Ok(c) = std::fs::canonicalize(path) {
            return c;
        }
        path.parent()
            .zip(path.file_name())
            .and_then(|(parent, name)| std::fs::canonicalize(parent).ok().map(|p| p.join(name)))
            .unwrap_or_else(|| path.to_path_buf())
    }

    fn path_exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn is_writable(&self, path: &Path) -> bool {
        let Ok(cstr) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `cstr` NUL ile sonlanan geçerli bir C dizesidir.
        unsafe { libc::access(cstr.as_ptr(), libc::W_OK) == 0 }
    }

    fn list_dir_names(&self, dir: &Path) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let Ok(entry) = entry else { continue };
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
        Ok(names)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn run_cmd(&self, argv: &[String], timeout: Duration) -> Result<CmdOutput, CmdError> {
        let Some((prog, args)) = argv.split_first() else {
            return Err(CmdError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "empty command",
            )));
        };
        let mut child = Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(CmdError::Io)?;

        let mut out_pipe = child.stdout.take();
        let mut err_pipe = child.stderr.take();
        let out_handle = thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(ref mut p) = out_pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });
        let err_handle = thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(ref mut p) = err_pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });

        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = out_handle.join();
                        let _ = err_handle.join();
                        return Err(CmdError::Timeout);
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err(CmdError::Io(e));
                }
            }
        };

        let stdout_bytes = out_handle.join().unwrap_or_default();
        let stderr_bytes = err_handle.join().unwrap_or_default();
        Ok(CmdOutput {
            code: exit_code(status),
            stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        })
    }

    fn spawn_daemon(
        &self,
        binary: &Path,
        argv: &[String],
        env: &BTreeMap<String, String>,
        log_file: Option<File>,
    ) -> io::Result<Box<dyn ChildProcess>> {
        let mut cmd = Command::new(binary);
        if argv.len() > 1 {
            cmd.args(&argv[1..]);
        }
        cmd.env_clear().envs(env).stdin(Stdio::null());
        match log_file {
            Some(f) => {
                if let Ok(f_err) = f.try_clone() {
                    cmd.stdout(Stdio::from(f)).stderr(Stdio::from(f_err));
                } else {
                    cmd.stdout(Stdio::from(f)).stderr(Stdio::null());
                }
            }
            None => {
                cmd.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
        let child = cmd.spawn()?;
        Ok(Box::new(RealChild {
            child,
            cached_exit: None,
        }))
    }

    fn generate_token_hex32(&self) -> String {
        let mut bytes = [0u8; 32];
        let mut f = File::open("/dev/urandom").expect("/dev/urandom acilamadi");
        f.read_exact(&mut bytes).expect("/dev/urandom okunamadi");
        let mut out = String::with_capacity(64);
        for b in bytes {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{b:02x}");
        }
        out
    }
}

struct State {
    token: Option<String>,
    proc: Option<Box<dyn ChildProcess>>,
    port: Option<u16>,
    adopted_pid: Option<u32>,
}

/// `remote_desktop.py` bellek-içi durumu ve kilitli yaşam döngüsü yöneticisi.
pub struct DaemonManager {
    paths: DaemonPaths,
    sys: Arc<dyn DaemonSys>,
    port_wait: Duration,
    state: Mutex<State>,
}

impl DaemonManager {
    pub fn new(paths: DaemonPaths, sys: Arc<dyn DaemonSys>) -> Self {
        Self {
            paths,
            sys,
            port_wait: PORT_WAIT,
            state: Mutex::new(State {
                token: None,
                proc: None,
                port: None,
                adopted_pid: None,
            }),
        }
    }

    pub fn with_port_wait(mut self, port_wait: Duration) -> Self {
        self.port_wait = port_wait;
        self
    }

    pub fn paths(&self) -> &DaemonPaths {
        &self.paths
    }

    /// Python `_lock.locked()` eşdeğeri: kilit şu an tutuluyorsa `true`.
    pub fn is_locked(&self) -> bool {
        self.state.try_lock().is_err()
    }

    /// Python `_pid_alive(pid)` eşdeğeri (`EPERM` = başka kullanıcının süreci -> `false`).
    pub fn pid_alive(&self, pid: u32) -> bool {
        self.sys.send_signal(pid, Signal::Check).is_ok()
    }

    /// Python `_is_screenshare(pid)` eşdeğeri.
    pub fn is_screenshare(&self, pid: u32) -> bool {
        match self.sys.proc_cmdline(&self.paths.proc_root, pid) {
            Ok(bytes) => {
                let argv0 = bytes.split(|&b| b == 0).next().unwrap_or(&[]);
                let s = String::from_utf8_lossy(argv0);
                let base = s.rsplit('/').next().unwrap_or("");
                DAEMON_NAMES.contains(&base)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(_) => !self.sys.proc_dir_exists(&self.paths.proc_root),
        }
    }

    /// Python `_kill_pid(pid)` eşdeğeri: PID-exact `SIGTERM`, 5 sn bekleme, hâlâ bizim ikilimizse `SIGKILL`.
    pub fn kill_pid(&self, pid: u32) {
        if !self.is_screenshare(pid) {
            return;
        }
        match self.sys.send_signal(pid, Signal::Term) {
            Ok(()) => {}
            Err(SignalError::NoSuchProcess | SignalError::PermissionDenied | SignalError::Other(_)) => {
                return;
            }
        }
        let deadline = self.sys.now() + KILL_WAIT;
        while self.sys.now() < deadline {
            if !self.pid_alive(pid) {
                return;
            }
            self.sys.sleep(POLL_INTERVAL);
        }
        if self.is_screenshare(pid) {
            let _ = self.sys.send_signal(pid, Signal::Kill);
        }
    }

    /// Python `_find_foreign_daemon(port, binary)` eşdeğeri.
    pub fn find_foreign_daemon(&self, port: u16, binary: &Path) -> Option<u32> {
        let want = self.sys.realpath(binary);
        let uid = self.sys.current_uid();
        let pids = self.sys.proc_list_pids(&self.paths.proc_root).ok()?;
        let port_str = port.to_string();
        for pid in pids {
            let Ok(owner) = self.sys.proc_uid(&self.paths.proc_root, pid) else {
                continue;
            };
            if owner != uid {
                continue;
            }
            let Ok(exe_raw) = self.sys.proc_exe(&self.paths.proc_root, pid) else {
                continue;
            };
            let exe_lossy = exe_raw.to_string_lossy();
            let exe_clean = match exe_lossy.strip_suffix(" (deleted)") {
                Some(stripped) => PathBuf::from(stripped),
                None => exe_raw,
            };
            let Ok(cmdline) = self.sys.proc_cmdline(&self.paths.proc_root, pid) else {
                continue;
            };
            let mut parts = cmdline.split(|&b| b == 0);
            let _argv0 = parts.next();
            let Some(argv1) = parts.next() else {
                continue;
            };
            if self.sys.realpath(&exe_clean) == want
                && String::from_utf8_lossy(argv1) == port_str
            {
                return Some(pid);
            }
        }
        None
    }

    /// Python `_resolve_binary(manifest)` eşdeğeri (yalnız `release/uzakgoz`, eski `screenshare` aranmaz).
    pub fn resolve_binary(&self, manifest: Option<&Path>) -> Option<PathBuf> {
        let owned;
        let manifest_path = match manifest {
            Some(m) => m,
            None => {
                owned = self.manifest_path()?;
                &owned
            }
        };
        let argv = vec![
            "cargo".to_string(),
            "metadata".to_string(),
            "--manifest-path".to_string(),
            manifest_path.to_string_lossy().into_owned(),
            "--format-version=1".to_string(),
            "--no-deps".to_string(),
        ];
        let out = self.sys.run_cmd(&argv, METADATA_TIMEOUT).ok()?;
        if out.code != 0 {
            return None;
        }
        let parsed = Json::parse(&out.stdout).ok()?;
        let target_dir = parsed.as_object()?.get("target_directory")?.as_str()?;
        let new = PathBuf::from(target_dir).join("release").join("uzakgoz");
        self.sys.path_exists(&new).then_some(new)
    }

    /// Python `_systemd_user_env()` eşdeğeri.
    pub fn systemd_user_env(&self) -> BTreeMap<String, String> {
        let argv = vec![
            "systemctl".to_string(),
            "--user".to_string(),
            "show-environment".to_string(),
        ];
        let Ok(out) = self.sys.run_cmd(&argv, SYSTEMCTL_TIMEOUT) else {
            return BTreeMap::new();
        };
        if out.code != 0 {
            return BTreeMap::new();
        }
        let mut map = BTreeMap::new();
        for line in out.stdout.lines() {
            if let Some((k, v)) = line.split_once('=') {
                if matches!(k, "DISPLAY" | "XAUTHORITY") && !v.is_empty() {
                    map.insert(k.to_string(), v.to_string());
                }
            }
        }
        map
    }

    /// Python `_first_x_display()` eşdeğeri.
    pub fn first_x_display(&self) -> Option<String> {
        let names = self.sys.list_dir_names(&self.paths.x11_socket_dir).ok()?;
        let mut nums: Vec<u32> = names
            .iter()
            .filter_map(|n| {
                let rest = n.strip_prefix('X')?;
                if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                    rest.parse::<u32>().ok()
                } else {
                    None
                }
            })
            .collect();
        nums.sort_unstable();
        for n in nums {
            let sock = self.paths.x11_socket_dir.join(format!("X{n}"));
            if self.sys.is_writable(&sock) {
                return Some(format!(":{n}"));
            }
        }
        None
    }

    /// Python `_child_env(token)` eşdeğeri.
    pub fn child_env(&self, token: &str) -> BTreeMap<String, String> {
        let mut env = self.sys.env_vars();
        let missing: Vec<&str> = ["DISPLAY", "XAUTHORITY"]
            .into_iter()
            .filter(|k| matches!(env.get(*k).map(String::as_str), None | Some("")))
            .collect();
        if !missing.is_empty() {
            let sysenv = self.systemd_user_env();
            for k in missing {
                if let Some(v) = sysenv.get(k).filter(|v| !v.is_empty()) {
                    env.insert(k.to_string(), v.clone());
                }
            }
        }
        if matches!(env.get("DISPLAY").map(String::as_str), None | Some("")) {
            if let Some(d) = self.first_x_display() {
                env.insert("DISPLAY".to_string(), d);
            }
        }
        env.insert("UZAKGOZ_TOKEN".to_string(), token.to_string());
        env
    }

    /// Python `_open_log()` eşdeğeri: `LOG_MAX_BYTES` aşılmışsa `.1`'e devirir, `0600` append açar.
    pub fn open_log(&self) -> (Option<File>, u64) {
        let path = self.paths.log_path();
        let rotated = std::fs::metadata(&path)
            .map(|m| m.len() > LOG_MAX_BYTES)
            .unwrap_or(false);
        if rotated {
            let backup = append_suffix(&path, ".1");
            if std::fs::rename(&path, &backup).is_err() {
                return (None, 0);
            }
        }
        let file = match OpenOptions::new()
            .write(true)
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(f) => f,
            Err(_) => return (None, 0),
        };
        if file
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .is_err()
        {
            return (None, 0);
        }
        let offset = match file.metadata() {
            Ok(m) => m.len(),
            Err(_) => return (None, 0),
        };
        (Some(file), offset)
    }

    /// Python `status()` eşdeğeri: `{"running": bool, "port": int | null}`.
    pub fn status(&self) -> Json {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.adopt_if_orphaned(&mut st);
        let running =
            st.proc.as_mut().is_some_and(|p| p.try_wait().is_none()) || st.adopted_pid.is_some();
        let port_json = if running {
            st.port.map_or_else(json_null, |p| Json::Int(i64::from(p)))
        } else {
            json_null()
        };
        obj(vec![
            ("running", Json::Bool(running)),
            ("port", port_json),
        ])
    }

    /// Python `current_token()` eşdeğeri.
    pub fn current_token(&self) -> Option<String> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.adopt_if_orphaned(&mut st);
        let running =
            st.proc.as_mut().is_some_and(|p| p.try_wait().is_none()) || st.adopted_pid.is_some();
        if running {
            st.token.clone()
        } else {
            None
        }
    }

    /// Python `current_port()` eşdeğeri.
    pub fn current_port(&self) -> Option<u16> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.adopt_if_orphaned(&mut st);
        let running =
            st.proc.as_mut().is_some_and(|p| p.try_wait().is_none()) || st.adopted_pid.is_some();
        if running {
            st.port
        } else {
            None
        }
    }

    /// Tek kilit altında çalışan `(port, token)` çifti (`cops_ep_desktop::Daemon` köprüsü için).
    pub fn current_daemon(&self) -> Option<(u16, String)> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.adopt_if_orphaned(&mut st);
        let running =
            st.proc.as_mut().is_some_and(|p| p.try_wait().is_none()) || st.adopted_pid.is_some();
        if running {
            Some((st.port?, st.token.clone()?))
        } else {
            None
        }
    }

    /// Python `start(port=None)` eşdeğeri.
    pub fn start(&self, port: Option<u16>) -> Json {
        let cfg = self.sys.uzakgoz_config();
        let port = port
            .filter(|&p| p != 0)
            .or_else(|| cfg.port.filter(|&p| p != 0))
            .unwrap_or(DEFAULT_PORT);

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.adopt_if_orphaned(&mut st);
        if st.proc.as_mut().is_some_and(|p| p.try_wait().is_none()) {
            return obj(vec![
                ("ok", Json::Bool(true)),
                ("already_running", Json::Bool(true)),
                (
                    "port",
                    st.port.map_or_else(json_null, |p| Json::Int(i64::from(p))),
                ),
            ]);
        }
        if st.adopted_pid.is_some() {
            return obj(vec![
                ("ok", Json::Bool(true)),
                ("already_running", Json::Bool(true)),
                (
                    "port",
                    st.port.map_or_else(json_null, |p| Json::Int(i64::from(p))),
                ),
                ("adopted", Json::Bool(true)),
            ]);
        }

        let binary: Option<PathBuf> = if let Some(bin) = cfg.bin.clone().filter(|b| !b.as_os_str().is_empty())
        {
            Some(bin)
        } else if self.sys.is_file(&self.paths.local_bin) {
            Some(self.paths.local_bin.clone())
        } else {
            let Some(manifest) = self.manifest_path_from(&cfg) else {
                return err_json(
                    "uzakgoz kaynağı ya da ikilisi bulunamadı (ayar uzakgoz.dir/bin ya da ~/work/projects/tmp/uzakgoz)",
                );
            };
            let argv = vec![
                "cargo".to_string(),
                "build".to_string(),
                "--release".to_string(),
                "--manifest-path".to_string(),
                manifest.to_string_lossy().into_owned(),
            ];
            let build = match self.sys.run_cmd(&argv, BUILD_TIMEOUT) {
                Ok(out) => out,
                Err(CmdError::Timeout) => return err_json("cargo build zaman aşımına uğradı"),
                Err(CmdError::Io(e)) => return err_json(&format!("cargo çalıştırılamadı: {e}")),
            };
            if build.code != 0 {
                return err_json(&format!(
                    "cargo build başarısız:\n{}",
                    tail_chars(&build.stderr, 2000)
                ));
            }
            self.resolve_binary(Some(&manifest))
        };

        let binary = match binary {
            None => return err_json("binary bulunamadı (None)"),
            Some(b) if !self.sys.path_exists(&b) => {
                return err_json(&format!("binary bulunamadı ({})", b.display()));
            }
            Some(b) => b,
        };

        let mut held = self.sys.port_open(port, PORT_CONNECT_TIMEOUT);
        if held {
            if let Some(foreign) = self.find_foreign_daemon(port, &binary) {
                self.kill_pid(foreign);
                let end = self.sys.now() + FOREIGN_PORT_WAIT;
                while self.sys.now() < end {
                    held = self.sys.port_open(port, PORT_CONNECT_TIMEOUT);
                    if !held {
                        break;
                    }
                    self.sys.sleep(POLL_INTERVAL);
                }
            }
        }
        if held {
            return err_json(&format!("port {port} başka bir süreç tarafından kullanılıyor"));
        }

        let token = self.sys.generate_token_hex32();
        let env = self.child_env(&token);
        if matches!(env.get("DISPLAY").map(String::as_str), None | Some("")) {
            return err_json(
                "X ekranı (DISPLAY) bulunamadı: servis ortamında, systemd kullanıcı ortamında ve /tmp/.X11-unix'te yok; grafik oturum açık mı?",
            );
        }
        if let Err(e) = self.write_token_file(&token) {
            return err_json(&format!("token dosyası yazılamadı: {}", py_os_error_name(&e)));
        }

        let (log_file, log_off) = self.open_log();
        let argv = vec![
            binary.to_string_lossy().into_owned(),
            port.to_string(),
            "--input".to_string(),
        ];
        let proc = match self.sys.spawn_daemon(&binary, &argv, &env, log_file) {
            Ok(p) => p,
            Err(e) => {
                self.clear_token(&mut st);
                return err_json(&format!("uzakgoz başlatılamadı: {e}"));
            }
        };
        st.proc = Some(proc);
        st.port = Some(port);
        st.token = Some(token);

        let deadline = self.sys.now() + self.port_wait;
        while self.sys.now() < deadline {
            if let Some(code) = st.proc.as_mut().and_then(|p| p.try_wait()) {
                st.proc = None;
                st.port = None;
                self.clear_token(&mut st);
                return err_json(&self.with_log(
                    &format!("uzakgoz hemen çöktü (exit={code})"),
                    log_off,
                ));
            }
            if self.sys.port_open(port, PORT_CONNECT_TIMEOUT)
                && st.proc.as_mut().is_some_and(|p| p.try_wait().is_none())
            {
                let pid = st.proc.as_ref().map_or(0, |p| p.id());
                self.write_pid_file(pid, port);
                return obj(vec![
                    ("ok", Json::Bool(true)),
                    ("port", Json::Int(i64::from(port))),
                ]);
            }
            self.sys.sleep(POLL_INTERVAL);
        }

        let proc = st.proc.take();
        st.port = None;
        self.clear_token(&mut st);
        if let Some(mut p) = proc {
            let _ = p.terminate();
            if !p.wait_timeout(KILL_WAIT) {
                let _ = p.kill();
                let _ = p.wait_timeout(KILL_REAP_WAIT);
            }
        }
        err_json(&self.with_log("uzakgoz port'u açmadı (timeout)", log_off))
    }

    /// Python `stop()` eşdeğeri: dosya temizliği kilit İÇİNDE, sinyal/bekleme kilit DIŞINDA yapılır (NP-4).
    pub fn stop(&self) -> Json {
        let (proc, adopted_pid) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            self.adopt_if_orphaned(&mut st);
            if st.proc.is_none() && st.adopted_pid.is_none() {
                return obj(vec![
                    ("ok", Json::Bool(true)),
                    ("already_stopped", Json::Bool(true)),
                ]);
            }
            let proc = st.proc.take();
            let adopted_pid = st.adopted_pid.take();
            st.port = None;
            // Kilit İÇİNDE: bırakıldıktan sonra silinseydi araya giren start()'ın yeni token/pid dosyası yok olurdu (NP-4).
            self.clear_pid_file();
            self.clear_token(&mut st);
            (proc, adopted_pid)
        };

        if let Some(mut p) = proc {
            if p.try_wait().is_some() {
                return obj(vec![
                    ("ok", Json::Bool(true)),
                    ("already_stopped", Json::Bool(true)),
                ]);
            }
            let _ = p.terminate();
            if !p.wait_timeout(KILL_WAIT) {
                let _ = p.kill();
                let _ = p.wait_timeout(KILL_REAP_WAIT);
            }
            return obj(vec![("ok", Json::Bool(true))]);
        }

        if let Some(pid) = adopted_pid {
            self.kill_pid(pid);
        }
        obj(vec![("ok", Json::Bool(true))])
    }

    fn manifest_path(&self) -> Option<PathBuf> {
        let cfg = self.sys.uzakgoz_config();
        self.manifest_path_from(&cfg)
    }

    fn manifest_path_from(&self, cfg: &UzakgozConfig) -> Option<PathBuf> {
        cfg.dir
            .as_ref()
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.join("Cargo.toml"))
    }

    fn write_pid_file(&self, pid: u32, port: u16) {
        let _ = std::fs::write(&self.paths.pid_file, format!("{pid} {port}\n"));
    }

    fn clear_pid_file(&self) {
        let _ = self.sys.remove_file(&self.paths.pid_file);
    }

    fn write_token_file(&self, token: &str) -> io::Result<()> {
        let tmp = append_suffix(&self.paths.token_file, ".tmp");
        let res = (|| -> io::Result<()> {
            let mut f = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(token.as_bytes())?;
            drop(f);
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
            std::fs::rename(&tmp, &self.paths.token_file)?;
            Ok(())
        })();
        if res.is_err() {
            let _ = self.sys.remove_file(&tmp);
        }
        res
    }

    fn read_token_file(&self) -> Option<String> {
        let raw = std::fs::read_to_string(&self.paths.token_file).ok()?;
        let t = raw.trim();
        (!t.is_empty()).then(|| t.to_string())
    }

    fn clear_token(&self, st: &mut State) {
        st.token = None;
        let _ = self.sys.remove_file(&self.paths.token_file);
    }

    fn adopt_if_orphaned(&self, st: &mut State) {
        if let Some(pid) = st.adopted_pid {
            if !(self.pid_alive(pid) && self.is_screenshare(pid)) {
                st.adopted_pid = None;
                st.port = None;
                self.clear_pid_file();
                self.clear_token(st);
            }
            return;
        }
        if st.proc.is_some() {
            return;
        }
        let Ok(raw) = std::fs::read_to_string(&self.paths.pid_file) else {
            return;
        };
        let parts: Vec<&str> = raw.split_whitespace().collect();
        if parts.len() != 2 {
            return;
        }
        let (Ok(pid), Ok(port)) = (parts[0].parse::<u32>(), parts[1].parse::<u16>()) else {
            return;
        };
        if self.pid_alive(pid)
            && self.is_screenshare(pid)
            && self.sys.port_open(port, PORT_CONNECT_TIMEOUT)
        {
            let Some(tok) = self.read_token_file() else {
                // Token'sız eski yetim: sahiplenme, durdur.
                self.kill_pid(pid);
                self.clear_pid_file();
                return;
            };
            st.adopted_pid = Some(pid);
            st.port = Some(port);
            st.token = Some(tok);
        } else {
            self.clear_pid_file();
        }
    }

    fn log_tail(&self, offset: u64, lines: usize) -> String {
        let Ok(mut f) = File::open(self.paths.log_path()) else {
            return String::new();
        };
        if f.seek(SeekFrom::Start(offset)).is_err() {
            return String::new();
        }
        let mut buf = Vec::new();
        if f.take(LOG_TAIL_MAX_READ).read_to_end(&mut buf).is_err() {
            return String::new();
        }
        let text = String::from_utf8_lossy(&buf);
        let rows: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .collect();
        let start = rows.len().saturating_sub(lines);
        rows[start..].join("\n")
    }

    fn with_log(&self, msg: &str, offset: u64) -> String {
        let tail = self.log_tail(offset, 3);
        if tail.is_empty() {
            msg.to_string()
        } else {
            format!(
                "{msg}\ndaemon günlüğü ({}):\n{tail}",
                self.paths.log_path().display()
            )
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Start,
    Stop,
}

/// `POST /api/desktop/start` ve `POST /api/desktop/stop` için [`RouteHook`] (`cops-ep-diag` kalıbı).
///
/// İmzalı iletim (`x-cops-fwd*`), geçersiz/bozuk gövde ya da nesne olmayan JSON Python'a devredilir.
/// `ok == true` yanıtlarında `web.py`'deki `_json_notify` ile aynı biçimde `wake` çağrılır.
pub struct DesktopLifecycleHook {
    manager: Arc<DaemonManager>,
    wake: Wake,
    action: Action,
}

impl DesktopLifecycleHook {
    pub fn start(manager: Arc<DaemonManager>, wake: Wake) -> Self {
        Self {
            manager,
            wake,
            action: Action::Start,
        }
    }

    pub fn stop(manager: Arc<DaemonManager>, wake: Wake) -> Self {
        Self {
            manager,
            wake,
            action: Action::Stop,
        }
    }
}

fn signed_forward(view: &RequestView) -> bool {
    view.headers
        .iter()
        .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

impl RouteHook for DesktopLifecycleHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        let want = match self.action {
            Action::Start => START_PATH,
            Action::Stop => STOP_PATH,
        };
        (view.method == "POST" && view.path == want).then_some(BODY_LIMIT)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") }) // may_pass_body: çağrılmaz
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let manager = Arc::clone(&self.manager);
        let wake = Arc::clone(&self.wake);
        let action = self.action;
        Box::pin(async move {
            if signed_forward(&req.view) {
                return None;
            }
            let body = match req.body {
                Ok(b) => b,
                Err(BodyError::TooLarge) | Err(BodyError::Read) => return None,
            };
            let text = std::str::from_utf8(&body).ok()?;
            let data = Json::parse(if text.is_empty() { "{}" } else { text }).ok()?;
            let _ = data.as_object()?;
            let out = tokio::task::spawn_blocking(move || {
                let res = match action {
                    Action::Start => manager.start(None),
                    Action::Stop => manager.stop(),
                };
                if res.get("ok").and_then(Json::as_bool) == Some(true) {
                    (wake)();
                }
                res
            })
            .await
            .ok()?;
            Some(cops_ep_state::json_response(&out))
        })
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

fn err_json(msg: &str) -> Json {
    obj(vec![
        ("ok", Json::Bool(false)),
        ("error", Json::Str(msg.into())),
    ])
}

fn json_null() -> Json {
    Json::parse("null").expect("null gecerli JSON")
}

fn tail_chars(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match s.char_indices().rev().nth(max_chars - 1) {
        Some((idx, _)) => &s[idx..],
        None => s,
    }
}

fn py_os_error_name(e: &io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "PermissionError",
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::IsADirectory => "IsADirectoryError",
        io::ErrorKind::NotADirectory => "NotADirectoryError",
        _ => "OSError",
    }
}
