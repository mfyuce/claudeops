//! A3 Rust'a özgü davranışlar (Python karşılığı yok ya da bilinçli fark): Shadow/Off kipleri, zamanlayıcı iskeleti (sahte
//! saat), `StopErr::Failed` = işaretleme yok, panik güvenliği, kanca. Sahte `AgentOps`; gerçek tmux/oturum YOK.
use cops_ep_agents::lifecycle::{parent_closed, parent_closed_hook, reap, Scheduler};
use cops_ep_agents::{AgentOps, Lifecycle, LifecycleEnv, Misses, ReapMode, StopErr};
use cops_providers::real::agents::{AgentRegistry, Sources};
use cops_providers::Paths;
use cops_state::TestEnv;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

fn now() -> f64 {
    1000.0
}

struct Fx {
    _t: TestEnv,
    paths: Paths,
}

fn fx(ledger: &str) -> Fx {
    let t = TestEnv::new().unwrap();
    let state = t.dir().root().to_path_buf();
    std::fs::write(state.join("ucli_agents.json"), ledger).unwrap();
    std::fs::create_dir_all(state.join("ucli_agent_tokens")).unwrap();
    std::fs::write(state.join("ucli_agent_tokens/p"), "tok").unwrap();
    let paths = Paths {
        claudeops_dir: state.to_string_lossy().into_owned(),
        home: t.root().to_string_lossy().into_owned(),
        repo_dir: t.root().to_string_lossy().into_owned(),
    };
    Fx { _t: t, paths }
}

const LEDGER: &str = r#"{"parents":{"p":{"seq":2,"sha256":"aa"}},"children":{
"p_aj1":{"parent":"p","status":"running","created":900.0,"max_cost_usd":1.0},
"p_aj2":{"parent":"p","status":"running","created":900.0}}}"#;

struct Env {
    reg: AgentRegistry,
    running: Option<HashSet<String>>,
    enabled: bool,
    events: Mutex<Vec<String>>,
}

impl Env {
    fn new(f: &Fx, running: &[&str]) -> Env {
        Env {
            reg: AgentRegistry::new(&f.paths).with_sources(Sources {
                now,
                ..Sources::default()
            }),
            running: Some(running.iter().map(|s| s.to_string()).collect()),
            enabled: true,
            events: Mutex::new(vec![]),
        }
    }
}

impl LifecycleEnv for Env {
    fn registry(&self) -> &AgentRegistry {
        &self.reg
    }
    fn sessions(&self) -> Result<HashSet<String>, String> {
        self.running.clone().ok_or_else(|| "OSError".into())
    }
    fn now(&self) -> f64 {
        now()
    }
    fn cost_usd(&self, _: &str) -> f64 {
        9.0
    }
    fn enabled(&self) -> bool {
        self.enabled
    }
    fn diag(&self, e: &str, _: &[(&str, String)]) {
        self.events.lock().unwrap().push(e.into());
    }
}

#[derive(Default)]
struct Ops {
    stops: Mutex<Vec<String>>,
    fail: Vec<String>,
    boom: bool,
}

impl AgentOps for Ops {
    fn send(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, name: &str) -> Result<(), StopErr> {
        assert!(!self.boom, "sahte panik");
        self.stops.lock().unwrap().push(name.into());
        if self.fail.iter().any(|n| n == name) {
            return Err(StopErr::Failed("kill refused".into()));
        }
        Ok(())
    }
    fn notify_status_changed(&self) {}
}

fn ledger(f: &Fx) -> String {
    std::fs::read_to_string(f.paths.claudeops_dir.clone() + "/ucli_agents.json").unwrap()
}

#[test]
fn shadow_logs_but_never_touches_anything() {
    let f = fx(LEDGER);
    let before = ledger(&f);
    let env = Env::new(&f, &["q"]);
    let ops = Ops::default();
    let m = Misses::new();
    for _ in 0..3 {
        let out = reap(&env, &ops, &m, ReapMode::Shadow);
        assert!(out.closed.is_empty());
    }
    let out = reap(&env, &ops, &m, ReapMode::Shadow);
    assert_eq!(out.would_close, vec!["p_aj1", "p_aj2"]);
    assert!(ops.stops.lock().unwrap().is_empty());
    assert_eq!(ledger(&f), before, "defter değişmedi");
    assert!(
        std::path::Path::new(&(f.paths.claudeops_dir.clone() + "/ucli_agent_tokens/p")).exists()
    );
    assert!(env
        .events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e == "ucli_agents_shadow_parent_closed"));
}

#[test]
fn shadow_cost_cap_and_exit_do_not_write() {
    let f = fx(LEDGER);
    let before = ledger(&f);
    let env = Env::new(&f, &["p", "p_aj1"]); // p_aj2 oturumsuz (exited), p_aj1 cap aşmış
    let ops = Ops::default();
    let out = reap(&env, &ops, &Misses::new(), ReapMode::Shadow);
    assert_eq!(out.would_close, vec!["p_aj1"]);
    assert!(out.closed.is_empty());
    assert!(ops.stops.lock().unwrap().is_empty());
    assert_eq!(ledger(&f), before);
}

#[test]
fn off_does_nothing() {
    let f = fx(LEDGER);
    let env = Env::new(&f, &[]);
    let ops = Ops::default();
    let m = Misses::new();
    let out = reap(&env, &ops, &m, ReapMode::Off);
    assert!(out.closed.is_empty() && out.would_close.is_empty());
    assert!(m.snapshot().is_empty());
    assert!(env.events.lock().unwrap().is_empty());
}

#[test]
fn failed_stop_leaves_child_unmarked_for_retry() {
    let f = fx(LEDGER);
    let env = Env::new(&f, &["p", "p_aj1", "p_aj2"]);
    let ops = Ops {
        fail: vec!["p_aj1".into()],
        ..Ops::default()
    };
    let m = Misses::new();
    let closed = parent_closed(&env, &ops, &m, "p");
    assert_eq!(closed, vec!["p_aj2"]);
    let l = ledger(&f);
    assert!(l.contains(r#""reason": "parent_closed""#));
    let rec = env.reg.get_child("p_aj1").unwrap();
    assert_eq!(rec.get("status").and_then(|s| s.as_str()), Some("running"));
    // yalnız tam adlar durduruldu
    assert_eq!(*ops.stops.lock().unwrap(), vec!["p_aj1", "p_aj2"]);
}

#[test]
fn cap_stop_failure_is_retried_not_marked() {
    let f = fx(LEDGER);
    let env = Env::new(&f, &["p", "p_aj1", "p_aj2"]);
    let ops = Ops {
        fail: vec!["p_aj1".into()],
        ..Ops::default()
    };
    let out = reap(&env, &ops, &Misses::new(), ReapMode::Active);
    assert!(out.closed.is_empty());
    let rec = env.reg.get_child("p_aj1").unwrap();
    assert_eq!(rec.get("status").and_then(|s| s.as_str()), Some("running"));
}

#[test]
fn parent_closed_never_panics() {
    let f = fx(LEDGER);
    let env = Env::new(&f, &["p", "p_aj1"]);
    let ops = Ops {
        boom: true,
        ..Ops::default()
    };
    assert!(parent_closed(&env, &ops, &Misses::new(), "p").is_empty());
    let out = reap(&env, &ops, &Misses::new(), ReapMode::Active);
    assert!(out.closed.is_empty());
}

#[test]
fn parent_closed_ignores_ucli_agents_setting() {
    let f = fx(LEDGER);
    let mut env = Env::new(&f, &["p", "p_aj1", "p_aj2"]);
    env.enabled = false; // R8
    let ops = Ops::default();
    assert_eq!(parent_closed(&env, &ops, &Misses::new(), "p").len(), 2);
}

#[test]
fn scheduler_first_run_after_interval_with_fake_clock() {
    let mut s = Scheduler::new(0.0, 30.0);
    assert!(!s.due(29.9));
    assert!(s.due(30.0));
    assert!(!s.due(59.9));
    assert!(s.due(90.0), "kaçırılan vakitler birikmez");
    assert!(!s.due(100.0));
    assert!(s.due(120.0));
}

#[test]
fn tick_respects_enabled_and_mode() {
    let f = fx(LEDGER);
    let mut env = Env::new(&f, &["p", "p_aj1", "p_aj2"]);
    let ops = Ops::default();
    let life = Lifecycle::new(0.0, ReapMode::Active);
    assert!(life.tick(10.0, &env, &ops).is_none(), "vakit gelmedi");
    env.enabled = false;
    assert!(
        life.tick(30.0, &env, &ops).is_some(),
        "ayar kapalı ama canlı çocuk var: süpürülür"
    );
    assert_eq!(
        *ops.stops.lock().unwrap(),
        vec!["p_aj1"],
        "tavanı aşan durduruldu"
    );
    env.enabled = true;
    assert!(life.tick(40.0, &env, &ops).is_none(), "sonraki vakit 60");
    life.set_mode(ReapMode::Off);
    assert!(life.tick(60.0, &env, &ops).is_none());
    // Gölge kipi temiz defterde: yukarıdaki etkin süpürme p_aj1'i kapattı.
    let f = fx(LEDGER);
    let env = Env::new(&f, &["p", "p_aj1", "p_aj2"]);
    let ops = Ops::default();
    life.set_mode(ReapMode::Shadow);
    let out = life.tick(90.0, &env, &ops).unwrap();
    assert!(out.closed.is_empty());
    assert_eq!(out.would_close, vec!["p_aj1"]);
    assert!(ops.stops.lock().unwrap().is_empty());
}

#[test]
fn hook_closes_children_and_clears_misses() {
    let f = fx(LEDGER);
    let env = Arc::new(Env::new(&f, &["p", "p_aj1", "p_aj2"]));
    let ops = Arc::new(Ops::default());
    let life = Arc::new(Lifecycle::new(0.0, ReapMode::Off));
    life.misses.set("p", 1);
    let hook = parent_closed_hook(life.clone(), env.clone(), ops.clone());
    hook("p");
    assert_eq!(*ops.stops.lock().unwrap(), vec!["p_aj1", "p_aj2"]);
    assert_eq!(life.misses.get("p"), 0);
    assert!(
        !std::path::Path::new(&(f.paths.claudeops_dir.clone() + "/ucli_agent_tokens/p")).exists()
    );
    hook("p_aj1"); // çocuk adı: yalnız işaret, panik yok
}
