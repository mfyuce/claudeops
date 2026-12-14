//! D8 parite: HTTP yüzeyi (`http::Http`) Python kehanetiyle (`parity/http_golden.py` -> `fixtures/http.json`): gerçek
//! `web_steward.http_get/http_post` dağıtımı, yanıt + yazılan belgeler (`review_pool.json`, `review_history.json`, `findings.json`) +
//! günlük + kanca çağrıları aynı. Bellek durumu (`_JOBS`, `_ACTIVE`) iki tarafa aynı içerikle enjekte edilir; `start_job`, `cancel_key`,
//! `self_verify`, `remote_verify`, `remote_ready`, model listeleri, sahiplik, kota, eklenti durumu KANCADIR (Python'da yamalı, çağrı
//! günlüğüne yazar). Git GERÇEK geçici depolar (+ BARE yerel uzaklar). Gerçek CLI/model/ağ YOK.
//! `deliberate_diff` (Python yanıtına uygulanan yama) ve `deliberate_twin` (ikiz Python koşusu = Rust beklentisi): Karar 1 (claude=0).
#![allow(clippy::field_reassign_with_default)]
mod common;
use common::{same, SERIAL};
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_core::targets::ReviewTarget;
use cops_review_run::evren_scale::{EvrenScale, Quota, QuotaFetch};
use cops_review_run::gitrun::RealExec;
use cops_review_run::http::{evren_quota_view, Http, HttpCfg, HttpHost, HttpRun, Reviewer};
use cops_review_run::localcopy;
use cops_review_run::runner::RunCfg;
use cops_review_run::selfverify::SelfVerifyCfg;
use cops_review_run::side::SideCfg;
use cops_review_run::slots::{slots_for, SlotConfig, SlotTable};
use cops_review_run::tick::{RunOps, SideOps, StartOut, Tick, TickCfg, TickHost};
use cops_review_run::verify::VerifyCfg;
use cops_state::json::{Json, Map};
use cops_state::{Backend, StateDir, StateDocs};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex};

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/http.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/http.json")).unwrap()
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
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| {
                    (
                        norm(&Value::String(k.clone()), root)
                            .as_str()
                            .unwrap()
                            .to_string(),
                        norm(x, root),
                    )
                })
                .collect(),
        ),
        x => x.clone(),
    }
}

fn rroot(root: &str, sid: &str) -> String {
    if sid == "default" {
        format!("{root}/state/steward")
    } else {
        format!("{root}/state/steward/stewards/{sid}")
    }
}

fn subs(t: &str, root: &str, heads: &[(String, String)]) -> String {
    let mut x = t
        .replace("@ROOT@", root)
        .replace("@RV@", &rroot(root, "rev"))
        .replace("@RW@", &rroot(root, "rvw"));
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
    } else if flag("git") {
        git(&["init", "-q", "-b", "main", p], None, root);
        wfile(&path.join("README"), "a\n");
        git(&["add", "README"], Some(&path), root);
        git(&["commit", "-q", "-m", "ilk"], Some(&path), root);
    }
    if flag("dirty") {
        wfile(&path.join("kirli.txt"), "x\n");
    }
}

// ───────────────────────── kancalar ───────────────────────────────────────────────────────────────

fn py_repr(s: &str) -> String {
    format!("'{s}'")
}

struct Scn {
    root: String,
    knobs: Mutex<Value>,
    hooks: Mutex<Vec<Value>>,
    events: Mutex<Vec<Value>>,
    clock: Mutex<f64>,
    cwds: Vec<(String, String)>,
    cfgs: Mutex<HashMap<String, Value>>,
    exec: RealExec,
    table: SlotTable,
    scale: EvrenScale,
    ticks: Mutex<HashMap<String, Arc<Tick>>>,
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
    fn strs(&self, name: &str) -> Vec<String> {
        self.knob(name)
            .as_array()
            .map(|a| a.iter().map(|x| sv(x).to_string()).collect())
            .unwrap_or_default()
    }
}

struct Fetch(Arc<Scn>);
impl QuotaFetch for Fetch {
    fn fetch(&self) -> Option<Quota> {
        let q = self.0.knob("quota");
        let f = |k: &str| q.get(k).and_then(Value::as_f64);
        q.is_object().then(|| Quota {
            concurrency_limit: f("concurrency_limit"),
            concurrent_requests: f("concurrent_requests"),
            daily_remaining_tokens: f("daily_remaining_tokens"),
            daily_limit_tokens: f("daily_limit_tokens"),
        })
    }
}

fn sid_of_root(root: &str) -> String {
    let p = Path::new(root);
    match p.parent().and_then(Path::file_name) {
        Some(n) if n == "stewards" => p.file_name().unwrap().to_string_lossy().into_owned(),
        _ => "default".into(),
    }
}

struct FakeHost(Arc<Scn>);
struct FakeRun(Arc<Scn>);
struct FakeSide;

impl TickHost for FakeHost {
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>) {
        let mut m = Map::new();
        for (k, v) in fields {
            m.insert(k, v);
        }
        self.0.events.lock().unwrap().push(json!([
            event,
            sid_of_root(root),
            from_j(&Json::Object(m))
        ]));
    }
    fn now(&self) -> f64 {
        *self.0.clock.lock().unwrap()
    }
    fn project_cwd(&self, name: &str) -> String {
        self.0
            .cwds
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, p)| p.clone())
            .unwrap_or_default()
    }
    fn remote_host(&self, project: &str) -> String {
        match self.0.knob("remote").get(project) {
            Some(e) if e["where"] == "remote" => sv(&e["host"]).to_string(),
            _ => String::new(),
        }
    }
    fn remote_choice(&self, name: &str) -> Option<(String, String)> {
        self.0.knob("remote").get(name).map(|e| {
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
        self.0.strs("owned")
    }
    fn available_models(&self) -> (Vec<String>, Vec<String>) {
        (self.0.strs("agy"), self.0.strs("evren"))
    }
    fn claude_catalog(&self) -> Map {
        match to_j(&self.0.knob("catalog")) {
            Json::Object(m) => m,
            _ => Map::new(),
        }
    }
    fn quota_blocking(&self) -> bool {
        false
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
    fn exec(&self) -> &dyn cops_review_run::gitrun::Exec {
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
                sid.is_empty() || j.get("sid").and_then(Value::as_str).unwrap_or("rev") == sid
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
        let keys: Vec<String> = self.running("").into_iter().map(|x| x.0).collect();
        self.0.table.busy_keys(&keys)
    }
    fn slots(&self, cfg: &RunCfg, now: f64) -> SlotConfig {
        slots_for(
            &self.0.table,
            &self.0.scale,
            &cfg.review_slots,
            &cfg.review_evren_autoscale,
            now,
            &Fetch(self.0.clone()),
        )
    }
    fn cancel_key(&self, key: &str) -> bool {
        self.0.hook(json!(["cancel_key", key]));
        self.0
            .knob("cancel")
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }
    fn start(&self, _c: &TickCfg, _p: &str, _t: &ReviewTarget, _cwd: &str) -> StartOut {
        StartOut {
            ok: true,
            error: None,
        }
    }
    fn recover_on_start(&self, _cfg: &RunCfg, _now: f64) -> Result<usize, String> {
        Ok(0)
    }
    fn recover_self_verify(&self) -> Result<usize, String> {
        Ok(0)
    }
    fn self_verify_running(&self) -> bool {
        false
    }
}

impl HttpRun for FakeRun {
    fn start_manual(
        &self,
        _cfg: &TickCfg,
        project: &str,
        target: &ReviewTarget,
        cwd: &str,
    ) -> Option<Json> {
        let key = target.key();
        self.0.hook(json!(["start", project, key, cwd, true]));
        let s = self.0.knob("start");
        let r = s
            .get(format!("{project}|{key}"))
            .or_else(|| s.get("*"))
            .cloned()
            .unwrap_or_else(|| {
                json!({"ok": true, "key": format!("{project}|{key}"), "file": format!("{}/f.md", self.0.root)})
            });
        Some(to_j(&r))
    }
    fn evren_view(&self, cfg: &RunCfg, now: f64) -> Json {
        evren_quota_view(
            &self.0.table,
            &self.0.scale,
            cfg,
            now,
            &Fetch(self.0.clone()),
        )
    }
    fn self_verify(&self, _cfg: &SelfVerifyCfg, project: &str, _cwd: &str, rows: &[Map]) -> Json {
        let rows_j = Json::Array(rows.iter().cloned().map(Json::Object).collect());
        self.0
            .hook(json!(["self_verify", project, from_j(&rows_j)]));
        to_j(&self.0.knob("selfv"))
    }
}

impl SideOps for FakeSide {
    fn process_verdicts(&self, _now: f64) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn auto_approve(&self, _c: &SideCfg, _now: f64) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn auto_export(&self, _c: &SideCfg, _now: f64) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn before_tbd(&self, _c: &SideCfg, _now: f64) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn store_reports(&self, _c: &SideCfg, _now: f64) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn store_commit(&self, _c: &SideCfg, _now: f64, _force: bool) -> Result<usize, String> {
        Ok(0)
    }
}

struct World {
    scn: Arc<Scn>,
    run: Arc<FakeRun>,
    state: PathBuf,
    backend: Backend,
}

impl World {
    fn store(&self, sid: &str) -> Arc<ReviewStore> {
        let docs = Arc::new(StateDocs::isolated(
            StateDir::at(self.state.clone()),
            Some(self.backend),
            "",
        ));
        Arc::new(ReviewStore::new(
            docs,
            ReviewPaths::for_sid(&self.state, sid).unwrap(),
        ))
    }
}

struct FakeHttp(Arc<World>);

impl HttpHost for FakeHttp {
    fn steward_ids(&self) -> Vec<String> {
        self.0.scn.strs("sids")
    }
    fn reviewer_ids(&self) -> Vec<String> {
        let mut v: Vec<String> = self.0.scn.cfgs.lock().unwrap().keys().cloned().collect();
        v.sort();
        v
    }
    fn role(&self, sid: &str) -> String {
        self.0
            .scn
            .cfgs
            .lock()
            .unwrap()
            .get(sid)
            .map_or("steward".to_string(), |c| sv(&c["role"]).to_string())
    }
    fn reviewer(&self, sid: &str) -> Option<Reviewer> {
        let cfg = cfg_of(self.0.scn.cfgs.lock().unwrap().get(sid)?);
        let store = self.0.store(sid);
        let tick = self
            .0
            .scn
            .ticks
            .lock()
            .unwrap()
            .entry(sid.to_string())
            .or_insert_with(|| {
                Arc::new(Tick::new(
                    store.clone(),
                    Arc::new(FakeHost(self.0.scn.clone())),
                    self.0.run.clone(),
                    Arc::new(FakeSide),
                ))
            })
            .clone();
        Some(Reviewer {
            cfg,
            store,
            tick,
            run: self.0.run.clone(),
            http_run: self.0.run.clone(),
        })
    }
    fn remote_where_rows(&self) -> Json {
        to_j(&self.0.scn.knob("where_rows"))
    }
    fn ext_status(&self) -> Json {
        to_j(&self.0.scn.knob("ext"))
    }
    fn lenses(&self) -> Vec<String> {
        let mut v = vec!["dry".to_string()];
        v.extend(self.0.scn.strs("lenses"));
        v
    }
    fn manual_export_needed(&self, _sid: &str) -> Json {
        to_j(&self.0.scn.knob("export_needed"))
    }
    fn remote_block_reason(&self, project: &str) -> String {
        let remote = self.0.scn.knob("remote");
        let Some(e) = remote.get(project) else {
            return String::new();
        };
        match sv(&e["where"]) {
            "local" => {
                let local = e.get("local").and_then(Value::as_str).unwrap_or("");
                if localcopy::eligible("local", local) {
                    String::new()
                } else {
                    "remote project: local copy path is missing or not a git repo (set local_path)"
                        .into()
                }
            }
            "remote" => {
                if self.0.scn.knob("remote_fn").as_bool().unwrap_or(true) {
                    String::new()
                } else {
                    "remote review driver is not wired".into()
                }
            }
            _ => "remote projects are not reviewed (v1)".into(),
        }
    }
    fn owned(&self, project: &str) -> bool {
        let k = &self.0.scn;
        k.knob("remote").get(project).is_some()
            || k.strs("owned").iter().any(|x| x == project)
            || k.strs("owners").iter().any(|x| x == project)
    }
    fn project_host(&self, project: &str) -> String {
        self.0
            .scn
            .knob("remote")
            .get(project)
            .map(|e| sv(&e["host"]).to_string())
            .unwrap_or_default()
    }
    fn remote_denied(&self, project: &str, rhost: &str) -> Option<Json> {
        self.0.scn.hook(json!(["remote_denied", project, rhost]));
        let d = self.0.scn.knob("rdenied");
        (!d.is_null()).then(|| to_j(&d))
    }
    fn remote_verify(&self, _sid: &str, project: &str, rhost: &str, rows: &[Map]) -> Option<Json> {
        let rows_j = Json::Array(rows.iter().cloned().map(Json::Object).collect());
        self.0
            .scn
            .hook(json!(["remote_verify", project, rhost, from_j(&rows_j)]));
        Some(to_j(&self.0.scn.knob("rverify")))
    }
}

fn _assert_sync<T: Sync + Send>() {}

#[test]
fn hooks_are_sync() {
    _assert_sync::<FakeHttp>();
    _assert_sync::<Http>();
    _assert_sync::<Reviewer>();
    _assert_sync::<cops_review_run::tick::RunnerOps>();
}

fn cfg_of(c: &Value) -> HttpCfg {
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
        review_claude_effort: s("review_claude_effort"),
        review_codex_effort: s("review_codex_effort"),
        review_codex_models: s("review_codex_models"),
        review_evren_models: s("review_evren_models"),
        review_agy_models: s("review_agy_models"),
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
    t.run.budget.review_max_context_kib = c["review_max_context_kib"].as_i64().unwrap();
    t.run.budget.review_max_read_kib = c["review_max_read_kib"].as_i64().unwrap();
    t.run.budget.review_max_tool_calls = c["review_max_tool_calls"].as_i64().unwrap();
    t.run.budget.review_evren_script = s("review_evren_script");
    t.run.budget.review_timeout_minutes = f("review_timeout_minutes");
    t.side.review_auto_approve = c["review_auto_approve"].as_i64().unwrap();
    t.side.review_auto_export = c["review_auto_export"].as_bool().unwrap();
    HttpCfg {
        tick: t,
        role: s("role"),
        auto_verify: c["review_auto_verify"].as_bool().unwrap(),
        verify_mode: s("review_verify_mode"),
        timeout_minutes: to_j(&c["review_timeout_minutes"]),
        min_gap_minutes: to_j(&c["review_min_gap_minutes"]),
    }
}

fn read_doc(p: &Path) -> Value {
    match std::fs::read_to_string(p) {
        Ok(t) => serde_json::from_str(&t).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

struct StepOut {
    dbrows: Value,
    ret: Option<Value>,
    hooks: Vec<Value>,
    events: Vec<Value>,
    docs: Value,
}

fn apply_patch(v: &mut Value, path: &[Value], to: &Value) {
    let mut cur = v;
    for p in path {
        cur = match p {
            Value::String(k) => cur.get_mut(k.as_str()).unwrap(),
            Value::Number(n) => cur.get_mut(n.as_u64().unwrap() as usize).unwrap(),
            _ => panic!("yol"),
        };
    }
    *cur = to.clone();
}

fn backend_of(v: &Value) -> Backend {
    match v["in"]["backend"].as_str().unwrap_or("files") {
        "dual" => Backend::Dual,
        "db" => Backend::Db,
        _ => Backend::Files,
    }
}

/// Python `store.py` şemasıyla boş DB (dual/db): şema kehanetten gelir.
fn make_db(state: &Path, schema: &Value) {
    std::fs::create_dir_all(state).unwrap();
    let c = rusqlite::Connection::open(state.join("claudeops.db")).unwrap();
    for q in schema["sql"].as_array().unwrap() {
        c.execute_batch(sv(q)).unwrap();
    }
    c.execute_batch(&format!("PRAGMA user_version={}", schema["user_version"]))
        .unwrap();
}

fn db_rows(state: &Path) -> Value {
    let p = state.join("claudeops.db");
    if !p.exists() {
        return Value::Null;
    }
    let c = rusqlite::Connection::open_with_flags(&p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let mut st = c
        .prepare("SELECT name, body FROM docs ORDER BY name")
        .unwrap();
    let rows: Vec<(String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut m = serde_json::Map::new();
    for (n, b) in rows {
        m.insert(n, serde_json::from_str(&b).unwrap_or(Value::String(b)));
    }
    Value::Object(m)
}

fn run_vector(v: &Value, schema: &Value, root_len: usize) -> (String, Vec<StepOut>) {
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
    let reviewers: Vec<String> = inp["reviewers"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    // belgeler (Python `write_docs`)
    for (sid, setup) in inp["docs"].as_object().unwrap() {
        let d = rroot(&root, sid);
        std::fs::create_dir_all(&d).unwrap();
        for (key, fnm) in [
            ("pool", "review_pool.json"),
            ("hist", "review_history.json"),
            ("findings", "findings.json"),
        ] {
            if !setup[key].is_null() {
                std::fs::write(
                    format!("{d}/{fnm}"),
                    subs(&setup[key].to_string(), &root, &heads),
                )
                .unwrap();
            }
            if let Some(raw) = setup.get(format!("raw_{key}")).and_then(Value::as_str) {
                std::fs::write(format!("{d}/{fnm}"), raw).unwrap();
            }
        }
    }
    for sid in &reviewers {
        std::fs::create_dir_all(rroot(&root, sid)).unwrap();
    }
    if let Some(files) = inp["files"].as_object() {
        for (p, text) in files {
            wfile(
                Path::new(&subs(p, &root, &heads)),
                &subs(sv(text), &root, &heads),
            );
        }
    }
    let mut knobs = serde_json::Map::new();
    for (k, x) in inp.as_object().unwrap() {
        if !matches!(
            k.as_str(),
            "steps" | "cfg" | "docs" | "reviewers" | "files" | "nodocs"
        ) {
            knobs.insert(k.clone(), sub(x, &root, &heads));
        }
    }
    let exec = GIT_ENV
        .iter()
        .fold(RealExec::from_process_env(), |e, (k, v)| e.with_env(k, v));
    let scn = Arc::new(Scn {
        root: root.clone(),
        knobs: Mutex::new(Value::Object(knobs)),
        hooks: Mutex::new(Vec::new()),
        events: Mutex::new(Vec::new()),
        clock: Mutex::new(0.0),
        cwds,
        cfgs: Mutex::new(HashMap::new()),
        exec,
        table: SlotTable::new(),
        scale: EvrenScale::new(),
        ticks: Mutex::new(HashMap::new()),
    });
    // bellek durumu: `active` (Python `_ACTIVE`)
    if let Some(a) = scn.knob("active").as_object() {
        for (k, mi) in a {
            scn.table.adopt(k, sv(&mi[0]));
        }
    }
    let run = Arc::new(FakeRun(scn.clone()));
    let backend = backend_of(v);
    let state = PathBuf::from(format!("{root}/state"));
    if backend != Backend::Files {
        make_db(&state, schema);
    }
    let world = Arc::new(World {
        scn: scn.clone(),
        run,
        state,
        backend,
    });
    let http = Http::new(Arc::new(FakeHttp(world.clone())));
    let twin = v.get("deliberate_twin").is_some();
    let mut out = Vec::new();
    for (i, st) in inp["steps"].as_array().unwrap().iter().enumerate() {
        let pyst = &v["py"]["steps"][i];
        // Rust HER ZAMAN özgün ayarla koşar (ikiz yalnız beklenen çıktıdır)
        *scn.cfgs.lock().unwrap() = pyst["cfgs"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, c)| (k.clone(), c.clone()))
            .collect();
        if let Some(set) = st.get("set").and_then(Value::as_object) {
            let mut k = scn.knobs.lock().unwrap();
            for (a, b) in set {
                k[a.as_str()] = sub(b, &root, &heads);
            }
        }
        if let Some(w) = st.get("write").and_then(Value::as_object) {
            for (p, tx) in w {
                wfile(Path::new(&subs(p, &root, &heads)), sv(tx));
            }
        }
        let now = st
            .get("now")
            .and_then(Value::as_f64)
            .unwrap_or(1797000000.5);
        *scn.clock.lock().unwrap() = now;
        scn.hooks.lock().unwrap().clear();
        scn.events.lock().unwrap().clear();
        let qs: Vec<(String, String)> = sub(&st["qs"], &root, &heads)
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, x)| (k.clone(), sv(x).to_string()))
            .collect();
        let path = sv(&st["path"]);
        let ret = if sv(&st["call"]) == "get" {
            http.get(path, &qs)
        } else {
            let data = to_j(&sub(st.get("data").unwrap_or(&json!({})), &root, &heads));
            http.post(path, &data, &qs)
        };
        let mut docs = serde_json::Map::new();
        let nodocs = inp["nodocs"].as_bool().unwrap_or(false);
        for sid in reviewers.iter().filter(|_| !nodocs) {
            let d = rroot(&root, sid);
            docs.insert(
                sid.clone(),
                json!({"pool": read_doc(&Path::new(&d).join("review_pool.json")),
                       "hist": read_doc(&Path::new(&d).join("review_history.json")),
                       "findings": read_doc(&Path::new(&d).join("findings.json"))}),
            );
        }
        let dbrows = if backend == Backend::Files {
            Value::Null
        } else {
            db_rows(&world.state)
        };
        out.push(StepOut {
            dbrows,
            ret: ret.map(|j| from_j(&j)),
            hooks: scn.hooks.lock().unwrap().clone(),
            events: scn.events.lock().unwrap().clone(),
            docs: Value::Object(docs),
        });
    }
    let _ = twin;
    (root, out)
}

fn check(
    name: &str,
    i: usize,
    got: &StepOut,
    want: &Value,
    passthrough: bool,
    root: &str,
    patch: Option<&Value>,
) {
    let lab = format!("{name} adım {i}");
    if passthrough {
        assert!(
            got.ret.is_none(),
            "{lab}: Python'a bırakılmalıydı: {:?}",
            got.ret
        );
        assert!(
            got.hooks.is_empty() && got.events.is_empty(),
            "{lab}: yan etki"
        );
        return;
    }
    let mut want_ret = want["ret"].clone();
    if let Some(p) = patch.filter(|p| !p.is_null()) {
        for e in p.as_array().unwrap() {
            let path = e[0].as_array().unwrap();
            assert_eq!(path[0], "ret");
            apply_patch(&mut want_ret, &path[1..], &e[1]);
        }
    }
    let ret = got
        .ret
        .as_ref()
        .unwrap_or_else(|| panic!("{lab}: Rust None döndü (Python yanıtı: {})", want["ret"]));
    let ret = norm(ret, root);
    assert!(
        same(&ret, &want_ret),
        "{lab}: dönüş\n  rust {ret}\n  py   {want_ret}"
    );
    let hooks = norm(&Value::Array(got.hooks.clone()), root);
    assert!(
        same(&hooks, &want["hooks"]),
        "{lab}: kancalar\n  rust {hooks}\n  py   {}",
        want["hooks"]
    );
    let ev = norm(&Value::Array(got.events.clone()), root);
    assert!(
        same(&ev, &want["events"]),
        "{lab}: olaylar\n  rust {ev}\n  py   {}",
        want["events"]
    );
    let dbr = norm(&got.dbrows, root);
    assert!(
        same(&dbr, &want["dbrows"]),
        "{lab}: DB satırları\n  rust {dbr}\n  py   {}",
        want["dbrows"]
    );
    let docs = norm(&got.docs, root);
    assert!(
        same(&docs, &want["docs"]),
        "{lab}: belgeler\n  rust {docs}\n  py   {}",
        want["docs"]
    );
}

#[test]
fn http_matches_python() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("TZ", "UTC");
    let fx = fixture();
    let root_len = fx["root_len"].as_u64().unwrap() as usize;
    let (mut n_vec, mut n_step, mut n_deliberate, mut n_pass) = (0, 0, 0, 0);
    for v in fx["vectors"].as_array().unwrap() {
        let name = sv(&v["name"]);
        let twin = v.get("deliberate_twin").is_some();
        let want_steps = if twin {
            &v["rust_py"]["steps"]
        } else {
            &v["py"]["steps"]
        };
        let (root, got) = run_vector(v, &fx["schema"], root_len);
        for (i, g) in got.iter().enumerate() {
            let passthrough = v["in"]["steps"][i]
                .get("passthrough")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if passthrough {
                n_pass += 1;
            }
            let patch = v["py"]["steps"][i].get("deliberate_diff");
            if patch.is_some_and(|p| !p.is_null()) {
                n_deliberate += 1;
            }
            check(name, i, g, &want_steps[i], passthrough, &root, patch);
            n_step += 1;
        }
        if twin {
            n_deliberate += 1;
            assert_ne!(
                v["py"]["steps"], v["rust_py"]["steps"],
                "{name}: bilinçli fark etiketi gereksiz"
            );
        }
        n_vec += 1;
    }
    assert!(n_vec >= 90, "vektör sayısı: {n_vec}");
    eprintln!("http parite: {n_vec} vektör, {n_step} adım ({n_pass} Python'a bırakılan), {n_deliberate} bilinçli fark");
}
