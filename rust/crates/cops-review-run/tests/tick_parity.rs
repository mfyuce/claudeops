//! D7 parite: tick planlayıcı (`Tick`) ve yardımcıları, Python kehanetiyle (`parity/tick_golden.py` -> `fixtures/tick.json`) bire bir.
//! Yan işler, `start_job`, `cancel_key`, açılış kurtarması, model listeleri, kota bekçisi, kullanım durumu ve sahiplik KANCALARDIR
//! (Python'da yamalı, çağrı günlüğüne yazar); git GERÇEK geçici depolar (+ BARE yerel uzaklar, file://), alt süreç çağrıları kaydedilir
//! (argv çoklu kümesi). Gerçek CLI/model/ağ YOK. Karşılaştırılan: dönüş, kanca çağrıları (sıralı), `log_event`, git argv, durum belgeleri.
//! `deliberate_diff` vektörlerinde (claude=0, Karar 1) Rust sonucu, claude hedefleri hiç olmayan ikiz Python koşusuyla (`rust_py`) eşit olmalı.
#![allow(clippy::field_reassign_with_default)]
mod common;
use common::{same, SERIAL};
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_run::gitrun::{Exec, ExecOut, RealExec};
use cops_review_run::localcopy;
use cops_review_run::runner::RunCfg;
use cops_review_run::side::SideCfg;
use cops_review_run::slots::SlotConfig;
use cops_review_run::tick::{Ready, RunOps, SideOps, StartOut, Tick, TickCfg, TickHost};
use cops_review_run::verify::VerifyCfg;
use cops_state::json::{Json, Map};
use cops_state::{Backend, StateDir, StateDocs};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/tick.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/tick.json")).unwrap()
}

fn to_j(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap()
}

fn from_j(j: &Json) -> Value {
    serde_json::from_str(&j.to_compact()).unwrap()
}

fn sv(v: &Value) -> &str {
    v.as_str().unwrap()
}

static RX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9_/.\-]*cops-parity-[A-Za-z0-9_]{8}").unwrap());

fn norm(v: &Value, root: &str) -> Value {
    match v {
        Value::String(t) => Value::String(
            RX.replace_all(&t.replace(root, "@ROOT@"), "@ROOT@")
                .into_owned(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(|x| norm(x, root)).collect()),
        Value::Object(o) => {
            Value::Object(o.iter().map(|(k, x)| (k.clone(), norm(x, root))).collect())
        }
        x => x.clone(),
    }
}

fn subs(t: &str, root: &str, heads: &[(String, String)]) -> String {
    let sk = ["sk-ant-api03-", "Zq7Wv9Rt3Yp5Lm8Kd2", "Nb4Xc6"].concat();
    let mut x = t.replace("@ROOT@", root).replace("@SK@", &sk);
    for (n, h) in heads {
        x = x.replace(&format!("@HEAD:{n}@"), h);
    }
    x
}

fn sub(v: &Value, root: &str, heads: &[(String, String)]) -> Value {
    match v {
        Value::String(t) => Value::String(subs(t, root, heads)),
        Value::Array(a) => Value::Array(a.iter().map(|x| sub(x, root, heads)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (subs(k, root, heads), sub(x, root, heads)))
                .collect(),
        ),
        x => x.clone(),
    }
}

// ───────────────────────── git kurulumu ───────────────────────────────────────────────────────────

const GIT_ENV: [(&str, &str); 10] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ALLOW_PROTOCOL", "file"),
    ("GIT_AUTHOR_NAME", "Parite"),
    ("GIT_AUTHOR_EMAIL", "parite@example.invalid"),
    ("GIT_COMMITTER_NAME", "Parite"),
    ("GIT_COMMITTER_EMAIL", "parite@example.invalid"),
    ("GIT_AUTHOR_DATE", "2026-12-14T12:00:00 +0000"),
    ("GIT_COMMITTER_DATE", "2026-12-14T12:00:00 +0000"),
];

fn git_bin() -> String {
    for p in ["/usr/bin/git", "/bin/git", "/usr/local/bin/git"] {
        if Path::new(p).exists() {
            return p.into();
        }
    }
    panic!("git yok");
}

fn git(args: &[&str], cwd: Option<&Path>, root: &str) -> String {
    let mut c = Command::new(git_bin());
    c.args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("HOME", format!("{root}/home"))
        .env(
            "GIT_CEILING_DIRECTORIES",
            Path::new(root).parent().unwrap().to_str().unwrap(),
        );
    for (k, v) in GIT_ENV {
        c.env(k, v);
    }
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let o = c.output().unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn wfile(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Python `build_proj` ile aynı dizilim.
fn build_proj(root: &str, name: &str, spec: &Value) {
    let path = PathBuf::from(root).join("proj").join(name);
    if spec.is_null() {
        return;
    }
    std::fs::create_dir_all(&path).unwrap();
    let docs = |spec: &Value, path: &Path| {
        for (fnm, key) in [("TODO.md", "todo"), ("RTODO.md", "rtodo")] {
            if let Some(t) = spec.get(key).and_then(Value::as_str) {
                wfile(&path.join(fnm), t);
            }
        }
    };
    docs(spec, &path);
    let flag = |k: &str| spec.get(k).and_then(Value::as_bool).unwrap_or(false);
    let p = path.to_str().unwrap();
    if flag("bare") {
        let bare = format!("{root}/bare/{name}.git");
        let seed = PathBuf::from(format!("{root}/seed/{name}"));
        std::fs::create_dir_all(Path::new(&bare).parent().unwrap()).unwrap();
        git(&["init", "-q", "--bare", "-b", "main", &bare], None, root);
        std::fs::create_dir_all(&seed).unwrap();
        git(
            &["init", "-q", "-b", "main", seed.to_str().unwrap()],
            None,
            root,
        );
        wfile(&seed.join("README"), "a\n");
        git(&["add", "-A"], Some(&seed), root);
        git(&["commit", "-q", "-m", "ilk"], Some(&seed), root);
        git(&["remote", "add", "origin", &bare], Some(&seed), root);
        git(&["push", "-q", "origin", "main"], Some(&seed), root);
        std::fs::remove_dir_all(&path).unwrap();
        git(&["clone", "-q", &bare, p], None, root);
        docs(spec, &path);
        if flag("ahead") {
            wfile(&seed.join("yeni"), "b\n");
            git(&["add", "-A"], Some(&seed), root);
            git(&["commit", "-q", "-m", "ikinci"], Some(&seed), root);
            git(&["push", "-q", "origin", "main"], Some(&seed), root);
        }
        if flag("diverge") {
            wfile(&seed.join("uzak"), "u\n");
            git(&["add", "-A"], Some(&seed), root);
            git(&["commit", "-q", "-m", "uzak"], Some(&seed), root);
            git(&["push", "-q", "origin", "main"], Some(&seed), root);
            wfile(&path.join("yerel"), "y\n");
            git(&["add", "yerel"], Some(&path), root);
            git(&["commit", "-q", "-m", "yerel"], Some(&path), root);
        }
        if flag("nobranch") {
            git(&["branch", "-q", "--unset-upstream"], Some(&path), root);
        }
    } else if flag("git") {
        git(&["init", "-q", "-b", "main", p], None, root);
        wfile(&path.join("README"), "a\n");
        git(&["add", "README"], Some(&path), root);
        git(&["commit", "-q", "-m", "ilk"], Some(&path), root);
    }
    if flag("dirty") {
        wfile(&path.join("kirli.txt"), "x\n");
    }
    if flag("file") {
        wfile(&path.join("dosya"), "d\n");
    }
}

// ───────────────────────── kancalar ───────────────────────────────────────────────────────────────

/// `RealExec` + çağrı günlüğü (Python `git` sarmalayıcısının karşılığı).
struct RecExec {
    inner: RealExec,
    nogit: Mutex<bool>,
    calls: Mutex<Vec<String>>,
}

impl Exec for RecExec {
    fn exec(&self, argv: &[String], timeout: Duration) -> ExecOut {
        if *self.nogit.lock().unwrap() {
            // PATH'te git yok: Python `FileNotFoundError`
            return ExecOut::OsError;
        }
        self.calls.lock().unwrap().push(argv.join(" "));
        self.inner.exec(argv, timeout)
    }
}

struct Scn {
    root: String,
    knobs: Mutex<Value>,
    hooks: Mutex<Vec<Value>>,
    events: Mutex<Vec<Value>>,
    clock: Mutex<f64>,
    cwds: Mutex<Vec<(String, String)>>,
    exec: RecExec,
}

fn py_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut o = String::new();
    o.push(q);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if c == q => {
                o.push('\\');
                o.push(c);
            }
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

impl Scn {
    fn knob(&self, name: &str) -> Value {
        self.knobs
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn hook(&self, v: Value) {
        self.hooks.lock().unwrap().push(v);
    }

    /// Python `_scripted`: `{"raise": ileti}` ise `RuntimeError('ileti')` (Python `repr(e)`), değilse değer.
    fn scripted(&self, name: &str) -> Result<Value, String> {
        let v = self.knob(name);
        match v.get("raise").and_then(Value::as_str) {
            Some(m) => Err(format!("RuntimeError({})", py_repr(m))),
            None => Ok(v),
        }
    }

    fn strs(&self, name: &str) -> Result<Vec<String>, String> {
        let v = self.scripted(name)?;
        Ok(v.as_array()
            .map(|a| a.iter().map(|x| sv(x).to_string()).collect())
            .unwrap_or_default())
    }
}

struct FakeHost(Arc<Scn>);
struct FakeRun(Arc<Scn>);
struct FakeSide(Arc<Scn>);

impl TickHost for FakeHost {
    fn log_event(&self, _root: &str, event: &str, fields: Vec<(String, Json)>) {
        let mut m = Map::new();
        for (k, v) in fields {
            m.insert(k, v);
        }
        self.0
            .events
            .lock()
            .unwrap()
            .push(json!([event, from_j(&Json::Object(m))]));
    }
    fn now(&self) -> f64 {
        *self.0.clock.lock().unwrap()
    }
    fn project_cwd(&self, name: &str) -> String {
        self.0
            .cwds
            .lock()
            .unwrap()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, p)| p.clone())
            .unwrap_or_default()
    }
    fn remote_host(&self, project: &str) -> String {
        let r = self.0.knob("remote");
        match r.get(project) {
            Some(e) if e["where"] == "remote" => sv(&e["host"]).to_string(),
            _ => String::new(),
        }
    }
    fn remote_choice(&self, name: &str) -> Option<(String, String)> {
        let r = self.0.knob("remote");
        r.get(name).map(|e| {
            (
                sv(&e["where"]).to_string(),
                e.get("local")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
        })
    }
    fn remote_ready(&self, project: &str) -> (bool, String) {
        self.0.hook(json!(["remote_ready", project]));
        match self.0.knob("remote_ready").get(project) {
            Some(v) => (v[0].as_bool().unwrap(), sv(&v[1]).to_string()),
            None => (true, String::new()),
        }
    }
    fn local_owned_names(&self) -> Vec<String> {
        self.0
            .knob("owned")
            .as_array()
            .unwrap()
            .iter()
            .map(|x| sv(x).to_string())
            .collect()
    }
    fn available_models(&self) -> (Vec<String>, Vec<String>) {
        let l = |k: &str| -> Vec<String> {
            self.0
                .knob(k)
                .as_array()
                .unwrap()
                .iter()
                .map(|x| sv(x).to_string())
                .collect()
        };
        (l("agy"), l("evren"))
    }
    fn claude_catalog(&self) -> Map {
        match to_j(&self.0.knob("catalog")) {
            Json::Object(m) => m,
            _ => Map::new(),
        }
    }
    fn quota_blocking(&self) -> bool {
        self.0.knob("qblock").as_bool().unwrap_or(false)
    }
    fn usage_provider(&self, name: &str, _now: f64) -> Result<Option<Json>, String> {
        match self.0.knob("usage").get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(v) if v.get("raise").is_some() => {
                Err(format!("RuntimeError({})", py_repr(sv(&v["raise"]))))
            }
            Some(v) => Ok(Some(to_j(v))),
        }
    }
    fn ask_remote_choice(&self, now: f64) -> Result<Option<String>, String> {
        self.0.hook(json!(["ask_remote_choice", now]));
        let v = self.0.scripted("ask")?;
        Ok(v.as_str().map(str::to_string))
    }
    fn sweep_remote(&self, now: f64) -> Result<Vec<String>, String> {
        self.0.hook(json!(["sweep_remote", now]));
        self.0.strs("sweep")
    }
    fn exec(&self) -> &dyn Exec {
        &self.0.exec
    }
}

impl RunOps for FakeRun {
    fn running(&self, sid: &str) -> Vec<(String, bool)> {
        let mut v: Vec<(String, bool)> = self
            .0
            .knob("jobs")
            .as_array()
            .unwrap()
            .iter()
            .filter(|j| {
                sid.is_empty() || j.get("sid").and_then(Value::as_str).unwrap_or("default") == sid
            })
            .map(|j| {
                (
                    sv(&j["key"]).to_string(),
                    j.get("manual").and_then(Value::as_bool).unwrap_or(false),
                )
            })
            .collect();
        v.sort();
        v
    }
    fn busy_keys(&self) -> Vec<String> {
        let mut s: BTreeSet<String> = self.running("").into_iter().map(|x| x.0).collect();
        if let Some(a) = self.0.knob("active").as_object() {
            s.extend(a.keys().cloned());
        }
        s.into_iter().collect()
    }
    fn slots(&self, cfg: &RunCfg, _now: f64) -> SlotConfig {
        SlotConfig::from_spec(&cfg.review_slots)
    }
    fn cancel_key(&self, key: &str) -> bool {
        self.0.hook(json!(["cancel_key", key]));
        self.0
            .knob("cancel")
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }
    fn start(
        &self,
        _cfg: &TickCfg,
        project: &str,
        target: &cops_review_core::targets::ReviewTarget,
        cwd: &str,
    ) -> StartOut {
        let key = target.key();
        self.0.hook(json!(["start", project, key, cwd]));
        let s = self.0.knob("start");
        let r = s
            .get(format!("{project}|{key}"))
            .or_else(|| s.get("*"))
            .cloned()
            .unwrap_or(json!({"ok": true}));
        StartOut {
            ok: r["ok"].as_bool().unwrap_or(false),
            error: r.get("error").and_then(Value::as_str).map(str::to_string),
        }
    }
    fn recover_on_start(&self, _cfg: &RunCfg, now: f64) -> Result<usize, String> {
        self.0.hook(json!(["recover_on_start", now]));
        Ok(self.0.scripted("recover")?.as_u64().unwrap_or(0) as usize)
    }
    fn recover_self_verify(&self) -> Result<usize, String> {
        self.0.hook(json!(["recover_self_verify"]));
        Ok(self.0.scripted("recover_sv")?.as_u64().unwrap_or(0) as usize)
    }
    fn self_verify_running(&self) -> bool {
        self.0.knob("svrun").as_bool().unwrap_or(false)
    }
}

impl SideOps for FakeSide {
    fn process_verdicts(&self, now: f64) -> Result<Vec<String>, String> {
        self.0.hook(json!(["process_verdicts", now]));
        self.0.strs("v_verdicts")
    }
    fn auto_approve(&self, _c: &SideCfg, now: f64) -> Result<Vec<String>, String> {
        self.0.hook(json!(["auto_approve", now]));
        self.0.strs("v_auto_approve")
    }
    fn auto_export(&self, _c: &SideCfg, now: f64) -> Result<Vec<String>, String> {
        self.0.hook(json!(["auto_export", now]));
        self.0.strs("v_auto_export")
    }
    fn before_tbd(&self, _c: &SideCfg, now: f64) -> Result<Vec<String>, String> {
        self.0.hook(json!(["before_tbd", now]));
        self.0.strs("v_before_tbd")
    }
    fn store_reports(&self, _c: &SideCfg, _now: f64) -> Result<Vec<String>, String> {
        self.0.hook(json!(["store_reports"]));
        self.0.strs("v_store_reports")
    }
    fn store_commit(&self, _c: &SideCfg, now: f64, force: bool) -> Result<usize, String> {
        self.0.hook(json!(["store_commit", now, force]));
        Ok(self.0.scripted("v_store_commit")?.as_u64().unwrap_or(0) as usize)
    }
}

fn _assert_sync<T: Sync + Send>() {}

#[test]
fn hooks_are_sync() {
    _assert_sync::<FakeHost>();
    _assert_sync::<FakeRun>();
    _assert_sync::<FakeSide>();
    _assert_sync::<Tick>();
    _assert_sync::<cops_review_run::tick::RunnerOps>();
}

// ───────────────────────── senaryo çalıştırıcı ────────────────────────────────────────────────────

fn cfg_of(c: &Value) -> TickCfg {
    let s = |k: &str| sv(&c[k]).to_string();
    let f = |k: &str| c[k].as_f64().unwrap();
    let mut t = TickCfg::default();
    t.sid = s("sid");
    t.enabled = c["enabled"].as_bool().unwrap();
    t.drain = c["drain"].as_bool().unwrap();
    t.lang = s("lang");
    t.review_min_gap_minutes = c["review_min_gap_minutes"].as_i64().unwrap();
    t.review_window_hours = to_j(&c["review_window_hours"]);
    t.review_backlog_max = c["review_backlog_max"].as_i64().unwrap();
    t.review_anthropic_projects = s("review_anthropic_projects");
    t.review_anthropic_budget_usd = f("review_anthropic_budget_usd");
    t.review_copilot_stop_pct = f("review_copilot_stop_pct");
    t.verify = VerifyCfg {
        review_verify_provider: s("review_verify_provider"),
        review_verify_model: s("review_verify_model"),
        ..Default::default()
    };
    t.run.review.review_agy_models = s("review_agy_models");
    t.run.review.review_evren_models = s("review_evren_models");
    t.run.review.review_claude_models = s("review_claude_models");
    t.run.review.review_codex_models = s("review_codex_models");
    t.run.review.review_copilot_models = s("review_copilot_models");
    t.run.review.review_anthropic_models = s("review_anthropic_models");
    t.run.review.review_excluded = s("review_excluded");
    t.run.review.review_claude_auth = s("review_claude_auth");
    t.run.review.review_claude_effort = s("review_claude_effort");
    t.run.review.review_codex_effort = s("review_codex_effort");
    t.run.review.review_copilot_effort = s("review_copilot_effort");
    t.run.review_slots = s("review_slots");
    t.run.review_evren_autoscale = s("review_evren_autoscale");
    t
}

fn read_doc(p: &Path) -> Value {
    match std::fs::read_to_string(p) {
        Ok(t) => serde_json::from_str(&t).unwrap(),
        Err(_) => Value::Null,
    }
}

struct StepOut {
    ret: Value,
    raised: bool,
    hooks: Vec<Value>,
    events: Vec<Value>,
    git: Vec<String>,
    hist: Value,
    pool: Value,
}

fn run_vector(v: &Value, twin: bool, root_len: usize) -> (String, Vec<StepOut>) {
    let name = sv(&v["name"]);
    let inp = &v["in"];
    let t = tempfile::Builder::new()
        .prefix("cops-parity-")
        .rand_bytes(8)
        .tempdir()
        .unwrap();
    let root = t.path().to_str().unwrap().to_string();
    assert_eq!(
        root.len(),
        root_len,
        "{name}: kök yol uzunluğu Python kehanetiyle aynı olmalı (TMPDIR değişmiş mi?)"
    );
    std::fs::create_dir_all(format!("{root}/home")).unwrap();
    // projeler
    let mut projects: Vec<(String, Value)> = inp["projects"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, x)| (k.clone(), x.clone()))
        .collect();
    for n in inp["owned"].as_array().unwrap() {
        if !projects.iter().any(|(k, _)| k == sv(n)) {
            projects.push((sv(n).to_string(), json!({})));
        }
    }
    let mut cwds = Vec::new();
    let mut heads: Vec<(String, String)> = Vec::new();
    for (n, spec) in &projects {
        cwds.push((n.clone(), format!("{root}/proj/{n}")));
        build_proj(&root, n, spec);
        let is_git = spec.get("git").and_then(Value::as_bool).unwrap_or(false)
            || spec.get("bare").and_then(Value::as_bool).unwrap_or(false);
        if !spec.is_null() && is_git {
            heads.push((
                n.clone(),
                git(
                    &["rev-parse", "HEAD"],
                    Some(&PathBuf::from(format!("{root}/proj/{n}"))),
                    &root,
                ),
            ));
        }
    }
    // belgeler
    let steward = PathBuf::from(format!("{root}/state/steward"));
    std::fs::create_dir_all(&steward).unwrap();
    for (key, fnm) in [
        ("pool", "review_pool.json"),
        ("hist", "review_history.json"),
    ] {
        if !inp[key].is_null() {
            let text = subs(&inp[key].to_string(), &root, &heads);
            std::fs::write(steward.join(fnm), text).unwrap();
        }
    }
    for s in inp["spend"].as_array().unwrap() {
        let rel = s.get("rel").and_then(Value::as_str).unwrap_or("T1");
        let model = s
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("claude-sonnet-5-5");
        let p = steward
            .join("reviews")
            .join(sv(&s["proj"]))
            .join("anthropic")
            .join(model)
            .join(rel)
            .join(format!("{rel}.usage.jsonl"));
        let body = match s.get("raw").and_then(Value::as_str) {
            Some(r) => r.to_string(),
            None => format!(
                "{}\n",
                json!({"event": "request", "usage": {"prompt_tokens": s["prompt_tokens"], "cached_tokens": 0, "completion_tokens": 0}})
            ),
        };
        wfile(&p, &body);
    }
    // kancalar
    let mut knobs = serde_json::Map::new();
    for (k, x) in inp.as_object().unwrap() {
        if !matches!(k.as_str(), "steps" | "cfg") {
            knobs.insert(k.clone(), sub(x, &root, &heads));
        }
    }
    let exec = RecExec {
        inner: GIT_ENV
            .iter()
            .fold(RealExec::from_process_env(), |e, (k, v)| e.with_env(k, v)),
        nogit: Mutex::new(false),
        calls: Mutex::new(Vec::new()),
    };
    let scn = Arc::new(Scn {
        root: root.clone(),
        knobs: Mutex::new(Value::Object(knobs)),
        hooks: Mutex::new(Vec::new()),
        events: Mutex::new(Vec::new()),
        clock: Mutex::new(0.0),
        cwds: Mutex::new(cwds),
        exec,
    });
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(format!("{root}/state")),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(docs, ReviewPaths::at(&steward)));
    let tick = Tick::new(
        store.clone(),
        Arc::new(FakeHost(scn.clone())),
        Arc::new(FakeRun(scn.clone())),
        Arc::new(FakeSide(scn.clone())),
    );
    // işler: `jobs`/`active` kancalardan okunur; `active` anahtarları `knob("active")`
    let mut out = Vec::new();
    for (i, st) in inp["steps"].as_array().unwrap().iter().enumerate() {
        let pyst = &v["py"]["steps"][i];
        let cfg_v = if twin {
            &v["rust_py"]["steps"][i]["cfg"]
        } else {
            &pyst["cfg"]
        };
        let cfg = cfg_of(cfg_v);
        if let Some(set) = st.get("set").and_then(Value::as_object) {
            let mut k = scn.knobs.lock().unwrap();
            for (a, b) in set {
                k[a.as_str()] = sub(b, &root, &heads);
            }
        }
        let now = st
            .get("now")
            .and_then(Value::as_f64)
            .unwrap_or(1797000000.5);
        let clock = st.get("clock").and_then(Value::as_f64).unwrap_or(now);
        *scn.clock.lock().unwrap() = clock;
        scn.hooks.lock().unwrap().clear();
        scn.events.lock().unwrap().clear();
        scn.exec.calls.lock().unwrap().clear();
        *scn.exec.nogit.lock().unwrap() = st.get("nogit").and_then(Value::as_bool).unwrap_or(false);
        let args = sub(st.get("args").unwrap_or(&json!([])), &root, &heads);
        let (ret, raised) = run_step(&tick, &scn, &store, &cfg, sv(&st["fn"]), &args, now, clock);
        *scn.exec.nogit.lock().unwrap() = false;
        let mut git_calls = scn.exec.calls.lock().unwrap().clone();
        git_calls.sort();
        out.push(StepOut {
            ret,
            raised,
            hooks: scn.hooks.lock().unwrap().clone(),
            events: scn.events.lock().unwrap().clone(),
            git: git_calls,
            hist: read_doc(&steward.join("review_history.json")),
            pool: read_doc(&steward.join("review_pool.json")),
        });
    }
    (root, out)
}

fn keys_of(ts: &[cops_review_core::targets::ReviewTarget]) -> Value {
    json!(ts.iter().map(|t| t.key()).collect::<Vec<_>>())
}

#[allow(clippy::too_many_arguments)]
fn run_step(
    tick: &Tick,
    scn: &Scn,
    store: &ReviewStore,
    cfg: &TickCfg,
    f: &str,
    a: &Value,
    now: f64,
    clock: f64,
) -> (Value, bool) {
    let ok = |v: Value| (v, false);
    let s0 = || sv(&a[0]).to_string();
    let host_exec: &dyn Exec = &scn.exec;
    match f {
        "tick" => match tick.tick(cfg, Some(now)) {
            Ok(o) => ok(from_j(&o.to_json())),
            Err(_) => (Value::Null, true),
        },
        "disable" => ok(from_j(&tick.review_disable(cfg).to_json())),
        "cancel_all" => ok(json!(tick.cancel_all(sv(&a[0]), sv(&a[1])))),
        "backlog" => ok(json!(tick.review_backlog(&s0(), clock))),
        "backlog_skip" => ok(json!(tick.backlog_skip(cfg, &store.load_pool().unwrap()))),
        "anth_excluded" => ok(json!(Tick::anthropic_excluded(
            cfg,
            &store.load_pool().unwrap()
        ))),
        "anth_trial" => {
            let h = Json::Object(store.load_history().unwrap());
            ok(json!(Tick::anthropic_trial_complete(
                cfg,
                &h,
                &tick.current_targets(cfg)
            )))
        }
        "anth_filter" => {
            let h = Json::Object(store.load_history().unwrap());
            let ts = tick.anthropic_filter(cfg, tick.current_targets(cfg), Some(&h));
            ok(keys_of(&ts))
        }
        "anth_block" => ok(json!(tick.anthropic_budget_block(cfg))),
        "refresh_agy" => match tick.refresh_agy_blocks(&tick.current_targets(cfg), now) {
            Ok(c) => ok(json!(c)),
            Err(_) => (Value::Null, true),
        },
        "refresh_copilot" => {
            match tick.refresh_copilot_blocks(cfg, &tick.current_targets(cfg), now) {
                Ok(c) => ok(json!(c)),
                Err(_) => (Value::Null, true),
            }
        }
        "copilot_info" => match tick.copilot_quota_info(now) {
            Ok(Some((p, r, d))) => ok(json!([p, r, d])),
            Ok(None) => ok(Value::Null),
            Err(_) => (Value::Null, true),
        },
        "sync_pool" => match tick.sync_pool(now) {
            Ok((p, c)) => ok(json!([from_j(&p), c])),
            Err(_) => (Value::Null, true),
        },
        "targets" => ok(keys_of(&tick.current_targets(cfg))),
        "head_of" => ok(json!(tick.head_of(&s0()))),
        "ready" => {
            let key = sv(&a[1]);
            let ts = tick.current_targets(cfg);
            let t = ts.iter().find(|t| t.key() == key).expect("hedef");
            let mut acts = Vec::new();
            let (st, cwd) = tick.ready_project(&s0(), t, now, &mut acts);
            let st = match st {
                Ready::Ok => "ok",
                Ready::Mode => "mode",
                Ready::Proj => "proj",
            };
            ok(
                json!({"state": st, "cwd": cwd, "actions": acts.iter().map(from_j).collect::<Vec<_>>()}),
            )
        }
        "prepare" => {
            let (o, m) = tick.prepare_project(&s0());
            ok(json!([o, m]))
        }
        "review_cwd" => ok(json!(tick.review_cwd(&s0()))),
        "is_git_dir" => ok(json!(localcopy::is_git_dir(&s0()))),
        "find_local_copy" => {
            let roots: Vec<String> = a[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| sv(x).to_string())
                .collect();
            let rr: Vec<&str> = roots.iter().map(String::as_str).collect();
            let home = format!("{}/home", scn.root);
            ok(json!(localcopy::find_local_copy(&s0(), &rr, &home)))
        }
        "eligible" => ok(json!(localcopy::eligible(sv(&a[0]), sv(&a[1])))),
        "prepare_copy" => {
            let (o, m) = localcopy::prepare_copy(host_exec, &s0());
            ok(json!([o, m]))
        }
        "project_head" => ok(json!(localcopy::project_head(host_exec, &s0()))),
        "write" => {
            wfile(Path::new(&s0()), sv(&a[1]));
            ok(Value::Null)
        }
        "remove" => {
            std::fs::remove_file(s0()).unwrap();
            ok(Value::Null)
        }
        x => panic!("bilinmeyen adım {x}"),
    }
}

fn check(name: &str, i: usize, got: &StepOut, want: &Value, root_of: &str) {
    let w = |k: &str| want[k].clone();
    let lab = format!("{name} adım {i}");
    assert_eq!(got.raised, !want["raise"].is_null(), "{lab}: istisna");
    assert!(
        same(&norm(&got.ret, root_of), &w("ret")),
        "{lab}: dönüş\n  rust {}\n  py   {}",
        norm(&got.ret, root_of),
        w("ret")
    );
    let hooks = norm(&Value::Array(got.hooks.clone()), root_of);
    assert!(
        same(&hooks, &w("hooks")),
        "{lab}: kancalar\n  rust {hooks}\n  py   {}",
        w("hooks")
    );
    let ev = norm(&Value::Array(got.events.clone()), root_of);
    assert!(
        same(&ev, &w("events")),
        "{lab}: olaylar\n  rust {ev}\n  py   {}",
        w("events")
    );
    let git = norm(&json!(got.git), root_of);
    assert!(
        same(&git, &w("git")),
        "{lab}: git\n  rust {git}\n  py   {}",
        w("git")
    );
    let docs = json!({"hist": got.hist, "pool": got.pool});
    let docs = norm(&docs, root_of);
    assert!(
        same(&docs, &w("docs")),
        "{lab}: belgeler\n  rust {docs}\n  py   {}",
        w("docs")
    );
}

#[test]
fn tick_matches_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // `agy /usage: ... yenilenme <yerel saat>`: Python kehaneti TZ=UTC ile üretildi
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let root_len = fx["root_len"].as_u64().unwrap() as usize;
    let (mut n_vec, mut n_step, mut n_deliberate) = (0, 0, 0);
    for v in fx["vectors"].as_array().unwrap() {
        let name = sv(&v["name"]);
        let deliberate = v.get("deliberate_diff").is_some();
        let want_steps = if deliberate {
            &v["rust_py"]["steps"]
        } else {
            &v["py"]["steps"]
        };
        let (root, got) = run_vector(v, deliberate, root_len);
        for (i, g) in got.iter().enumerate() {
            check(name, i, g, &want_steps[i], &root);
            n_step += 1;
        }
        if deliberate {
            n_deliberate += 1;
            // Python claude'u başlatır: özgün Python sonucu ikizden ayrışmalı (etiket gerçek)
            assert_ne!(
                v["py"]["steps"], v["rust_py"]["steps"],
                "{name}: bilinçli fark etiketi gereksiz"
            );
        }
        n_vec += 1;
    }
    assert!(n_vec >= 100, "vektör sayısı: {n_vec}");
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/tick.json"))
        .unwrap();
    assert!(
        !raw.contains("Zq7Wv9Rt3Yp5"),
        "fixture'da sahte sır değeri var"
    );
    eprintln!("tick parite: {n_vec} vektör, {n_step} adım, {n_deliberate} bilinçli fark");
}
