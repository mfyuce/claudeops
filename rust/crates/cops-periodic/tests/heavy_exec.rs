//! C7 dilim 11: `memory_prv` + `disk_clean` (READY) ve `chat_backup` (READY DEĞİL) yürütücü bağları. Her şey `tempfile` dizininde:
//! gerçek `~`, `/tmp`, `/proc`, `~/.claude`, ağ, docker, git uzağı YOK. Silen iş (`disk_clean`) yalnız geçici scratchpad kökünü görür.
use cops_periodic::chat_backup_run::{NoHooks, RealSys as ChatRealSys};
use cops_periodic::config::load_config;
use cops_periodic::disk_clean::{self, Out};
use cops_periodic::exec::{
    exec_chat_backup, run_job_hooks, tick_with, ChatHooks, ExecError, HeavyHooks, Hooks, READY,
    WIRED_NOT_READY,
};
use cops_periodic::handover::{handback, handover, HandoverError};
use cops_periodic::memory_prv;
use cops_periodic::state::State;
use cops_state::json::{Json, Map};
use cops_state::StateDir;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[derive(Default)]
struct Calls(Arc<AtomicUsize>);
struct MemSys(Arc<AtomicUsize>);
impl memory_prv::Sys for MemSys {
    fn run(&self, _a: &[String], _c: Option<&Path>, _t: u64) -> (i32, String) {
        self.0.fetch_add(1, Ordering::SeqCst);
        (127, String::new())
    }
}
struct DiskSys(Arc<AtomicUsize>);
impl disk_clean::Sys for DiskSys {
    fn which(&self, _p: &str) -> bool {
        self.0.fetch_add(1, Ordering::SeqCst);
        false
    }
    fn run(&self, _a: &[String], _t: u64) -> Result<Out, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err("OSError".into())
    }
}

/// Testler SIRAYLA koşar: `chat_backup` testi `git` çatallar; çatalın exec'ten önceki kısa penceresi başka testin `flock`unu (kilit açık dosya
/// tanımına bağlıdır) tutar ve ikinci `run_job` yanlışlıkla `Busy` görür (üretimde aynı dosyaya aynı süreçten tek iş girer).
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct World {
    _g: std::sync::MutexGuard<'static, ()>,
    _td: tempfile::TempDir,
    root: PathBuf,
    dir: StateDir,
    st: State,
    calls: Calls,
}

fn world() -> World {
    let g = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let td = tempfile::tempdir().unwrap();
    let root = td.path().to_path_buf();
    for d in ["state", "home", "tmp", "proc"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let dir = StateDir::at(root.join("state"));
    let st = State::open(&root.join("state/periodic.db")).unwrap();
    World {
        _g: g,
        _td: td,
        root,
        dir,
        st,
        calls: Calls::default(),
    }
}

impl World {
    fn heavy(&self) -> HeavyHooks {
        HeavyHooks {
            home: self.root.join("home"),
            tmp_root: self.root.join("tmp"),
            proc_root: self.root.join("proc"),
            uid: disk_clean::real_uid(),
            memory_sys: Box::new(MemSys(self.calls.0.clone())),
            disk_sys: Box::new(DiskSys(self.calls.0.clone())),
            disk_pct: Box::new(|| Some(42)),
        }
    }
    fn hooks(&self) -> Hooks {
        Hooks {
            heavy: Some(self.heavy()),
            ..Hooks::default()
        }
    }
    fn run(&self, job: &str, apply: bool) -> Result<cops_periodic::exec::JobResult, ExecError> {
        run_job_hooks(&self.dir, &self.st, job, apply, None, &self.hooks())
    }
    fn sys_calls(&self) -> usize {
        self.calls.0.load(Ordering::SeqCst)
    }
}

#[test]
fn ready_lists_the_two_heavy_jobs_and_not_chat_backup() {
    assert_eq!(READY.len(), 6);
    assert!(READY.contains(&"memory_prv") && READY.contains(&"disk_clean"));
    assert!(!READY.contains(&"chat_backup"));
    assert_eq!(WIRED_NOT_READY, ["chat_backup"]);
}

#[test]
fn default_is_closed_no_handover_means_nothing_runs() {
    let w = world();
    // devir kaydı yok: tick hiçbir şey koşturmaz, Sys'e dokunulmaz
    assert!(tick_with(&w.dir, &w.st, 1_700_000_000.0, &w.hooks()).is_empty());
    assert_eq!(w.sys_calls(), 0);
    for j in ["memory_prv", "disk_clean"] {
        assert_eq!(w.run(j, true).unwrap_err(), ExecError::NotOwned, "{j}");
    }
    // chat_backup READY değil: devredilemez ve koşturulamaz
    assert!(matches!(
        handover(&w.dir, &w.st, "chat_backup"),
        Err(HandoverError::NotAllowed(_))
    ));
    assert_eq!(
        w.run("chat_backup", true).unwrap_err(),
        ExecError::NotReady("chat_backup".into())
    );
}

#[test]
fn no_heavy_hook_means_not_ready_and_nothing_written() {
    let w = world();
    handover(&w.dir, &w.st, "disk_clean").unwrap();
    let e = run_job_hooks(&w.dir, &w.st, "disk_clean", true, None, &Hooks::default()).unwrap_err();
    assert!(matches!(e, ExecError::NotReady(_)), "{e:?}");
    assert!(w
        .st
        .get("disk_clean")
        .unwrap()
        .is_none_or(|m| !m.contains_key("last_end")));
}

#[test]
fn memory_prv_runs_with_real_home_injected_and_heavy_lock() {
    let w = world();
    handover(&w.dir, &w.st, "memory_prv").unwrap();
    // Python varsayılanı `enabled=off`: devirden sonra da Rust'ta kapalı (tick koşturmaz)
    assert!(tick_with(&w.dir, &w.st, 1_700_000_000.0, &w.hooks()).is_empty());
    let plan = w.run("memory_prv", false).unwrap();
    assert!(
        plan.ok && !plan.applied && plan.msg.ends_with("(plan)"),
        "{plan:?}"
    );
    let r = w.run("memory_prv", true).unwrap();
    assert!(r.ok && r.applied, "{r:?}");
    assert_eq!(r.msg, "0 proje");
    let e = w.st.get("memory_prv").unwrap().unwrap();
    assert_eq!(e.get("last_ok"), Some(&Json::Bool(true)));
    // ağır iş Python `periodic.lock` sınıfı: hafif kilit AÇILMAZ
    assert!(w.dir.join("periodic.lock").exists());
    assert!(!w.dir.join("periodic_light.lock").exists());
    // mirror: periodic_state.json
    assert!(std::fs::read_to_string(w.dir.join("periodic_state.json"))
        .unwrap()
        .contains("\"memory_prv\""));
}

#[test]
fn memory_prv_marks_come_from_settings_and_unknown_shapes_fall_to_python() {
    let w = world();
    handover(&w.dir, &w.st, "memory_prv").unwrap();
    // tanınan biçim (dize): koşar
    std::fs::write(
        w.dir.join("settings.json"),
        r#"{"memory_prv_public": {"proje": "on"}}"#,
    )
    .unwrap();
    assert!(w.run("memory_prv", true).unwrap().ok);
    // kayan nokta: Python `str()` biçimi bilinmiyor -> Unsupported, durum DEĞİŞMEZ
    let before = w.st.get("memory_prv").unwrap();
    std::fs::write(
        w.dir.join("settings.json"),
        r#"{"memory_prv_public": {"proje": 1.5}}"#,
    )
    .unwrap();
    assert_eq!(
        w.run("memory_prv", true).unwrap_err(),
        ExecError::Unsupported("memory_prv".into())
    );
    assert_eq!(
        w.st.get("memory_prv").unwrap(),
        before,
        "Unsupported kayıt yazmaz"
    );
    // bozuk ayar dosyası: aynı
    std::fs::write(w.dir.join("settings.json"), "{bozuk").unwrap();
    assert!(matches!(
        w.run("memory_prv", true).unwrap_err(),
        ExecError::Unsupported(_)
    ));
}

fn age(p: &Path, days: f64) {
    let f = std::fs::File::options().write(true).open(p);
    let t = SystemTime::now() - Duration::from_secs_f64(days * 86400.0);
    if let Ok(f) = f {
        f.set_modified(t).unwrap();
    }
}

fn put(p: &Path, days: f64) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, vec![b'x'; 2048]).unwrap();
    age(p, days);
}

#[test]
fn disk_clean_deletes_only_inside_the_injected_scratch_root_and_logs_to_state_dir() {
    let w = world();
    let uid = disk_clean::real_uid();
    let scratch = w.root.join(format!("tmp/claude-{uid}"));
    // Yaş = max(mtime, ctime), ctime elle eskitilemez: eşik ~0,1 sn, "yeni" dosyanın mtime'ı yarın.
    std::fs::write(
        w.dir.join("periodic.json"),
        r#"{"jobs": {"disk_clean": {"scratch_idle_days": 0.000001, "cargo": "off", "cargo_sweep": "off"}}}"#,
    )
    .unwrap();
    put(&scratch.join("p/old/scratchpad/a"), 10.0);
    put(&scratch.join("p/new/scratchpad/a"), 0.0);
    std::fs::File::options()
        .write(true)
        .open(scratch.join("p/new/scratchpad/a"))
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(86_400))
        .unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let outside = w.root.join("tmp/baska/dosya");
    put(&outside, 30.0);
    let home_file = w.root.join("home/.cache/ulaksec/x");
    put(&home_file, 30.0);
    handover(&w.dir, &w.st, "disk_clean").unwrap();

    // plan: hiçbir şey silinmez
    let plan = w.run("disk_clean", false).unwrap();
    assert!(
        plan.ok && !plan.applied && plan.msg.contains("kuru"),
        "{plan:?}"
    );
    assert!(scratch.join("p/old/scratchpad/a").exists());

    let r = w.run("disk_clean", true).unwrap();
    assert!(
        r.ok && r.applied && r.msg.starts_with("disk %42, "),
        "{r:?}"
    );
    assert!(!scratch.join("p/old").exists(), "eski scratchpad silinmeli");
    assert!(scratch.join("p/new/scratchpad/a").exists(), "taze kalır");
    assert!(
        outside.exists() && home_file.exists(),
        "kök dışı/ulaksec dokunulmaz"
    );
    // günlük durum dizinine, `detail` iş girdisine
    let log = std::fs::read_to_string(w.dir.join("disk_cleanup.jsonl")).unwrap();
    // Python `run` her koşuyu (plan dahil) günlüğe yazar: plan + apply = 2 satır
    assert_eq!(log.lines().count(), 2, "{log}");
    assert!(
        log.lines().last().unwrap().contains("\"applied\": true"),
        "{log}"
    );
    let e = w.st.get("disk_clean").unwrap().unwrap();
    let Some(Json::Object(d)) = e.get("detail") else {
        panic!("detail yok: {e:?}")
    };
    assert_eq!(d.get("mode"), Some(&Json::Str("on".into())));
    assert_eq!(d.get("disk_pct"), Some(&Json::Int(42)));
    assert!(w.dir.join("periodic.lock").exists() && !w.dir.join("periodic_light.lock").exists());
    // docker kapalı: Sys'e hiç dokunulmadı
    assert_eq!(w.sys_calls(), 0);
}

/// B5: devredilmiş `disk_clean` varken ayar bozulursa varsayılana (AÇIK) düşülmez: iş koşmaz, dosya ezilmez.
#[test]
fn broken_config_runs_nothing_and_is_not_overwritten() {
    let w = world();
    handover(&w.dir, &w.st, "disk_clean").unwrap();
    for bad in [
        "{bozuk",
        "",
        "[]",
        r#"{"jobs": null}"#,
        r#"{"jobs": {"disk_clean": "off"}}"#,
    ] {
        std::fs::write(w.dir.join("periodic.json"), bad).unwrap();
        assert!(tick_with(&w.dir, &w.st, 1_700_000_000.0, &w.hooks()).is_empty());
        assert!(
            matches!(w.run("disk_clean", true), Err(ExecError::Io(m)) if m.contains("periodic.json"))
        );
        assert!(matches!(
            handback(&w.dir, &w.st, "disk_clean"),
            Err(HandoverError::Io(_))
        ));
        assert_eq!(
            std::fs::read_to_string(w.dir.join("periodic.json")).unwrap(),
            bad
        );
    }
    assert!(!w.dir.join("disk_cleanup.jsonl").exists());
}

#[test]
fn disk_clean_unreadable_disk_pct_falls_to_python_without_writing() {
    let w = world();
    handover(&w.dir, &w.st, "disk_clean").unwrap();
    let mut h = w.heavy();
    h.disk_pct = Box::new(|| None);
    let hooks = Hooks {
        heavy: Some(h),
        ..Hooks::default()
    };
    let e = run_job_hooks(&w.dir, &w.st, "disk_clean", true, None, &hooks).unwrap_err();
    assert_eq!(e, ExecError::Unsupported("disk_clean".into()));
    assert!(!w.dir.join("disk_cleanup.jsonl").exists());
    assert!(w
        .st
        .get("disk_clean")
        .unwrap()
        .is_none_or(|m| !m.contains_key("last_end")));
}

#[test]
fn handback_returns_the_heavy_job_to_python() {
    let w = world();
    handover(&w.dir, &w.st, "disk_clean").unwrap();
    handback(&w.dir, &w.st, "disk_clean").unwrap();
    assert_eq!(w.run("disk_clean", true).unwrap_err(), ExecError::NotOwned);
    // devir/geri alma `periodic.json`u Python'un yazdığı biçimde bırakır: iş yine yüklenir
    let raw = cops_periodic::handover::read_raw(&w.dir).unwrap();
    assert!(load_config(&raw, &Default::default()).contains_key("disk_clean"));
}

/// gh/glab/push/ls-remote SAHTE (ağ yok); geri kalan git geçici depoda gerçek.
struct ChatFake(ChatRealSys);
impl cops_periodic::chat_backup_run::Sys for ChatFake {
    fn run(
        &self,
        argv: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        t: u64,
        merge: bool,
    ) -> (i32, String) {
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        if a[0] == "gh" || a[0] == "glab" {
            return (0, r#"{"visibility": "private"}"#.into());
        }
        if a.contains(&"push") {
            return (0, String::new());
        }
        if a.contains(&"ls-remote") {
            // sahte uzak her zaman yerel HEAD'de
            let (rc, head) = self.0.run(
                &[
                    "git".into(),
                    "-C".into(),
                    a[2].into(),
                    "rev-parse".into(),
                    "HEAD".into(),
                ],
                cwd,
                env,
                t,
                false,
            );
            return (rc, format!("{}\tHEAD", head.trim()));
        }
        self.0.run(argv, cwd, env, t, merge)
    }
}

fn chat_world(w: &World) -> (ChatHooks, Json, Map) {
    let home = w.root.join("home");
    let h = ChatHooks {
        home: home.to_string_lossy().into(),
        repo_dir: w.root.join("repo").to_string_lossy().into(),
        hostname: "testhost".into(),
        sys: Box::new(ChatFake(ChatRealSys {
            base_env: Some(vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HOME".into(), home.to_string_lossy().into()),
                ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ]),
        })),
        hooks: Box::new(NoHooks),
    };
    let repo = w.root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let ok = std::process::Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .arg(&repo)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let ok = std::process::Command::new("git")
        .args(["-C"])
        .arg(&repo)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "ilk",
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok);
    for (n, u) in [
        ("origin", "git@github.com:o/r.git"),
        ("gitlab", "git@gitlab.com:o/r.git"),
    ] {
        let ok = std::process::Command::new("git")
            .args(["-C"])
            .arg(&repo)
            .args(["remote", "add", n, u])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }
    let raw = cops_periodic::handover::read_raw(&w.dir).unwrap();
    let mut cfg = load_config(&raw, &Default::default())
        .get("chat_backup")
        .cloned()
        .unwrap();
    cfg.insert("_name".into(), Json::Str("chat_backup".into()));
    // depolar geçici dizinde (varsayılan `~/work/projects/tmp/copschats-prv` ev DIŞI olmasın)
    let mut repos = Map::new();
    repos.insert(
        "claude".into(),
        Json::Str(w.root.join("repo").to_string_lossy().into()),
    );
    cfg.insert(
        "repo_dir".into(),
        Json::Str(w.root.join("repo").to_string_lossy().into()),
    );
    cfg.insert("repos".into(), Json::Object(repos));
    (h, Json::Object(cfg), Map::new())
}

fn snapshot(root: &Path) -> Vec<(String, u64)> {
    fn walk(d: &Path, out: &mut Vec<(String, u64)>) {
        let mut es: Vec<_> = std::fs::read_dir(d).unwrap().flatten().collect();
        es.sort_by_key(std::fs::DirEntry::file_name);
        for e in es {
            let m = e.metadata().unwrap();
            out.push((e.path().display().to_string(), m.len()));
            if m.is_dir() {
                walk(&e.path(), out);
            }
        }
    }
    let mut v = Vec::new();
    walk(root, &mut v);
    v
}

#[test]
fn chat_backup_with_default_dump_db_is_unsupported_and_writes_nothing() {
    let w = world();
    let (h, cfg, mut st) = chat_world(&w);
    assert_eq!(
        cfg.get("dump_db"),
        Some(&Json::Bool(true)),
        "varsayılan dump_db açık"
    );
    st.insert("dump_stamps".into(), Json::Object(Map::new()));
    let before = snapshot(&w.root);
    let st0 = st.clone();
    let e = exec_chat_backup(&w.dir, &h, &cfg, &mut st, true).unwrap_err();
    assert_eq!(e, ExecError::Unsupported("chat_backup".into()));
    assert_eq!(st, st0, "durum girdisi değişmez");
    assert!(!w.dir.join("periodic_manifest.json").exists());
    assert_eq!(
        snapshot(&w.root),
        before,
        "dosya sisteminde HİÇBİR değişiklik yok (manifest, repo, ayna, kilit)"
    );
    // plan kipinde de aynı: Rust koşmaz
    let _ = exec_chat_backup(&w.dir, &h, &cfg, &mut st, false);
    assert_eq!(snapshot(&w.root), before);
}

#[test]
fn chat_backup_manifest_roundtrip_when_runnable() {
    let w = world();
    let (h, cfg, mut st) = chat_world(&w);
    let Json::Object(mut c) = cfg else {
        unreachable!()
    };
    c.insert("dump_db".into(), Json::Bool(false));
    c.insert("raw_remote".into(), Json::Str(String::new()));
    let cfg = Json::Object(c);
    st.insert("dump_stamps".into(), Json::Object(Map::new()));
    // manifest dosyası bozuk: koşmaz, yazmaz
    std::fs::write(w.dir.join("periodic_manifest.json"), "{bozuk").unwrap();
    let r = exec_chat_backup(&w.dir, &h, &cfg, &mut st, true).unwrap();
    assert!(!r.ok && r.msg.starts_with("manifest okunamadı"), "{r:?}");
    assert_eq!(
        std::fs::read_to_string(w.dir.join("periodic_manifest.json")).unwrap(),
        "{bozuk"
    );
    std::fs::remove_file(w.dir.join("periodic_manifest.json")).unwrap();
    // manifest yok: koşar, manifest dosyaya yazılır ve durum girdisinden ayrılır
    let r = exec_chat_backup(&w.dir, &h, &cfg, &mut st, true).unwrap();
    assert!(r.ok && r.applied, "{r:?} {st:?}");
    assert!(
        !st.contains_key("manifest"),
        "manifest durum girdisinde kalmamalı"
    );
    assert!(st.contains_key("dump_stamps"));
    let m = std::fs::read_to_string(w.dir.join("periodic_manifest.json")).unwrap();
    assert!(m.contains("_maskver"), "{m}");
}
