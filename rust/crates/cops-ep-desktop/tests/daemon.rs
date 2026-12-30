//! `daemon.rs` = `remote_desktop.py` `start`/`stop`. `py/tests/test_remote_desktop_*.py` durumlarının karşılıkları.
//! Süreçler, sinyaller, port, saat ve dış komutlar SAHTE; `/proc` ve durum dizini geçici dizinde. Hiçbir gerçek sürece
//! sinyal gitmez, cargo/uzakgoz çalışmaz. (`rewrite_path_with_token` ve web proxy testleri: `lib.rs` birim + `e2e.rs`.)
use cops_auth::authz::RequestView;
use cops_ep_desktop::daemon::*;
use cops_proxy::gate::{BodyError, RouteHook, RouteRequest};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

#[derive(Default)]
struct ChildLog {
    exit: Option<i32>,
    terms: u32,
    kills: u32,
    ignores_term: bool,
}

struct FakeChild(Arc<Mutex<ChildLog>>);

impl ChildProcess for FakeChild {
    fn id(&self) -> u32 {
        4242
    }
    fn try_wait(&mut self) -> Option<i32> {
        self.0.lock().unwrap().exit
    }
    fn terminate(&mut self) {
        let mut c = self.0.lock().unwrap();
        c.terms += 1;
        if !c.ignores_term {
            c.exit = Some(-15);
        }
    }
    fn kill(&mut self) {
        let mut c = self.0.lock().unwrap();
        c.kills += 1;
        c.exit = Some(-9);
    }
    fn wait_timeout(&mut self, _timeout: Duration) -> bool {
        self.try_wait().is_some()
    }
}

type Spawned = (Vec<String>, BTreeMap<OsString, OsString>);
type Cmd = Result<CmdOutput, CmdError>;

#[derive(Default)]
struct Fake {
    proc_root: PathBuf,
    config: Mutex<Option<DaemonConfig>>,
    env: Mutex<BTreeMap<OsString, OsString>>,
    clock: Mutex<Duration>,
    /// Sıradaki port yoklamaları; bitince `port_default`.
    ports: Mutex<VecDeque<bool>>,
    port_default: Mutex<bool>,
    /// pid -> süreç kimliği.
    procs: Mutex<BTreeMap<u32, f64>>,
    signals: Mutex<Vec<(&'static str, u32, f64)>>,
    ignores_term: Mutex<bool>,
    /// `create_time` okunduktan sonra pid'in başka sürece geçmesi.
    reuse_after_identify: Mutex<bool>,
    uid_shift: Mutex<u32>,
    cmds: Mutex<VecDeque<Cmd>>,
    ran: Mutex<Vec<(Vec<String>, Duration)>>,
    child: Arc<Mutex<ChildLog>>,
    spawned: Mutex<Vec<Spawned>>,
    spawn_error: Mutex<Option<i32>>,
    /// Açılan çocuğun günlüğe yazdığı.
    child_output: Mutex<String>,
    tokens: AtomicUsize,
    /// NP-4: silme anında kilit tutuluyor muydu.
    manager: Mutex<Weak<DaemonManager>>,
    locked_at_remove: Mutex<Vec<bool>>,
}

impl Fake {
    fn signal(&self, name: &'static str, pid: u32, ct: f64) -> bool {
        if self.procs.lock().unwrap().get(&pid) != Some(&ct) {
            return false;
        }
        self.signals.lock().unwrap().push((name, pid, ct));
        if name == "KILL" || !*self.ignores_term.lock().unwrap() {
            self.procs.lock().unwrap().remove(&pid);
            let _ = std::fs::remove_dir_all(self.proc_root.join(pid.to_string()));
        }
        true
    }
}

impl DaemonSys for Fake {
    fn uzakgoz_config(&self) -> DaemonConfig {
        self.config.lock().unwrap().clone().unwrap()
    }
    fn env_vars(&self) -> BTreeMap<OsString, OsString> {
        self.env.lock().unwrap().clone()
    }
    fn now(&self) -> Duration {
        *self.clock.lock().unwrap()
    }
    fn sleep(&self, dur: Duration) {
        *self.clock.lock().unwrap() += dur;
    }
    fn port_open(&self, _port: u16, _timeout: Duration) -> bool {
        let next = self.ports.lock().unwrap().pop_front();
        next.unwrap_or(*self.port_default.lock().unwrap())
    }
    fn create_time(&self, pid: u32) -> Option<f64> {
        let mut procs = self.procs.lock().unwrap();
        let ct = procs.get(&pid).copied()?;
        if *self.reuse_after_identify.lock().unwrap() {
            procs.insert(pid, ct + 1.0);
        }
        Some(ct)
    }
    fn term(&self, pid: u32, ct: f64) -> bool {
        self.signal("TERM", pid, ct)
    }
    fn kill9(&self, pid: u32, ct: f64) -> bool {
        self.signal("KILL", pid, ct)
    }
    fn current_uid(&self) -> u32 {
        // Geçici dizinlerin sahibi = testi koşan kullanıcı.
        std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&self.proc_root).unwrap())
            + *self.uid_shift.lock().unwrap()
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        if let Some(m) = self.manager.lock().unwrap().upgrade() {
            self.locked_at_remove.lock().unwrap().push(m.is_locked());
        }
        std::fs::remove_file(path)
    }
    fn run_cmd(&self, argv: &[String], timeout: Duration) -> Cmd {
        self.ran.lock().unwrap().push((argv.to_vec(), timeout));
        self.cmds
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(CmdError::Io(io::Error::from_raw_os_error(2))))
    }
    fn spawn_daemon(
        &self,
        _binary: &Path,
        argv: &[String],
        env: &BTreeMap<OsString, OsString>,
        log_file: Option<File>,
    ) -> io::Result<Box<dyn ChildProcess>> {
        if let Some(n) = *self.spawn_error.lock().unwrap() {
            return Err(io::Error::from_raw_os_error(n));
        }
        self.spawned
            .lock()
            .unwrap()
            .push((argv.to_vec(), env.clone()));
        if let Some(mut f) = log_file {
            f.write_all(self.child_output.lock().unwrap().as_bytes())?;
        }
        Ok(Box::new(FakeChild(self.child.clone())))
    }
    fn generate_token_hex32(&self) -> String {
        format!("{:064x}", self.tokens.fetch_add(1, Ordering::SeqCst) + 1)
    }
}

struct Env {
    dir: PathBuf,
    sys: Arc<Fake>,
    m: Arc<DaemonManager>,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn setup() -> Env {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "c6d-daemon-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["state", "repo/bin", "proc", "x11"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("uzakgoz"), "").unwrap();
    let mut paths = DaemonPaths::from_dirs(&dir.join("state"), &dir.join("repo"));
    paths.proc_root = dir.join("proc");
    paths.x11_socket_dir = dir.join("x11");
    let sys = Arc::new(Fake {
        proc_root: dir.join("proc"),
        ..Fake::default()
    });
    *sys.config.lock().unwrap() = Some(DaemonConfig {
        dir: String::new(),
        bin: dir.join("uzakgoz").to_string_lossy().into_owned(),
        port: Some(9123),
    });
    set_env(&sys, &[("DISPLAY", ":5"), ("XAUTHORITY", "/x/auth")]);
    let m = Arc::new(DaemonManager::new(paths, sys.clone()));
    Env { dir, sys, m }
}

fn set_env(sys: &Fake, vars: &[(&str, &str)]) {
    *sys.env.lock().unwrap() = vars.iter().map(|(k, v)| (k.into(), v.into())).collect();
}

fn out(code: i32, stdout: &str, stderr: &str) -> Cmd {
    Ok(CmdOutput {
        code,
        stdout: stdout.into(),
        stderr: stderr.into(),
    })
}

impl Env {
    fn proc_(&self, pid: u32, cmdline: &[u8], exe: Option<&str>) {
        let d = self.dir.join("proc").join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("cmdline"), cmdline).unwrap();
        if let Some(exe) = exe {
            let _ = std::fs::remove_file(d.join("exe"));
            std::os::unix::fs::symlink(exe, d.join("exe")).unwrap();
        }
        self.sys.procs.lock().unwrap().insert(pid, f64::from(pid));
    }
    /// Panelin yetim daemon'u: pid dosyası, süreç, açık port ve (istenirse) token.
    fn orphan(&self, token: Option<&str>) {
        std::fs::write(self.m_pid(), "4242 8123\n").unwrap();
        if let Some(t) = token {
            std::fs::write(self.m_tok(), t).unwrap();
        }
        self.proc_(4242, b"/x/bin/uzakgoz\x008123\x00--input\x00", None);
        *self.sys.port_default.lock().unwrap() = true;
    }
    fn state(&self, name: &str) -> PathBuf {
        self.dir.join("state").join(name)
    }
    fn m_pid(&self) -> PathBuf {
        self.state("remote_desktop.pid")
    }
    fn m_tok(&self) -> PathBuf {
        self.state("remote_desktop.token")
    }
    fn ports(&self, script: &[bool]) {
        *self.sys.ports.lock().unwrap() = script.iter().copied().collect();
    }
    fn signals(&self) -> Vec<(&'static str, u32, f64)> {
        self.sys.signals.lock().unwrap().clone()
    }
    fn spawns(&self) -> usize {
        self.sys.spawned.lock().unwrap().len()
    }
    /// Başarılı açılış: port önce kapalı, sonra açık.
    fn started(&self) -> String {
        self.ports(&[false, true]);
        text(&self.m.start(None))
    }
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

/// HTTP gövdesi (Python `json.dumps` biçimi).
fn text(v: &cops_state::Json) -> String {
    String::from_utf8(cops_ep_state::json_response(v).body).unwrap()
}

fn error(v: &cops_state::Json) -> String {
    assert_eq!(v.get("ok").and_then(cops_state::Json::as_bool), Some(false));
    v.get("error")
        .and_then(cops_state::Json::as_str)
        .unwrap()
        .to_string()
}

fn assert_status(e: &Env, running: bool, port: Option<u16>) {
    let s = e.m.status();
    assert_eq!(
        s.get("running").and_then(cops_state::Json::as_bool),
        Some(running),
        "{}",
        text(&s)
    );
    assert_eq!(e.m.current_port(), port);
}

// ---- adopt ----

#[test]
fn alive_daemon_with_open_port_is_adopted_and_token_restored() {
    let e = setup();
    e.orphan(Some("abc123\n"));
    assert_status(&e, true, Some(8123));
    assert_eq!(e.m.current_token().as_deref(), Some("abc123"));
    let r = e.m.start(None);
    assert!(text(&r).contains("adopted"), "{}", text(&r));
    assert_eq!(e.spawns(), 0);
}

#[test]
fn reused_or_bogus_pid_is_not_adopted() {
    for line in ["4242 8123\n", "-1 8123\n", "99999999999 8123\n"] {
        let e = setup();
        e.orphan(Some("t"));
        e.proc_(4242, b"/usr/bin/python3\0", None);
        std::fs::write(e.m_pid(), line).unwrap();
        assert_status(&e, false, None);
        assert!(!e.m_pid().exists(), "{line}");
        assert!(e.signals().is_empty());
    }
}

#[test]
fn adopted_orphan_that_dies_is_dropped_on_next_status() {
    let e = setup();
    e.orphan(Some("t"));
    assert_status(&e, true, Some(8123));
    std::fs::remove_dir_all(e.dir.join("proc/4242")).unwrap();
    assert_status(&e, false, None);
    assert!(!e.m_pid().exists() && !e.m_tok().exists());
}

#[test]
fn stop_clears_files_while_holding_the_lock() {
    let e = setup();
    e.orphan(Some("t"));
    assert_status(&e, true, Some(8123));
    *e.sys.manager.lock().unwrap() = Arc::downgrade(&e.m);
    assert_eq!(text(&e.m.stop()), r#"{"ok": true}"#);
    assert_eq!(*e.sys.locked_at_remove.lock().unwrap(), vec![true, true]);
    assert_eq!(e.signals(), vec![("TERM", 4242, 4242.0)]);
}

#[test]
fn stop_never_signals_a_reused_pid() {
    let e = setup();
    e.orphan(Some("t"));
    assert_status(&e, true, Some(8123));
    e.proc_(4242, b"/usr/bin/vim\0", None);
    assert!(text(&e.m.stop()).contains("already_stopped"));
    assert!(e.signals().is_empty());
}

#[test]
fn pid_reused_between_check_and_signal_is_not_signalled() {
    let e = setup();
    e.orphan(Some("t"));
    assert_status(&e, true, Some(8123));
    *e.sys.reuse_after_identify.lock().unwrap() = true;
    e.m.stop();
    assert!(e.signals().is_empty());
}

#[test]
fn stubborn_adopted_daemon_gets_sigkill_after_five_seconds() {
    let e = setup();
    e.orphan(Some("t"));
    assert_status(&e, true, Some(8123));
    *e.sys.ignores_term.lock().unwrap() = true;
    e.m.stop();
    assert_eq!(
        e.signals(),
        vec![("TERM", 4242, 4242.0), ("KILL", 4242, 4242.0)]
    );
    assert!(*e.sys.clock.lock().unwrap() >= KILL_WAIT);
}

#[test]
fn tokenless_orphan_is_killed_not_adopted() {
    let e = setup();
    e.orphan(None);
    assert_status(&e, false, None);
    assert_eq!(e.signals(), vec![("TERM", 4242, 4242.0)]);
    assert!(!e.m_pid().exists());
    assert_eq!(e.m.current_token(), None);
}

#[test]
fn daemon_names_and_pid_ownership() {
    let e = setup();
    for (pid, argv0, is) in [
        (1u32, "/x/bin/uzakgoz", true),
        (2, "/x/target/release/screenshare", true),
        (3, "uzakgoz", true),
        (4, "/usr/bin/python3", false),
    ] {
        e.proc_(pid, format!("{argv0}\x008877\0").as_bytes(), None);
        assert_eq!(e.m.is_screenshare(pid), is, "{argv0}");
    }
    assert!(!e.m.is_screenshare(999));
    assert!(e.m.pid_alive(1));
    assert!(!e.m.pid_alive(999), "yok");
    *e.sys.uid_shift.lock().unwrap() = 1;
    assert!(!e.m.pid_alive(1), "başka kullanıcı (EPERM)");
}

#[test]
fn resolve_binary_only_uzakgoz() {
    let e = setup();
    let target = e.dir.join("target");
    std::fs::create_dir_all(target.join("release")).unwrap();
    let resolve = || {
        let meta = format!(r#"{{"target_directory": "{}"}}"#, target.display());
        e.sys.cmds.lock().unwrap().push_back(out(0, &meta, ""));
        e.m.resolve_binary(Path::new("m"))
    };
    assert_eq!(resolve(), None);
    std::fs::write(target.join("release/screenshare"), "").unwrap();
    assert_eq!(resolve(), None, "eski ad aranmaz");
    std::fs::write(target.join("release/uzakgoz"), "").unwrap();
    assert_eq!(resolve(), Some(target.join("release/uzakgoz")));
}

// ---- display ortamı ----

fn var(env: &BTreeMap<OsString, OsString>, k: &str) -> Option<String> {
    env.get(std::ffi::OsStr::new(k))
        .map(|v| v.to_string_lossy().into_owned())
}

#[test]
fn child_env_fills_only_missing_values_from_systemd() {
    const SHOW: &str = "LANG=tr_TR.UTF-8\nDISPLAY=:1\nXAUTHORITY=/run/gdm/Xa\nPATH=/bin\n";
    let e = setup();
    let env = e.m.child_env("tok");
    assert_eq!(var(&env, "DISPLAY").as_deref(), Some(":5"));
    assert_eq!(var(&env, "XAUTHORITY").as_deref(), Some("/x/auth"));
    assert_eq!(var(&env, "UZAKGOZ_TOKEN").as_deref(), Some("tok"));
    assert!(e.sys.ran.lock().unwrap().is_empty(), "systemctl gereksiz");

    for (start, display) in [(vec![], ":1"), (vec![("DISPLAY", ":7")], ":7")] {
        set_env(&e.sys, &start);
        e.sys.cmds.lock().unwrap().push_back(out(0, SHOW, ""));
        let env = e.m.child_env("tok");
        assert_eq!(var(&env, "DISPLAY").as_deref(), Some(display));
        assert_eq!(var(&env, "XAUTHORITY").as_deref(), Some("/run/gdm/Xa"));
        assert_eq!(var(&env, "PATH"), None);
    }
    let (argv, timeout) = e.sys.ran.lock().unwrap()[0].clone();
    assert_eq!(argv, ["systemctl", "--user", "show-environment"]);
    assert!(timeout <= Duration::from_secs(5));
}

#[test]
fn systemctl_failures_are_ignored_and_x_socket_is_the_fallback() {
    let e = setup();
    set_env(&e.sys, &[]);
    for n in ["X10", "X2", "Xfoo", "other"] {
        std::fs::write(e.dir.join("x11").join(n), "").unwrap();
    }
    for fail in [
        Err(CmdError::Io(io::Error::from_raw_os_error(2))),
        Err(CmdError::Timeout),
        out(1, "DISPLAY=:1\n", ""),
    ] {
        e.sys.cmds.lock().unwrap().push_back(fail);
        let env = e.m.child_env("tok");
        assert_eq!(var(&env, "DISPLAY").as_deref(), Some(":2"));
        assert_eq!(var(&env, "XAUTHORITY"), None);
    }
}

#[test]
fn no_display_anywhere_refuses_without_spawn_or_token() {
    let e = setup();
    set_env(&e.sys, &[]);
    let r = e.m.start(None);
    assert!(error(&r).starts_with("X ekranı (DISPLAY) bulunamadı"));
    assert_eq!(e.spawns(), 0);
    assert!(!e.m_tok().exists());
}

// ---- start / token / günlük ----

#[test]
fn start_passes_token_by_env_only_and_writes_private_files() {
    let e = setup();
    assert_eq!(e.started(), r#"{"ok": true, "port": 9123}"#);
    let tok = e.m.current_token().unwrap();
    assert_eq!(tok.len(), 64);
    let (argv, env) = e.sys.spawned.lock().unwrap()[0].clone();
    assert_eq!(&argv[1..], ["9123", "--input"]);
    assert!(!argv.join(" ").contains(&tok));
    assert_eq!(var(&env, "UZAKGOZ_TOKEN"), Some(tok.clone()));
    assert_eq!(std::fs::read_to_string(e.m_tok()).unwrap(), tok);
    assert_eq!(std::fs::read_to_string(e.m_pid()).unwrap(), "4242 9123\n");
    assert_eq!(mode(&e.m_tok()), 0o600);
    assert_eq!(mode(&e.state("remote_desktop.log")), 0o600);
    assert!(!e.state("remote_desktop.token.tmp").exists());

    let again = e.m.start(None);
    assert_eq!(
        text(&again),
        r#"{"ok": true, "already_running": true, "port": 9123}"#
    );
    assert_eq!(e.spawns(), 1);

    assert_eq!(text(&e.m.stop()), r#"{"ok": true}"#);
    assert_eq!(e.sys.child.lock().unwrap().terms, 1);
    assert_eq!(e.sys.child.lock().unwrap().kills, 0);
    assert_eq!(e.m.current_token(), None);
    assert!(!e.m_tok().exists() && !e.m_pid().exists());
    assert_eq!(
        text(&e.m.stop()),
        r#"{"ok": true, "already_stopped": true}"#
    );
    assert!(e.signals().is_empty(), "kendi çocuğu: pid sinyali yok");

    e.sys.child.lock().unwrap().exit = None;
    e.started();
    assert_ne!(e.m.current_token(), Some(tok), "her açılışta yeni token");
}

#[test]
fn loose_old_token_tmp_ends_up_private() {
    let e = setup();
    let tmp = e.state("remote_desktop.token.tmp");
    std::fs::write(&tmp, "x").unwrap();
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o666)).unwrap();
    e.started();
    assert_eq!(mode(&e.m_tok()), 0o600);
}

#[test]
fn stop_after_child_died_reports_already_stopped() {
    let e = setup();
    e.started();
    e.sys.child.lock().unwrap().exit = Some(1);
    assert_eq!(
        text(&e.m.stop()),
        r#"{"ok": true, "already_stopped": true}"#
    );
    assert_eq!(e.sys.child.lock().unwrap().terms, 0);
}

#[test]
fn daemon_that_dies_reports_this_runs_log_tail() {
    let e = setup();
    let log = e.state("remote_desktop.log");
    std::fs::write(&log, "eski koşudan satır\n").unwrap();
    *e.sys.child_output.lock().unwrap() = "l1\nl2\r\nl3\nXOpenDisplay failed\n".into();
    e.sys.child.lock().unwrap().exit = Some(1);
    e.ports(&[false]);
    let err = error(&e.m.start(None));
    assert_eq!(
        err,
        format!(
            "uzakgoz hemen çöktü (exit=1)\ndaemon günlüğü ({}):\nl2\nl3\nXOpenDisplay failed",
            log.display()
        )
    );
    assert_eq!(e.m.current_token(), None);
    assert!(!e.m_tok().exists() && !e.m_pid().exists());
}

#[test]
fn large_log_is_rotated() {
    let e = setup();
    let log = e.state("remote_desktop.log");
    std::fs::write(&log, vec![b'x'; LOG_MAX_BYTES as usize + 1]).unwrap();
    let (file, offset) = e.m.open_log();
    assert!(file.is_some());
    assert_eq!(offset, 0);
    assert!(e.state("remote_desktop.log.1").exists());
    assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
}

#[test]
fn port_timeout_terminates_child_and_clears_state() {
    for ignores_term in [false, true] {
        let e = setup();
        e.sys.child.lock().unwrap().ignores_term = ignores_term;
        assert_eq!(error(&e.m.start(None)), "uzakgoz port'u açmadı (timeout)");
        let c = e.sys.child.lock().unwrap();
        assert_eq!((c.terms, c.kills), (1, u32::from(ignores_term)));
        drop(c);
        assert!(*e.sys.clock.lock().unwrap() >= PORT_WAIT);
        assert_status(&e, false, None);
        assert!(!e.m_tok().exists() && !e.m_pid().exists());
    }
}

#[test]
fn spawn_failure_leaves_no_token() {
    let e = setup();
    *e.sys.spawn_error.lock().unwrap() = Some(13);
    assert_eq!(
        error(&e.m.start(None)),
        format!(
            "uzakgoz başlatılamadı: [Errno 13] Permission denied: '{}'",
            e.dir.join("uzakgoz").display()
        )
    );
    assert!(!e.m_tok().exists());
}

#[test]
fn binary_and_build_errors_match_python_texts() {
    let e = setup();
    e.sys.config.lock().unwrap().as_mut().unwrap().bin = String::new();
    assert_eq!(
        error(&e.m.start(None)),
        "uzakgoz kaynağı ya da ikilisi bulunamadı (ayar uzakgoz.dir/bin ya da ~/work/projects/tmp/uzakgoz)"
    );
    e.sys.config.lock().unwrap().as_mut().unwrap().dir = "/src".into();
    let long = format!("baş{}son", "ş".repeat(2500));
    for (cmd, want) in [
        (
            Err(CmdError::Timeout),
            "cargo build zaman aşımına uğradı".to_string(),
        ),
        (
            Err(CmdError::Io(io::Error::from_raw_os_error(2))),
            "cargo çalıştırılamadı: [Errno 2] No such file or directory: 'cargo'".to_string(),
        ),
        (
            out(101, "", &long),
            format!("cargo build başarısız:\n{}son", "ş".repeat(1997)),
        ),
    ] {
        e.sys.cmds.lock().unwrap().push_back(cmd);
        assert_eq!(error(&e.m.start(None)), want);
    }
    let meta = format!(r#"{{"target_directory": "{}"}}"#, e.dir.display());
    e.sys
        .cmds
        .lock()
        .unwrap()
        .extend([out(0, "", ""), out(0, &meta, "")]);
    assert_eq!(error(&e.m.start(None)), "binary bulunamadı (None)");
    let (argv, timeout) = e.sys.ran.lock().unwrap()[3].clone();
    assert_eq!(
        argv,
        [
            "cargo",
            "build",
            "--release",
            "--manifest-path",
            "/src/Cargo.toml"
        ]
    );
    assert_eq!(timeout, BUILD_TIMEOUT);
    e.sys.config.lock().unwrap().as_mut().unwrap().bin = "/yok/uzakgoz".into();
    assert_eq!(error(&e.m.start(None)), "binary bulunamadı (/yok/uzakgoz)");
    assert_eq!(e.spawns(), 0);
}

#[test]
fn delivered_local_copy_skips_the_build() {
    let e = setup();
    e.sys.config.lock().unwrap().as_mut().unwrap().bin = String::new();
    let local = e.dir.join("repo/bin/uzakgoz");
    std::fs::write(&local, "").unwrap();
    e.started();
    assert_eq!(
        e.sys.spawned.lock().unwrap()[0].0[0],
        local.to_string_lossy()
    );
    assert!(e.sys.ran.lock().unwrap().is_empty());
}

// ---- portu tutan yabancı süreç ----

#[test]
fn foreign_daemon_needs_same_owner_binary_and_port() {
    let e = setup();
    let bin = e.dir.join("uzakgoz");
    let exe = bin.to_str().unwrap();
    e.proc_(7, b"uzakgoz\x00987\x00", Some(exe));
    assert_eq!(e.m.find_foreign_daemon(987, &bin), Some(7));
    assert_eq!(e.m.find_foreign_daemon(988, &bin), None, "başka port");
    assert_eq!(
        e.m.find_foreign_daemon(987, Path::new("/bin/true")),
        None,
        "başka ikili"
    );
    *e.sys.uid_shift.lock().unwrap() = 1;
    assert_eq!(e.m.find_foreign_daemon(987, &bin), None, "başka kullanıcı");
    *e.sys.uid_shift.lock().unwrap() = 0;
    e.proc_(7, b"uzakgoz\x00987\x00", Some(&format!("{exe} (deleted)")));
    assert_eq!(
        e.m.find_foreign_daemon(987, &bin),
        Some(7),
        "teslimle değişmiş"
    );
}

#[test]
fn foreign_same_binary_is_stopped_then_started() {
    let e = setup();
    let exe = e.dir.join("uzakgoz").to_string_lossy().into_owned();
    e.proc_(777, b"uzakgoz\x009123\x00", Some(&exe));
    e.ports(&[true, false, true]);
    assert_eq!(text(&e.m.start(None)), r#"{"ok": true, "port": 9123}"#);
    assert_eq!(e.signals(), vec![("TERM", 777, 777.0)]);
    assert!(e.m_pid().exists() && e.m_tok().exists());
}

#[test]
fn unknown_port_holder_is_refused_and_never_signalled() {
    let e = setup();
    e.proc_(777, b"nginx\x009123\x00", Some("/usr/sbin/nginx"));
    *e.sys.port_default.lock().unwrap() = true;
    assert_eq!(
        error(&e.m.start(None)),
        "port 9123 başka bir süreç tarafından kullanılıyor"
    );
    assert!(e.signals().is_empty());
    assert_eq!(e.spawns(), 0);
    assert!(!e.m_tok().exists());
}

// ---- komut koşucusu ----

/// Çocuk çıkar ama borunun ucunu arkada bir süreç tutar (sccache, rustc): süre sınırı yine işler. Hiçbir süreç
/// öldürülmez; arkadaki `sleep` kendiliğinden biter.
#[test]
fn run_cmd_timeout_holds_when_a_grandchild_keeps_the_pipe() {
    let sys = RealSys::new(Arc::new(|| DaemonConfig {
        dir: String::new(),
        bin: String::new(),
        port: None,
    }));
    let t0 = std::time::Instant::now();
    let r = sys.run_cmd(
        &["sh".into(), "-c".into(), "sleep 3 &".into()],
        Duration::from_millis(300),
    );
    assert!(matches!(r, Err(CmdError::Timeout)), "{r:?}");
    assert!(t0.elapsed() < Duration::from_secs(2));
}

// ---- HTTP kancası ----

fn request(path: &str, headers: &[(&str, &str)], body: Result<&[u8], BodyError>) -> RouteRequest {
    RouteRequest {
        view: RequestView {
            method: "POST".into(),
            path: path.into(),
            raw_query: String::new(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            client_ip: std::net::Ipv4Addr::LOCALHOST.into(),
            peer_loopback: true,
        },
        body: body.map(bytes::Bytes::copy_from_slice),
        https: false,
    }
}

#[tokio::test]
async fn hooks_answer_like_web_py_and_wake_only_on_ok() {
    let e = setup();
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    let wake: Wake = Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    });
    let start = DesktopLifecycleHook::start(e.m.clone(), wake.clone());
    let stop = DesktopLifecycleHook::stop(e.m.clone(), wake);
    assert!(start.timeout() > BUILD_TIMEOUT + PORT_WAIT + KILL_WAIT * 2);
    let view = request(STOP_PATH, &[], Ok(b"")).view;
    assert!(stop.route(&view).is_some() && start.route(&view).is_none());

    // Python cevaplar: imzalı iletim, bozuk ya da nesne olmayan gövde.
    for r in [
        request(START_PATH, &[("X-Cops-Fwd-Sig", "x")], Ok(b"{}")),
        request(START_PATH, &[], Ok(b"{")),
        request(START_PATH, &[], Ok(b"[]")),
        request(START_PATH, &[], Err(BodyError::Read)),
    ] {
        assert!(start.handle_or_pass_body(r).await.is_none());
    }
    let big = start
        .handle_or_pass_body(request(START_PATH, &[], Err(BodyError::TooLarge)))
        .await
        .unwrap();
    assert_eq!(big.status, 400);
    assert_eq!(e.spawns(), 0);

    set_env(&e.sys, &[]);
    let r = start
        .handle_or_pass_body(request(START_PATH, &[], Ok(b"")))
        .await
        .unwrap();
    assert_eq!(r.status, 200);
    assert!(String::from_utf8_lossy(&r.body).starts_with(r#"{"ok": false, "error": "#));
    assert_eq!(wakes.load(Ordering::SeqCst), 0);

    let r = stop
        .handle_or_pass_body(request(STOP_PATH, &[], Ok(b"{}")))
        .await
        .unwrap();
    assert_eq!(r.body, br#"{"ok": true, "already_stopped": true}"#);
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
}
