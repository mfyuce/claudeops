//! Ortak test yardımcıları (D5 `adopt.rs` / `selfverify.rs`): sahte ayar kancaları, düzen, normalleştiriciler.
//! `dry_run.rs` kendi kopyasını taşır (D4 dokunulmadı).
#![allow(dead_code)]
use cops_review_core::prompts::LensRegistry;
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_run::argv::AgyEffort;
use cops_review_run::env::ReviewSettings;
use cops_review_run::env::{RealPaths, RealReviewEnv, Timing};
use cops_review_run::evren_scale::{Quota, QuotaFetch};
use cops_review_run::runner::Runner;
use cops_state::json::Json;
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

pub static SERIAL: Mutex<()> = Mutex::new(());
pub const FAKE: &str = include_str!("../../parity/fake_cli.py");
pub const AGY_MODELS: [&str; 2] = ["gemini-3-pro-high", "gemini-3-flash"];
pub const SK: &str = "sk-DRYRUN-Zz9Yy8Xx7Ww6Vv5Uu4Tt3Ss2";
pub const EFFORT_OK: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

pub struct NoQuota;
impl QuotaFetch for NoQuota {
    fn fetch(&self) -> Option<Quota> {
        None
    }
}

pub struct FakeAgy;
impl AgyEffort for FakeAgy {
    fn model_effort_levels(&self, m: &str) -> Vec<String> {
        if m.ends_with("-high") {
            vec!["high".into()]
        } else {
            vec![]
        }
    }
    fn resolve_effort(&self, _m: &str, req: &str) -> String {
        req.to_string()
    }
}

/// Ayar kancaları: ikili çözümü `bin/` dizinine, `log_event` belleğe, `before_spawn` kapıya bağlı.
pub struct TestSettings {
    pub bin: PathBuf,
    pub base_env: Vec<(String, String)>,
    pub flags: HashSet<String>,
    pub bwrap: bool,
    pub gate: (Mutex<bool>, Condvar),
    pub events: Mutex<Vec<(String, Json)>>,
    pub lenses: LensRegistry,
}

impl TestSettings {
    pub fn arm(&self) {
        *self.gate.0.lock().unwrap() = false;
    }
    pub fn open(&self) {
        *self.gate.0.lock().unwrap() = true;
        self.gate.1.notify_all();
    }
}

impl ReviewSettings for TestSettings {
    fn resolved_binary(&self, cli: &str) -> String {
        self.bin.join(cli).to_string_lossy().into_owned()
    }
    fn ucli_binary(&self) -> String {
        self.resolved_binary("ucli")
    }
    fn supports_flag(&self, _binary: &str, flag: &str) -> bool {
        self.flags.contains(flag)
    }
    fn reasoning_effort(&self, model: &str, level: &str) -> Option<String> {
        (EFFORT_OK.contains(&level) && model != "gemma-4-31b").then(|| level.to_string())
    }
    fn ucli_endpoint(&self) -> String {
        "http://evren.test/v1".into()
    }
    fn agy_models(&self) -> Vec<String> {
        AGY_MODELS.iter().map(|s| s.to_string()).collect()
    }
    fn agy_effort(&self) -> &dyn AgyEffort {
        &FakeAgy
    }
    fn bwrap(&self) -> Option<String> {
        self.bwrap.then(|| self.resolved_binary("bwrap"))
    }
    fn byok_ucli(&self, _name: &str) -> String {
        String::new()
    }
    fn build_prompt(&self, p: &str, cwd: &str, lang: &str, lens: &str) -> Result<String, String> {
        self.lenses
            .build_review_prompt(p, cwd, lang, lens)
            .map_err(|e| e.to_string())
    }
    fn copilot_reset(&self, _now: f64) -> Option<f64> {
        None
    }
    fn is_remote(&self, _project: &str) -> bool {
        false
    }
    fn quota(&self) -> &dyn QuotaFetch {
        &NoQuota
    }
    fn base_env(&self) -> Vec<(String, String)> {
        self.base_env.clone()
    }
    fn before_spawn(&self) {
        let mut g = self.gate.0.lock().unwrap();
        let end = Instant::now() + Duration::from_secs(30);
        while !*g && Instant::now() < end {
            g = self
                .gate
                .1
                .wait_timeout(g, Duration::from_millis(50))
                .unwrap()
                .0;
        }
    }
    fn log_event(&self, _root: &str, event: &str, fields: Vec<(String, Json)>) {
        let mut m = cops_state::json::Map::new();
        for (k, v) in fields {
            m.insert(k, v);
        }
        self.events
            .lock()
            .unwrap()
            .push((event.to_string(), Json::Object(m)));
    }
}

pub fn write_exec(path: &Path, body: &str) {
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(body.as_bytes()).unwrap();
    f.sync_all().unwrap();
    drop(f);
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

pub fn to_json(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

/// Sayı eşitliği (8 ile 8.0 aynı) ve dizi/nesne özyinelemesi (anahtar sırası önemsiz).
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

pub fn norm(v: &Value, root: &str) -> Value {
    match v {
        Value::String(t) => Value::String(t.replace(root, "@ROOT@")),
        Value::Array(a) => Value::Array(a.iter().map(|x| norm(x, root)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, x)| (k.clone(), norm(x, root))).collect())
        }
        x => x.clone(),
    }
}

pub fn rd(p: &Path) -> Option<String> {
    std::fs::read(p)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Durum ağacı: `.io.jsonl` ayrı döner; `agy_home*`/`claude_cfg` dizinleri, `.lock`, geçmiş/bulgu belgeleri atlanır.
pub fn walk(
    base: &Path,
    dir: &Path,
    out: &mut serde_json::Map<String, Value>,
    io: &mut Option<String>,
) {
    let mut es: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777
        };
        if e.file_type().unwrap().is_dir() {
            if name.starts_with("agy_home") || name.starts_with("claude_cfg") {
                continue;
            }
            out.insert(format!("{rel}/"), json!(["dir", mode, null]));
            walk(base, &p, out, io);
        } else {
            if name.ends_with(".io.jsonl") {
                *io = Some(io.take().unwrap_or_default() + &rd(&p).unwrap_or_default());
                continue;
            }
            if name.ends_with(".lock") || name == "review_history.json" || name == "findings.json" {
                continue;
            }
            out.insert(rel, json!(["file", mode, rd(&p)]));
        }
    }
}

pub fn alive(pid: i64) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

pub struct Lay {
    pub d: PathBuf,
}
impl Lay {
    pub fn bin(&self) -> PathBuf {
        self.d.join("bin")
    }
    pub fn home(&self) -> PathBuf {
        self.d.join("home")
    }
    pub fn state(&self) -> PathBuf {
        self.d.join("state")
    }
    pub fn steward(&self) -> PathBuf {
        self.d.join("state/steward")
    }
}

pub const DEAD_PID: i64 = 4_000_000_000;

fn zero_volatile(v: &Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| {
                    let z = (k.ends_with("_at") || k == "seconds" || k == "at") && x.is_number();
                    (k.clone(), if z { json!(0) } else { zero_volatile(x) })
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(zero_volatile).collect()),
        x => x.clone(),
    }
}

pub fn history_norm(text: &str, root: &str, volatile: bool) -> Value {
    let mut h: Value = serde_json::from_str(text).unwrap();
    if let Some(pairs) = h.get_mut("pairs").and_then(Value::as_object_mut) {
        for rec in pairs.values_mut().filter_map(Value::as_object_mut) {
            if rec
                .get("pid")
                .and_then(Value::as_i64)
                .is_some_and(|p| p != DEAD_PID)
            {
                rec.insert("pid".into(), json!("@PID@"));
            }
            if rec
                .get("proc_start")
                .and_then(Value::as_str)
                .is_some_and(|p| p != "777" && p != "1")
            {
                rec.insert("proc_start".into(), json!("@PS@"));
            }
        }
    }
    if let Some(bl) = h.get_mut("blocks").and_then(Value::as_object_mut) {
        for b in bl.values_mut().filter_map(Value::as_object_mut) {
            b.remove("set_at");
        }
    }
    let h = if volatile { zero_volatile(&h) } else { h };
    norm(&h, root)
}

pub fn find_norm(v: &Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| {
                    let nx = if k.ends_with("_at") && x.is_number() {
                        json!(0)
                    } else {
                        find_norm(x)
                    };
                    (k.clone(), nx)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(find_norm).collect()),
        x => x.clone(),
    }
}

pub fn reset(l: &Lay, fake: &Value) {
    for sub in ["state", "proj", "bin", "home", "agylogs"] {
        let _ = std::fs::remove_dir_all(l.d.join(sub));
    }
    for sub in ["proj", "bin", "home"] {
        std::fs::create_dir_all(l.d.join(sub)).unwrap();
    }
    for n in ["claude", "codex", "copilot", "agy", "ucli"] {
        write_exec(&l.bin().join(n), FAKE);
    }
    std::fs::write(l.bin().join("scn.json"), fake.to_string()).unwrap();
    let cdir = l.home().join(".claude/claudeops");
    std::fs::create_dir_all(&cdir).unwrap();
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(cdir.join("ucli_api_key"))
        .unwrap();
    f.write_all(format!("{SK}\n").as_bytes()).unwrap();
}

pub struct World {
    pub settings: Arc<TestSettings>,
    pub env: Arc<RealReviewEnv>,
    pub runner: Arc<Runner>,
}

pub fn world(
    l: &Lay,
    flags: &[String],
    kill_grace: f64,
    clock: Option<f64>,
    verify_timeout: Option<Duration>,
) -> World {
    let root = l.d.to_str().unwrap().to_string();
    let bin = l.bin();
    let base_env: Vec<(String, String)> = vec![
        ("PATH".into(), bin.to_string_lossy().into_owned()),
        ("LANG".into(), "C.UTF-8".into()),
        ("HOME".into(), l.home().to_string_lossy().into_owned()),
        ("TZ".into(), "UTC".into()),
        ("TMUX_TMPDIR".into(), format!("{root}/tmux")),
        (
            "CLAUDEOPS_DIR".into(),
            l.state().to_string_lossy().into_owned(),
        ),
        ("CLAUDEOPS_EXTENSIONS".into(), "0".into()),
        ("CLAUDEOPS_DIAG_LOG".into(), format!("{root}/diag.log")),
    ];
    let settings = Arc::new(TestSettings {
        bin,
        base_env,
        flags: flags.iter().cloned().collect::<HashSet<_>>(),
        bwrap: false,
        gate: (Mutex::new(true), Condvar::new()),
        events: Mutex::new(Vec::new()),
        lenses: LensRegistry::default(),
    });
    let home = l.home().to_string_lossy().into_owned();
    let mut env = RealReviewEnv::new(
        settings.clone(),
        RealPaths::under(&home, &format!("{home}/.claude/claudeops/ucli_api_key")),
    )
    .with_timing(Timing {
        step: Duration::from_millis(200),
        heartbeat: Duration::from_secs(100),
        kill_grace: Duration::from_secs_f64(kill_grace),
        kill_wait: Duration::from_secs(5),
    });
    if let Some(now) = clock {
        env = env.with_clock(Arc::new(move || now));
    }
    if let Some(t) = verify_timeout {
        env = env.with_verify_timeout(t);
    }
    let env = Arc::new(env);
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(docs, ReviewPaths::at(l.steward())));
    let runner = Runner::new(env.clone(), store, "default");
    World {
        settings,
        env,
        runner,
    }
}
