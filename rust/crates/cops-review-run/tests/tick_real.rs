//! D7 bütünleşik: GERÇEK `Tick` + GERÇEK `RunnerOps` (`Runner::run_job`, gerçek `/bin/sh -c _DETACH_SH` + `setsid`) + GERÇEK `Side`
//! (`impl SideOps for Side`) SAHTE ikili (`parity/fake_cli.py` `ucli`) ile. GERÇEK model/ağ ÇALIŞMAZ, `pkill` yok, yalnız kendi grubumuz.
//! Üretim bağdaştırıcılarının (Sync, `start`, `running_jobs`, iptal, yuva) derlendiğini ve Python tick akışını izlediğini doğrular.
#![allow(clippy::field_reassign_with_default)]
mod common;
use common::{reset, world, Lay, SERIAL};
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_run::gitrun::{Exec, RealExec};
use cops_review_run::side::{Side, SideHost, VerdictReader};
use cops_review_run::tick::{RunOps, RunnerOps, Tick, TickCfg, TickHost};
use cops_state::json::{Json, Map};
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REP: &str = "## R-1 | P2 | a.py:3 | Başlık\nGövde metni var.\n";

struct Host {
    root: String,
    owned: Vec<String>,
    exec: RealExec,
    events: Mutex<Vec<String>>,
}

impl TickHost for Host {
    fn log_event(&self, _root: &str, event: &str, _fields: Vec<(String, Json)>) {
        self.events.lock().unwrap().push(event.to_string());
    }
    fn now(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
    }
    fn project_cwd(&self, name: &str) -> String {
        format!("{}/proj/{name}", self.root)
    }
    fn remote_host(&self, _p: &str) -> String {
        String::new()
    }
    fn remote_choice(&self, _n: &str) -> Option<(String, String)> {
        None
    }
    fn remote_ready(&self, _p: &str) -> (bool, String) {
        (true, String::new())
    }
    fn local_owned_names(&self) -> Vec<String> {
        self.owned.clone()
    }
    fn available_models(&self) -> (Vec<String>, Vec<String>) {
        (vec![], vec!["glm-5.3".into()])
    }
    fn claude_catalog(&self) -> Map {
        Map::new()
    }
    fn quota_blocking(&self) -> bool {
        false
    }
    fn usage_provider(&self, _n: &str, _now: f64) -> Result<Option<Json>, String> {
        Ok(None)
    }
    fn exec(&self) -> &dyn Exec {
        &self.exec
    }
}

struct SideH {
    exec: RealExec,
}

impl SideHost for SideH {
    fn log_event(&self, _root: &str, _event: &str, _fields: Vec<(String, Json)>) {}
    fn notify_phone(&self, _t: &str, _title: Option<&str>) -> Result<bool, String> {
        Ok(false)
    }
    fn verdict_reader(&self) -> Option<&dyn VerdictReader> {
        None
    }
    fn remote_projects(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }
    fn export_local(
        &self,
        _p: &str,
        _f: &str,
        _n: f64,
        _b: &str,
        _s: &[&str],
    ) -> Result<Json, String> {
        Err("export kapalı".into())
    }
    fn mask_chat(&self, _t: &str) -> Option<String> {
        None
    }
    fn exec(&self) -> &dyn Exec {
        &self.exec
    }
}

fn history(l: &Lay) -> Value {
    serde_json::from_str(&std::fs::read_to_string(l.steward().join("review_history.json")).unwrap())
        .unwrap()
}

fn setup(
    slots: &str,
    fake: &Value,
    owned: &[&str],
) -> (tempfile::TempDir, Lay, Arc<RunnerOps>, Tick, TickCfg) {
    let t = tempfile::tempdir().unwrap();
    let l = Lay {
        d: t.path().to_path_buf(),
    };
    reset(&l, fake);
    for n in owned {
        std::fs::create_dir_all(l.d.join("proj").join(n)).unwrap();
    }
    let w = world(&l, &[], 0.5, None, None);
    let ops = Arc::new(RunnerOps::new(w.runner.clone()));
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(docs.clone(), ReviewPaths::at(l.steward())));
    let side = Arc::new(Side::new(
        store.clone(),
        docs,
        Arc::new(SideH {
            exec: RealExec::from_process_env(),
        }),
    ));
    let host = Arc::new(Host {
        root: l.d.to_string_lossy().into_owned(),
        owned: owned.iter().map(|s| s.to_string()).collect(),
        exec: RealExec::from_process_env(),
        events: Mutex::new(Vec::new()),
    });
    let tick = Tick::new(store, host, ops.clone(), side);
    let mut cfg = TickCfg::default();
    cfg.enabled = true;
    cfg.review_min_gap_minutes = 0;
    cfg.run.review_slots = slots.to_string();
    (t, l, ops, tick, cfg)
}

fn join_all(ops: &RunnerOps) {
    for h in ops.take_handles() {
        h.join().expect("koşu iş parçacığı çöktü");
    }
}

fn wait_for(f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(f(), "beklenen durum gelmedi");
}

fn status(l: &Lay, key: &str) -> Option<String> {
    history(l)["pairs"][key]["status"]
        .as_str()
        .map(str::to_string)
}

#[test]
fn single_mode_runs_one_job_per_tick_to_done() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fake = json!({"ucli": {"stdout": json!({"answer": REP}).to_string()}});
    let (_t, l, ops, tick, cfg) = setup("", &fake, &["alpha", "beta"]);
    let o = tick.tick(&cfg, None).unwrap();
    assert!(o.ok && o.started == 1, "{o:?}");
    let kinds: Vec<String> = o
        .actions
        .iter()
        .map(|a| a.get("kind").unwrap().to_compact())
        .collect();
    assert_eq!(kinds, ["\"pool_sync\"", "\"review_start\""]);
    join_all(&ops);
    let h = history(&l);
    let done: Vec<&String> = h["pairs"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, v)| v["status"] == "done")
        .map(|(k, _)| k)
        .collect();
    assert_eq!(done.len(), 1, "{h}");
    // ikinci tick sıradaki projeyi seçer, üçüncüde iş kalmaz
    let o2 = tick.tick(&cfg, None).unwrap();
    assert_eq!(o2.started, 1, "{o2:?}");
    join_all(&ops);
    let o3 = tick.tick(&cfg, None).unwrap();
    assert_eq!((o3.started, o3.noop), (0, true), "{o3:?}");
    assert_eq!(status(&l, "alpha|evren/glm-5.3").as_deref(), Some("done"));
    assert_eq!(status(&l, "beta|evren/glm-5.3").as_deref(), Some("done"));
}

#[test]
fn single_mode_reports_busy_while_a_job_runs() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let fake = json!({"ucli": {"sleep": 2.0, "stdout": json!({"answer": REP}).to_string()}});
    let (_t, l, ops, tick, cfg) = setup("", &fake, &["alpha", "beta"]);
    assert_eq!(tick.tick(&cfg, None).unwrap().started, 1);
    wait_for(|| l.bin().join("started").exists());
    let o = tick.tick(&cfg, None).unwrap();
    assert_eq!(o.started, 0);
    assert!(
        o.extra
            .iter()
            .any(|(k, v)| *k == "busy" && *v == Json::Bool(true)),
        "{o:?}"
    );
    join_all(&ops);
}

#[test]
fn slot_mode_starts_two_concurrent_jobs_and_disable_cancels_running() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let fake = json!({"ucli": {"sleep": 30.0, "stdout": json!({"answer": REP}).to_string()}});
    let (_t, l, ops, tick, mut cfg) = setup("evren=2", &fake, &["alpha", "beta", "gamma"]);
    let o = tick.tick(&cfg, None).unwrap();
    assert_eq!(o.started, 2, "{o:?}");
    wait_for(|| l.bin().join("started").exists());
    assert_eq!(ops.running("default").len(), 2);
    // yuva dolu: üçüncü proje başlamaz
    let o2 = tick.tick(&cfg, None).unwrap();
    assert_eq!(o2.started, 0, "{o2:?}");
    // kapalı kimlik: koşan iki iş iptal edilir
    cfg.enabled = false;
    let o3 = tick.tick(&cfg, None).unwrap();
    assert_eq!(o3.actions.len(), 2, "{o3:?}");
    assert!(o3.extra.iter().any(|(k, _)| *k == "disabled"));
    join_all(&ops);
    assert!(ops.running("default").is_empty());
}

#[test]
fn missing_project_dir_is_skipped_without_failure() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let fake = json!({"ucli": {"stdout": json!({"answer": REP}).to_string()}});
    let (_t, l, ops, tick, cfg) = setup("", &fake, &["alpha"]);
    // klasör silindi: proje atlanır (hazır değil), hiçbir iş başlamaz
    std::fs::remove_dir_all(l.d.join("proj/alpha")).unwrap();
    let o = tick.tick(&cfg, None).unwrap();
    assert_eq!((o.ok, o.started), (true, 0), "{o:?}");
    join_all(&ops);
}
