//! Bağlayan uç ([`cops_providers::real::start`]) ve `guard.lock` ([`cops_providers::real::guard`]).
//!
//! - Kilit: GERÇEK Python `claudeops.guard.guard_lock` ile süreçler arası (yalnız geçici dizindeki kilit; `GUARD_LOCK`
//!   Python modülünde geçici yola çevrilir, canlı `/tmp/claudeops-<uid>` ve `~/.claude`a dokunulmaz).
//! - Başlatma: kompozisyon kökü [`SpawnRuntime`] gerçek defter + `RealProbe` ile geçici dizinde; tmux, pencere, süreç
//!   taraması ve saat SAHTE (canlı tmux/docker/ağ yok). Her bekleme sahte saatle ya da zaman aşımıyla sınırlı.

use cops_providers::cost::{CostRefusal, CAP_CODE};
use cops_providers::hooks::{SpawnHooks, SpawnRefused};
use cops_providers::probe::{BuildOutput, SpawnError};
use cops_providers::real::guard::{GuardLock, GuardLockError, GUARD_LOCK_POLL};
use cops_providers::real::ledger::CostSettings;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_providers::real::start::{
    died_within, start, start_locked, wait_stable, Outcome, StartError, StartTiming,
};
use cops_providers::settings::UcliCostConfig;
use cops_providers::spawn_exec::{
    Clock, CostRelease, DiagSink, LaunchError, Launcher, ResumeResolver, SessionScan, SpawnDeps,
    SpawnFailure, SpawnTmux, StartRequest, Terminal,
};
use cops_providers::{Cli, Diag, McpSpec, ModelCatalog, Providers, Settings};
use serde_json::json;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[path = "g8/support.rs"]
mod support;
use support::Tmp;

// ------------------------------------------------------------------------------------------------ Python kilidi

const REPO_PY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../py");

/// Python `guard_lock(timeout)` içinde bir satır yazar (`held`), stdin'den satır bekler, sonra bırakır; istisnada
/// `<sınıf>: <metin>` yazar.
const PY_HOLDER: &str = "import sys\nimport claudeops.guard as g\ng.GUARD_LOCK = sys.argv[1]\n\
try:\n    with g.guard_lock(timeout=float(sys.argv[2])):\n        print('held', flush=True)\n        \
sys.stdin.readline()\n    print('released', flush=True)\nexcept BaseException as e:\n    \
print(type(e).__name__ + ': ' + str(e), flush=True)\n";

struct PyLock {
    child: Child,
    out: BufReader<ChildStdout>,
}

impl PyLock {
    fn spawn(t: &Tmp, lock: &Path, timeout: f64) -> PyLock {
        let mut child = Command::new("/usr/bin/python3")
            .args(["-s", "-B", "-W", "ignore", "-c", PY_HOLDER])
            .arg(lock)
            .arg(timeout.to_string())
            .env_clear()
            .env("HOME", t.path("home"))
            .env("CLAUDEOPS_DIR", t.path("state"))
            .env("CLAUDEOPS_EXTENSIONS", "0")
            .env("CLAUDEOPS_STORE_BACKEND", "files")
            .env("PYTHONPATH", REPO_PY)
            .current_dir(&t.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        PyLock { child, out }
    }

    /// Bir satır; çocuk 30 sn içinde yazmazsa test düşer (okuma ayrı iş parçacığında, bekleme sınırlı).
    fn line(&mut self) -> String {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut out = std::mem::replace(&mut self.out, BufReader::new(dummy_stdout()));
        let h = std::thread::spawn(move || {
            let mut s = String::new();
            out.read_line(&mut s).unwrap();
            tx.send(s).unwrap();
            out
        });
        let got = rx.recv_timeout(Duration::from_secs(30));
        if got.is_err() {
            // Yalnız bu testin başlattığı Python çocuğu (zaman aşımı).
            #[allow(clippy::disallowed_methods)]
            let _ = self.child.kill();
        }
        let got = got.expect("python satırı gelmedi");
        self.out = h.join().unwrap();
        got.trim_end().to_string()
    }

    fn release(mut self) -> String {
        drop(self.child.stdin.take());
        let l = self.line();
        self.child.wait().unwrap();
        l
    }
}

/// Yer tutucu okuyucu (gerçek okuyucu iş parçacığındayken).
fn dummy_stdout() -> ChildStdout {
    let mut c = Command::new("/bin/true")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let out = c.stdout.take().unwrap();
    c.wait().unwrap();
    out
}

/// Paralel testlerin `fork`u kilit tanıtıcısını `exec`e dek (O_CLOEXEC) taşıyabilir: "boş olmalı" denetimleri tek
/// deneme değil kısa bekleme ile (yoklama 0,5 sn).
const FORK_SLACK: Duration = Duration::from_secs(3);

fn lock_path(t: &Tmp) -> PathBuf {
    PathBuf::from(t.path("lockdir/guard.lock"))
}

#[test]
fn a_lock_python_holds_times_out_here_with_pythons_text_and_is_taken_after_release() {
    let t = Tmp::new();
    let lock = lock_path(&t);
    let mut py = PyLock::spawn(&t, &lock, 10.0);
    assert_eq!(py.line(), "held");
    let start = Instant::now();
    let err = GuardLock::acquire_at(&lock, Duration::from_secs(1)).unwrap_err();
    let took = start.elapsed();
    assert!(matches!(err, GuardLockError::Timeout(_)), "{err:?}");
    assert_eq!(err.class(), "TimeoutError");
    assert_eq!(
        err.to_string(),
        "guard.lock 1s içinde alınamadı — başka guard çalışıyor"
    );
    // 0,5 sn yoklama: 1 sn'yi aşan ilk başarısız denemede düşer (Python gibi)
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(1) + 3 * GUARD_LOCK_POLL,
        "{took:?}"
    );
    assert_eq!(py.release(), "released");
    let held = GuardLock::acquire_at(&lock, FORK_SLACK).unwrap();
    assert_eq!(held.path(), lock.as_path());
    let meta = std::fs::metadata(&lock).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
}

#[test]
fn python_times_out_with_the_same_text_while_rust_holds_and_gets_it_after_drop() {
    let t = Tmp::new();
    let lock = lock_path(&t);
    let held = GuardLock::acquire_at(&lock, FORK_SLACK).unwrap();
    let rust_text = GuardLock::acquire_at(&lock, Duration::ZERO)
        .unwrap_err()
        .to_string()
        .replace("guard.lock 0s", "guard.lock 1s");
    let mut py = PyLock::spawn(&t, &lock, 1.0);
    assert_eq!(py.line(), format!("TimeoutError: {rust_text}"));
    py.child.wait().unwrap();

    // Python beklerken Rust bırakır: Python alır (bekleme yoklamayla, süre sınırlı)
    let mut py = PyLock::spawn(&t, &lock, 20.0);
    std::thread::sleep(Duration::from_millis(700));
    drop(held);
    assert_eq!(py.line(), "held");
    assert!(matches!(
        GuardLock::acquire_at(&lock, Duration::ZERO),
        Err(GuardLockError::Timeout(_))
    ));
    assert_eq!(py.release(), "released");
}

#[test]
fn the_lock_is_not_reentrant_inside_one_process() {
    // `flock` açık dosya başına: kilidi tutan çağıran ikinci kez alamaz (bu yüzden spawn_session içinde alınmaz)
    let t = Tmp::new();
    let lock = lock_path(&t);
    let _held = GuardLock::acquire_at(&lock, FORK_SLACK).unwrap();
    let other = {
        let lock = lock.clone();
        std::thread::spawn(move || GuardLock::acquire_at(&lock, Duration::ZERO))
    };
    assert!(matches!(
        other.join().unwrap(),
        Err(GuardLockError::Timeout(_))
    ));
}

#[test]
fn symlinked_lock_file_and_lock_dir_are_refused_on_both_sides_and_nothing_is_written() {
    let t = Tmp::new();
    // dosya bağlantı: O_NOFOLLOW (ELOOP), hedef kesilmez/yaratılmaz
    let target = t.write("work/target", "dokunma", 0o600);
    std::fs::create_dir_all(t.path("lockdir")).unwrap();
    let lock = lock_path(&t);
    symlink(&target, &lock).unwrap();
    let err = GuardLock::acquire_at(&lock, Duration::ZERO).unwrap_err();
    assert_eq!(err.class(), "OSError", "{err:?}");
    let mut py = PyLock::spawn(&t, &lock, 0.0);
    assert!(py.line().starts_with("OSError: "));
    py.child.wait().unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "dokunma");

    // dizin bağlantı: PermissionError, aynı metin
    std::fs::create_dir_all(t.path("realdir")).unwrap();
    symlink(t.path("realdir"), t.path("linkdir")).unwrap();
    let lock = PathBuf::from(t.path("linkdir/guard.lock"));
    let err = GuardLock::acquire_at(&lock, Duration::ZERO).unwrap_err();
    assert_eq!(err.class(), "PermissionError");
    let mut py = PyLock::spawn(&t, &lock, 0.0);
    assert_eq!(py.line(), format!("PermissionError: {err}"));
    py.child.wait().unwrap();
    assert!(!Path::new(&t.path("realdir/guard.lock")).exists());
}

// ------------------------------------------------------------------------------------------------ sahteler

#[derive(Default)]
struct Rec {
    calls: Mutex<Vec<String>>,
    diags: Mutex<Vec<Diag>>,
    released: Mutex<Vec<String>>,
}

/// Sahte monoton saat: `sleep` zamanı ilerletir; tarama zamanın işlevidir.
struct World {
    rec: Arc<Rec>,
    t: Mutex<f64>,
    /// (ad, şimdi) -> taramada var mı.
    alive: Box<dyn Fn(f64) -> bool + Send + Sync>,
    name: String,
    hook_refuses: bool,
    name_taken: bool,
}

impl World {
    fn new(alive: impl Fn(f64) -> bool + Send + Sync + 'static) -> Arc<World> {
        Arc::new(World {
            rec: Arc::default(),
            t: Mutex::new(100.0),
            alive: Box::new(alive),
            name: "s1".into(),
            hook_refuses: false,
            name_taken: false,
        })
    }
    fn call(&self, s: String) {
        self.rec.calls.lock().unwrap().push(s);
    }
    fn calls(&self) -> Vec<String> {
        self.rec.calls.lock().unwrap().clone()
    }
    fn released(&self) -> Vec<String> {
        self.rec.released.lock().unwrap().clone()
    }
    fn events(&self) -> Vec<String> {
        self.rec
            .diags
            .lock()
            .unwrap()
            .iter()
            .map(|d| d.event.to_string())
            .collect()
    }
}

impl SpawnTmux for World {
    fn available(&self) -> bool {
        true
    }
    fn new_session_fragment(&self, _: &str, _: &str, _: &str) -> Result<String, String> {
        Ok(String::new())
    }
    fn attach_fragment(&self, _: &str) -> Result<String, String> {
        Ok(String::new())
    }
    fn spawn_direct(&self, name: &str, _: &str, _: &str, _: &[(String, String)]) -> bool {
        self.call(format!("spawn_direct {name}"));
        true
    }
    fn has_session(&self, _: &str) -> bool {
        self.name_taken
    }
    fn ghost_session(&self, _: &str) -> bool {
        false
    }
    fn capture(&self, _: &str, _: u32) -> Option<String> {
        None
    }
    fn kill_session(&self, name: &str) {
        self.call(format!("kill {name}"));
    }
}

impl Terminal for World {
    fn available(&self) -> bool {
        false
    }
    fn path_exists(&self, _: &str) -> bool {
        false
    }
    fn launch(&self, _: &[String], _: &[(String, String)]) -> Result<bool, LaunchError> {
        self.call("launch".into());
        Ok(true)
    }
    fn window_list(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
}

impl Clock for World {
    fn monotonic(&self) -> f64 {
        *self.t.lock().unwrap()
    }
    fn sleep(&self, secs: f64) {
        *self.t.lock().unwrap() += secs;
    }
}

impl DiagSink for World {
    fn log(&self, diag: &Diag) {
        self.rec.diags.lock().unwrap().push(diag.clone());
    }
}

impl SessionScan for World {
    fn live_sessions(&self, preview: bool) -> Option<Vec<(String, Option<String>)>> {
        self.call(format!("scan {preview}"));
        let now = self.monotonic();
        Some(if (self.alive)(now) {
            vec![(self.name.clone(), None)]
        } else {
            vec![("baska".into(), Some("sid-x".into()))]
        })
    }
}

impl ResumeResolver for World {
    fn resolve_resume_id(&self, _: Cli, _: &str, _: &BTreeSet<String>, _: &str) -> Option<String> {
        None
    }
}

impl CostRelease for World {
    fn release(&self, session: &str) {
        self.rec.released.lock().unwrap().push(session.into());
    }
}

impl SpawnHooks for World {
    fn spawn_env(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: bool,
        _: &mut BuildOutput,
    ) -> Result<Vec<(String, String)>, SpawnRefused> {
        if self.hook_refuses {
            return Err(SpawnRefused {
                reason: "kota".into(),
                detail: "x".repeat(300),
            });
        }
        Ok(Vec::new())
    }
    fn session_mcp(&self, _: &str) -> Option<McpSpec> {
        None
    }
}

fn launcher(w: &Arc<World>) -> Launcher {
    Launcher {
        tmux: w.clone(),
        terminal: w.clone(),
        clock: w.clone(),
        diag: w.clone(),
        parent_env: vec![("PATH".into(), "/usr/bin:/bin".into())],
    }
}

fn file_runtime(t: &Tmp, settings: Option<CostSettings>) -> SpawnRuntime {
    let mut parts = RuntimeParts::new(
        t.paths(),
        t.env(&[]),
        "/usr/bin/python3",
        support::file_docs(&t.paths()),
    );
    parts.panel_port = Some(8765);
    parts.cost_settings = settings;
    SpawnRuntime::build(parts)
}

/// `shell` başlatması (konuşma yok, maliyet yok): yalnız akış ve bekleme sınanır.
fn shell_start(
    t: &Tmp,
    w: &Arc<World>,
    dry_run: bool,
    timing: StartTiming,
) -> Result<cops_providers::real::start::StartReport<&'static str>, StartError> {
    let rt = file_runtime(t, None);
    let probe = rt.probe();
    let (settings, catalog) = (Settings::default(), ModelCatalog::default());
    let paths = t.paths();
    let providers = Providers {
        settings: &settings,
        catalog: &catalog,
        paths: &paths,
        probe: &probe,
    };
    let deps = SpawnDeps {
        providers: &providers,
        resume: &**w,
        scan: &**w,
        hooks: &**w,
        cost: &**w,
    };
    let mut req = StartRequest::new("s1", t.path("work"), "");
    req.cli = "shell".into();
    req.dry_run = dry_run;
    let lock = lock_path(t);
    start(
        Some(&lock),
        Duration::from_secs(5),
        &deps,
        &launcher(w),
        &req,
        timing,
        |kind| {
            // kanca kilit TUTULURKEN çağrılır
            assert!(GuardLock::acquire_at(&lock, Duration::ZERO).is_err());
            assert!(!kind.is_empty());
            "trust-ok"
        },
    )
}

// ------------------------------------------------------------------------------------------------ bekleme

#[test]
fn wait_stable_needs_continuous_presence_and_a_flash_resets_it() {
    // 100-102 görünür, 102-104 yok, 104'ten sonra kalıcı: 104 + 5 = 109'da sabit
    let w = World::new(|t| !(102.0..104.0).contains(&t));
    assert!(wait_stable(&*w, &*w, "s1", 25.0, 5.0));
    assert_eq!(w.monotonic(), 109.0);
    // hiç görünmez: süre dolunca false, tur sayısı sınırlı
    let w = World::new(|_| false);
    assert!(!wait_stable(&*w, &*w, "s1", 25.0, 5.0));
    assert_eq!(w.monotonic(), 125.0);
    assert_eq!(w.calls().len(), 26);
    // süre dolsa da kesintisiz görünüyorsa son bakışta sabit sayılır
    let w = World::new(|t| t >= 121.0);
    assert!(wait_stable(&*w, &*w, "s1", 25.0, 4.0));
    assert!(w.calls().iter().all(|c| c == "scan false"));
}

#[test]
fn died_within_sees_a_late_death_and_a_non_positive_window_still_looks_once() {
    let w = World::new(|t| t < 103.0);
    assert!(died_within(&*w, &*w, "s1", 10.0));
    let w = World::new(|_| true);
    assert!(!died_within(&*w, &*w, "s1", 10.0));
    assert_eq!(w.monotonic(), 110.0);
    let w = World::new(|_| false);
    assert!(died_within(&*w, &*w, "s1", -3.0));
    assert_eq!(w.calls().len(), 1);
}

// ------------------------------------------------------------------------------------------------ başlatma akışı

#[test]
fn an_opened_session_keeps_its_share_and_the_lock_is_free_after_return() {
    let t = Tmp::new();
    let w = World::new(|t| t >= 102.0);
    let r = shell_start(&t, &w, false, StartTiming::default()).unwrap();
    assert_eq!(r.outcome, Outcome::Opened);
    assert_eq!(r.after, Some("trust-ok"));
    assert_eq!(r.web_answer(), Some(json!({"ok": true, "kind": r.kind})));
    assert!(w.released().is_empty());
    assert!(w.calls().contains(&"spawn_direct s1".to_string()));
    // görünme 102, sabit 107, erken ölüm penceresi spawn'dan 10 sn: 110'a dek bakılır
    assert_eq!(w.monotonic(), 110.0);
    assert!(r.watchdog.is_none());
    GuardLock::acquire_at(&lock_path(&t), FORK_SLACK).expect("kilit bırakılmadı");
}

#[test]
fn a_session_that_never_appears_or_dies_early_gives_its_share_back_once() {
    let t = Tmp::new();
    let w = World::new(|_| false);
    let r = shell_start(&t, &w, false, StartTiming::default()).unwrap();
    assert_eq!(r.outcome, Outcome::NoProc);
    assert_eq!(r.outcome.code(), Some("start_no_proc"));
    assert_eq!(r.web_answer(), None);
    assert_eq!(w.released(), vec!["s1"]);

    let w = World::new(|t| (100.0..108.0).contains(&t));
    let r = shell_start(&t, &w, false, StartTiming::default()).unwrap();
    assert_eq!(r.outcome, Outcome::DiedEarly);
    assert_eq!(r.outcome.code(), Some("start_died_early"));
    assert_eq!(w.released(), vec!["s1"]);
}

#[test]
fn a_dry_run_does_not_wait_and_its_share_is_given_back_once() {
    let t = Tmp::new();
    let w = World::new(|_| true);
    let r = shell_start(&t, &w, true, StartTiming::default()).unwrap();
    assert_eq!(r.outcome, Outcome::DryRun);
    assert!(r.kind.starts_with("[dry-run]"), "{}", r.kind);
    assert_eq!(r.after, None);
    assert_eq!(w.monotonic(), 100.0);
    assert_eq!(w.released(), vec!["s1"]);
    assert!(!w.calls().iter().any(|c| c.starts_with("spawn_direct")));
}

/// Aynı adlı, panelin artığı olmayan tmux oturumu: kapatılmaz, ona bağlanılmaz, neden söylenir.
#[test]
fn a_taken_tmux_name_is_refused_and_left_alone() {
    let t = Tmp::new();
    let mut world = World::new(|_| true);
    Arc::get_mut(&mut world).unwrap().name_taken = true;
    let Err(err) = shell_start(&t, &world, false, StartTiming::default()) else {
        panic!("ret beklenirdi");
    };
    let answer = err.web_answer().unwrap();
    let text = answer["error"].as_str().unwrap();
    assert!(text.starts_with("tmux_session_exists: 's1' adlı"), "{text}");
    assert_eq!(world.events(), vec!["spawn_name_taken", "start_refused"]);
    let calls = world.calls();
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("kill") || c.starts_with("spawn_direct") || c == "launch"),
        "{calls:?}"
    );
}

#[test]
fn a_refused_spawn_is_logged_answered_as_refusal_and_released_once() {
    let t = Tmp::new();
    let mut world = World::new(|_| true);
    Arc::get_mut(&mut world).unwrap().hook_refuses = true;
    let err = match shell_start(&t, &world, false, StartTiming::default()) {
        Err(e) => e,
        Ok(r) => panic!("ret beklenirdi: {:?}", r.outcome),
    };
    assert!(matches!(
        err,
        StartError::Spawn(SpawnFailure::Refused { .. })
    ));
    let answer = err.web_answer().unwrap();
    assert_eq!(answer["ok"], json!(false));
    assert!(answer.get("code").is_none());
    assert_eq!(world.released(), vec!["s1"]);
    assert_eq!(world.events(), vec!["start_refused"]);
    let d = world.rec.diags.lock().unwrap()[0].clone();
    let reason = d
        .fields
        .iter()
        .find(|(k, _)| *k == "reason")
        .unwrap()
        .1
        .clone();
    assert_eq!(reason.as_str().unwrap().chars().count(), 200);
    GuardLock::acquire_at(&lock_path(&t), FORK_SLACK).expect("kilit bırakılmadı");
}

#[test]
fn a_held_lock_means_no_spawn_no_share_and_the_timeout_answer() {
    let t = Tmp::new();
    let lock = lock_path(&t);
    let held = GuardLock::acquire_at(&lock, FORK_SLACK).unwrap();
    let w = World::new(|_| true);
    let rt = file_runtime(&t, None);
    let probe = rt.probe();
    let (settings, catalog, paths) = (Settings::default(), ModelCatalog::default(), t.paths());
    let providers = Providers {
        settings: &settings,
        catalog: &catalog,
        paths: &paths,
        probe: &probe,
    };
    let deps = SpawnDeps {
        providers: &providers,
        resume: &*w,
        scan: &*w,
        hooks: &*w,
        cost: &*w,
    };
    let mut req = StartRequest::new("s1", t.path("work"), "");
    req.cli = "shell".into();
    let err = start(
        Some(&lock),
        Duration::ZERO,
        &deps,
        &launcher(&w),
        &req,
        StartTiming::default(),
        |_| (),
    )
    .unwrap_err();
    assert_eq!(
        err.web_answer(),
        Some(
            json!({"ok": false, "error": "guard.lock 0s içinde alınamadı — başka guard çalışıyor"})
        )
    );
    assert!(w.calls().is_empty(), "{:?}", w.calls());
    assert!(w.released().is_empty());
    // kilidi zaten tutan çağıran kanıtı verir (yeniden almaz, kilitlenmez)
    let r = start_locked(
        &held,
        &deps,
        &launcher(&w),
        &req,
        StartTiming::default(),
        |_| (),
    )
    .unwrap();
    assert_eq!(r.outcome, Outcome::Opened);
}

#[test]
fn spawn_errors_other_than_refusals_have_no_web_answer() {
    let e = StartError::Spawn(SpawnFailure::Error {
        class: "OSError".into(),
        message: "x".into(),
    });
    assert_eq!(e.web_answer(), None);
    let e = StartError::Spawn(SpawnFailure::Refused {
        error: SpawnError("claude: günlük USD tavanı aşıldı".into()),
        cost: Some(CostRefusal::CapExceeded {
            today_usd: 14.081,
            cap_usd: 10.0,
        }),
    });
    assert_eq!(
        e.web_answer(),
        Some(
            json!({"ok": false, "error": "claude: günlük USD tavanı aşıldı", "code": CAP_CODE,
                    "today_usd": 14.08, "cap_usd": 10.0})
        )
    );
}

// ------------------------------------------------------------------------------------------------ kompozisyon kökü

fn cap(cap: f64) -> CostSettings {
    Arc::new(move || {
        Ok(UcliCostConfig {
            daily_cap_usd: cap,
            cache_ttl: "1h",
            credit_total_usd: 0.0,
            credit_since: String::new(),
            credit_until: String::new(),
            cap_problem: None,
        })
    })
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

/// ucli `service: claude` başlatması GERÇEK defterle (kompozisyon kökünün tek `CostLedger`i): kapı, pay ve iade.
fn ucli_claude_start(
    t: &Tmp,
    rt: &SpawnRuntime,
    w: &Arc<World>,
) -> Result<cops_providers::real::start::StartReport<()>, StartError> {
    let _g = support::spawn_guard();
    t.script("bin/ucli", "echo '--provider <P> --usage-log <P>'");
    let probe = rt.probe();
    let settings = Settings::from_json(r#"{"byok": {"ucli": {"ANTHROPIC_API_KEY": "sk-sir"}}}"#);
    let (catalog, paths) = (ModelCatalog::default(), t.paths());
    let providers = Providers {
        settings: &settings,
        catalog: &catalog,
        paths: &paths,
        probe: &probe,
    };
    let deps = SpawnDeps {
        providers: &providers,
        resume: &**w,
        scan: &**w,
        hooks: &**w,
        cost: &*rt.ledger,
    };
    let mut req = StartRequest::new("vc", t.path("work"), "claude-sonnet-5-5");
    req.cli = "ucli".into();
    req.cli_opts = json!({"service": "claude"}).as_object().cloned();
    start(
        Some(&lock_path(t)),
        Duration::from_secs(5),
        &deps,
        &launcher(w),
        &req,
        StartTiming::default(),
        |_| (),
    )
}

#[test]
fn the_runtime_ledger_reserves_on_open_and_gives_back_on_no_proc() {
    let t = Tmp::new();
    let rt = file_runtime(&t, Some(cap(10.0)));
    let mut w = World::new(|_| true);
    Arc::get_mut(&mut w).unwrap().name = "vc".into();
    let r = ucli_claude_start(&t, &rt, &w).unwrap();
    assert_eq!(r.outcome, Outcome::Opened, "{:?}", w.events());
    assert_eq!(rt.ledger.reserved_sessions(), vec!["vc"]);
    rt.release("vc");
    assert!(rt.ledger.reserved_sessions().is_empty());

    let w = World::new(|_| false);
    let r = ucli_claude_start(&t, &rt, &w).unwrap();
    assert_eq!(r.outcome, Outcome::NoProc);
    assert!(rt.ledger.reserved_sessions().is_empty());
}

#[test]
fn an_over_cap_start_answers_with_the_cap_code_and_settings_save_invalidates() {
    let t = Tmp::new();
    let level = Arc::new(Mutex::new(10.0));
    let l = level.clone();
    let settings: CostSettings = Arc::new(move || {
        let c = *l.lock().unwrap();
        cap(c)()
    });
    let rt = file_runtime(&t, Some(settings));
    // bugünkü harcama 30 USD (Sonnet 10M istem jetonu)
    let usage = t.paths().ucli_usage_dir();
    std::fs::create_dir_all(&usage).unwrap();
    let mut f = std::fs::File::create(format!("{usage}/a.jsonl")).unwrap();
    writeln!(
        f,
        "{{\"t\": {}, \"usage\": {{\"prompt_tokens\": 10000000, \"completion_tokens\": 0}}}}",
        now() * 1000.0
    )
    .unwrap();
    drop(f);
    let w = World::new(|_| true);
    let err = match ucli_claude_start(&t, &rt, &w) {
        Err(e) => e,
        Ok(r) => panic!("tavan reddi beklenirdi: {:?}", r.outcome),
    };
    let answer = err.web_answer().unwrap();
    assert_eq!(answer["code"], json!(CAP_CODE), "{answer}");
    assert_eq!(answer["cap_usd"], json!(10.0));
    assert!(!answer.to_string().contains("sk-sir"));
    assert!(rt.ledger.reserved_sessions().is_empty());
    assert!(w.calls().iter().all(|c| !c.starts_with("spawn_direct")));

    // ayar kaydı: önbellek düşer, yeni tavan hemen geçerli
    *level.lock().unwrap() = 1000.0;
    rt.settings_saved();
    let w = World::new(|_| true);
    let mut w2 = w;
    Arc::get_mut(&mut w2).unwrap().name = "vc".into();
    let r = ucli_claude_start(&t, &rt, &w2).unwrap();
    assert_eq!(r.outcome, Outcome::Opened);
}

#[test]
fn the_runtime_shares_one_instance_of_each_process_wide_cache() {
    let t = Tmp::new();
    let rt = file_runtime(&t, None);
    let a = rt.deps();
    let b = rt.deps();
    let addr = |p: *const ()| p as usize;
    assert!(Arc::ptr_eq(&a.help, &b.help));
    assert_eq!(
        addr(Arc::as_ptr(&a.search).cast()),
        addr(Arc::as_ptr(&b.search).cast())
    );
    assert_eq!(
        addr(Arc::as_ptr(&a.cost).cast()),
        addr(Arc::as_ptr(&b.cost).cast())
    );
    assert_eq!(
        addr(Arc::as_ptr(&a.cost).cast()),
        addr(Arc::as_ptr(&rt.ledger).cast())
    );
    assert_eq!(
        addr(Arc::as_ptr(&a.search).cast()),
        addr(Arc::as_ptr(&rt.search).cast())
    );
    assert_eq!(a.panel_port, Some(8765));
    assert_eq!(rt.clock().zone, cops_providers::bg_work::Zone::Local);
    assert!((rt.clock().now - now()).abs() < 60.0);
    // kompozisyon kökü durumu yalnız geçici dizine yazar
    assert!(rt.paths().home.starts_with(&t.root));
}
