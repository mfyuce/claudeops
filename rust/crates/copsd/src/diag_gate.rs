//! `POST /api/diag/spawn-test|restart-gt` için gerçek [`DiagGate`] (web.py `_diag_spawn_test` / `_diag_restart_gt` dış dünyası).
//! İki uç AYRI anahtarla açılır: `front_diag_local` yalnız `spawn-test` (kendi kendine kapanan bir pencere açar),
//! `front_diag_restart_gt` yalnız `restart-gt` (açık TÜM gnome-terminal pencerelerini kapatır). İkisi de varsayılan KAPALI,
//! çok kullanıcıda yok. Süreç kapatma yalnız `kill.py` portundan (`cops_ep_session::kill`), tek pid'e.
use crate::routes::RouteCtx;
use cops_ep_diag::{DiagGate, DiagHook, Out, RunErr};
use cops_ep_session::kill::{kill_session, LibcOs, Os};
use cops_ep_session::KillResult;
use cops_proxy::gate::WakeSink;
use cops_proxy::routes::RouteTable;
use cops_state::{Json, Map, StateDocs};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub struct SysDiagGate<O> {
    os: O,
    proc_root: PathBuf,
    uid: u32,
    docs: Arc<StateDocs>,
    wake: Arc<dyn WakeSink>,
}

impl<O: Os + Send + Sync> SysDiagGate<O> {
    pub fn new(
        os: O,
        proc_root: PathBuf,
        uid: u32,
        docs: Arc<StateDocs>,
        wake: Arc<dyn WakeSink>,
    ) -> SysDiagGate<O> {
        SysDiagGate {
            os,
            proc_root,
            uid,
            docs,
            wake,
        }
    }
}

/// Borunun tamamı ayrı iş parçacığında: torun süreç boruyu açık tutsa da çağıran [`Duration`]dan fazla beklemez.
fn drain(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut b);
        }
        let _ = tx.send(b);
    });
    rx
}

impl<O: Os + Send + Sync> DiagGate for SysDiagGate<O> {
    /// `subprocess.run(argv, capture_output=True, text=True, timeout=..)`: süre dolunca YALNIZ kendi çocuğu öldürülür.
    fn run(&self, argv: &[String], timeout: Duration) -> Result<Out, RunErr> {
        let (prog, args) = argv.split_first().ok_or(RunErr::NotFound)?;
        let mut child = Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| RunErr::NotFound)?;
        let out = drain(child.stdout.take());
        let err = drain(child.stderr.take());
        let deadline = Instant::now() + timeout;
        let timed_out = loop {
            match child.try_wait() {
                Ok(Some(_)) => break false,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => break true,
            }
        };
        let read = |rx: mpsc::Receiver<Vec<u8>>| {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        };
        let done = (!timed_out).then(|| (read(out), read(err)));
        match done {
            Some((Ok(stdout), Ok(stderr))) => Ok(Out { stdout, stderr }),
            _ => {
                // yalnız az önce başlattığımız çocuk
                #[allow(clippy::disallowed_methods)]
                let _ = child.kill();
                let _ = child.wait();
                Err(RunErr::Timeout)
            }
        }
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }

    fn token_hex4(&self) -> String {
        let mut b = [0u8; 4];
        if std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut b))
            .is_err()
        {
            b = std::process::id().to_le_bytes();
        }
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Yalnız bu kullanıcının süreçleri; `psutil.process_iter` gibi pid sırasıyla İLK eşleşen.
    fn find_gnome_terminal_server(&self) -> Option<u32> {
        cops_procscan::procfs::ProcFs::new(&self.proc_root, self.uid)
            .own_processes()
            .iter()
            .filter(|p| {
                p.cmdline()
                    .iter()
                    .any(|a| a.contains("gnome-terminal-server"))
            })
            .map(|p| p.pid())
            .min()
    }

    fn kill_session(&self, pid: u32, grace_secs: f64) -> Json {
        Json::Str(
            match kill_session(&self.os, pid, grace_secs, None) {
                KillResult::Clean => "clean",
                KillResult::Forced => "forced",
                KillResult::AlreadyDead => "already_dead",
            }
            .into(),
        )
    }

    fn diag_log(&self, event: &str, fields: Vec<(&'static str, Json)>) {
        let mut m = Map::new();
        for (k, v) in fields {
            m.insert(k.into(), v);
        }
        self.docs.diag_log_with(event, m);
    }

    fn wake(&self) {
        self.wake.wake();
    }
}

pub fn register(table: &mut RouteTable, ctx: &RouteCtx) {
    let spawn = ctx.state_dir.join(cops_ep_diag::ACTIVATION_FILE).is_file();
    let restart = ctx
        .state_dir
        .join(cops_ep_diag::RESTART_ACTIVATION_FILE)
        .is_file();
    if !spawn && !restart {
        return;
    }
    if ctx.multi_user {
        eprintln!(
            "copsd: /api/diag/spawn-test|restart-gt Python'da: yerel uç yetki kancası takılı"
        );
        return;
    }
    // SAFETY: getuid argümansız ve her zaman başarılıdır.
    let uid = unsafe { libc::getuid() };
    let gate: Arc<dyn DiagGate> = Arc::new(SysDiagGate::new(
        LibcOs,
        PathBuf::from("/proc"),
        uid,
        Arc::new(crate::session_hook::writable_docs(ctx)),
        ctx.wake.clone(),
    ));
    if spawn {
        table.post(
            cops_ep_diag::SPAWN_TEST_PATH,
            Arc::new(DiagHook::spawn_test(gate.clone())),
        );
        eprintln!("copsd: {} Rust'ta", cops_ep_diag::SPAWN_TEST_PATH);
    }
    if restart {
        table.post(
            cops_ep_diag::RESTART_GT_PATH,
            Arc::new(DiagHook::restart_gt(gate)),
        );
        eprintln!("copsd: {} Rust'ta", cops_ep_diag::RESTART_GT_PATH);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cops_ep_session::kill::ProcErr;
    use std::sync::Mutex;

    struct NoWake;
    impl WakeSink for NoWake {
        fn wake(&self) {}
    }

    /// Sinyal GÖNDERMEYEN işletim sistemi: yalnız istenenleri kaydeder.
    #[derive(Default)]
    struct FakeOs {
        log: Mutex<Vec<String>>,
        stubborn: bool,
    }
    impl Os for FakeOs {
        fn create_time(&self, _pid: u32) -> Result<f64, ProcErr> {
            Ok(1.0)
        }
        fn term(&self, pid: u32, _ct: f64) -> Result<(), ProcErr> {
            self.log.lock().unwrap().push(format!("term {pid}"));
            Ok(())
        }
        fn kill9(&self, pid: u32, _ct: f64) -> Result<(), ProcErr> {
            self.log.lock().unwrap().push(format!("kill9 {pid}"));
            Ok(())
        }
        fn wait(&self, _pid: u32, secs: f64) -> bool {
            self.log.lock().unwrap().push(format!("wait {secs}"));
            !self.stubborn
        }
        fn parent_bash(&self, _pid: u32) -> Option<(u32, f64)> {
            None
        }
    }

    fn gate(root: &std::path::Path, os: FakeOs) -> SysDiagGate<FakeOs> {
        SysDiagGate::new(
            os,
            root.join("proc"),
            // SAFETY: getuid argümansız ve her zaman başarılıdır.
            unsafe { libc::getuid() },
            Arc::new(StateDocs::new(cops_state::StateDir::at(root))),
            Arc::new(NoWake),
        )
    }

    #[test]
    fn server_is_searched_in_the_given_proc_root_only() {
        let t = tempfile::tempdir().unwrap();
        for (pid, cmd) in [
            ("41", "bash\0"),
            ("300", "/usr/libexec/gnome-terminal-server\0"),
            ("42", "/x/gnome-terminal-server\0--app-id\0"),
        ] {
            let d = t.path().join("proc").join(pid);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("cmdline"), cmd).unwrap();
            // içeriği okunmaz ama `ProcFs` dosyanın varlığını ister
            std::fs::write(d.join("stat"), "").unwrap();
            // SAFETY: getuid argümansız ve her zaman başarılıdır.
            let uid = unsafe { libc::getuid() };
            std::fs::write(
                d.join("status"),
                format!("Uid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
            )
            .unwrap();
        }
        assert_eq!(
            gate(t.path(), FakeOs::default()).find_gnome_terminal_server(),
            Some(42)
        );
        let empty = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(empty.path().join("proc")).unwrap();
        assert_eq!(
            gate(empty.path(), FakeOs::default()).find_gnome_terminal_server(),
            None
        );
    }

    #[test]
    fn kill_goes_through_the_kill_port_with_one_pid() {
        let t = tempfile::tempdir().unwrap();
        let g = gate(t.path(), FakeOs::default());
        assert_eq!(g.kill_session(42, 5.0), Json::Str("clean".into()));
        assert_eq!(*g.os.log.lock().unwrap(), ["term 42", "wait 5"]);
        let g = gate(
            t.path(),
            FakeOs {
                stubborn: true,
                ..FakeOs::default()
            },
        );
        assert_eq!(g.kill_session(42, 5.0), Json::Str("forced".into()));
        assert!(g.os.log.lock().unwrap().contains(&"kill9 42".to_string()));
    }

    #[test]
    fn run_captures_output_reports_missing_and_times_out() {
        let t = tempfile::tempdir().unwrap();
        let g = gate(t.path(), FakeOs::default());
        let sh = |s: &str| ["/bin/sh", "-c", s].map(String::from).to_vec();
        let o = g
            .run(
                &sh("echo cikti; echo hata >&2; exit 3"),
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(
            (o.stdout.as_str(), o.stderr.as_str()),
            ("cikti\n", "hata\n")
        );
        assert_eq!(
            g.run(&["cops-yok-boyle-komut".into()], Duration::from_secs(1))
                .err(),
            Some(RunErr::NotFound)
        );
        let t0 = Instant::now();
        assert_eq!(
            g.run(&sh("exec sleep 30"), Duration::from_millis(200))
                .err(),
            Some(RunErr::Timeout)
        );
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert_eq!(g.token_hex4().len(), 8);
    }

    /// Anahtar yoksa hiçbiri; iki anahtar birbirini AÇMAZ. Yalnız tabloya bakılır: hiçbir istek koşturulmaz.
    #[test]
    fn each_route_has_its_own_switch() {
        let t = tempfile::tempdir().unwrap();
        let routes = || {
            let ctx = RouteCtx::new(
                t.path().to_path_buf(),
                t.path().join("claudeops.db"),
                t.path().join("instances.json"),
            );
            let mut table = RouteTable::new();
            register(&mut table, &ctx);
            table.routes().map(|(_, p)| p).collect::<Vec<_>>()
        };
        assert!(routes().is_empty());
        std::fs::write(t.path().join(cops_ep_diag::ACTIVATION_FILE), "").unwrap();
        assert_eq!(routes(), [cops_ep_diag::SPAWN_TEST_PATH]);
        std::fs::remove_file(t.path().join(cops_ep_diag::ACTIVATION_FILE)).unwrap();
        std::fs::write(t.path().join(cops_ep_diag::RESTART_ACTIVATION_FILE), "").unwrap();
        assert_eq!(routes(), [cops_ep_diag::RESTART_GT_PATH]);
    }
}
