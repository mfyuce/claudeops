//! Ortak test dünyası: geçici durum dizini (canlı `~/.claude/claudeops`a ASLA dokunulmaz), sahte uzak host G/Ç, gerçek
//! `StewardOwnership` + `StewardQuestions` + `RemoteOps` + `Runner` + `WireSettings` + `WireTickHost`.
#![allow(dead_code)]
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_providers::real::Env;
use cops_providers::Paths;
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_run::env::{RealPaths, RealReviewEnv, ReviewSettings};
use cops_review_run::remote::ops::{RemoteOps, RemoteQuestion};
use cops_review_run::remote::{DeniedLog, RemoteReviewIo};
use cops_review_run::runner::Runner;
use cops_review_wire::{StewardOwnership, StewardQuestions, WireCore, WireSettings, WireTickHost};
use cops_state::json::Json;
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub fn write_json(p: &Path, v: &Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

pub fn write_exec(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn read_json(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Sahte uzak host: ağa çıkmaz; olayları ve çağrıları kaydeder.
#[derive(Default)]
pub struct FakeIo {
    pub events: Mutex<Vec<(String, String)>>,
    pub denied: DeniedLog,
    pub calls: Mutex<Vec<String>>,
}

impl RemoteReviewIo for FakeIo {
    fn post(&self, _host: &str, path: &str, _body: Json, _t: f64) -> (Json, u16) {
        self.calls.lock().unwrap().push(format!("POST {path}"));
        (
            Json::parse(r#"{"ok": false, "error": "fake"}"#).unwrap(),
            200,
        )
    }
    fn get(&self, _host: &str, path: &str, _p: &[(&str, &str)], _t: f64) -> (Json, u16) {
        self.calls.lock().unwrap().push(format!("GET {path}"));
        (
            Json::parse(r#"{"ok": false, "error": "fake"}"#).unwrap(),
            200,
        )
    }
    fn status(&self, _host: &str) -> Option<Json> {
        None
    }
    fn host_known(&self, _host: &str) -> bool {
        true
    }
    fn remote_actions(&self, _sid: &str) -> bool {
        false
    }
    fn backing_off(&self, _host: &str, _now: f64) -> bool {
        false
    }
    fn remote_ref(&self, _host: &str, _name: &str) -> (String, String) {
        (String::new(), String::new())
    }
    fn owner_of(&self, _project: &str) -> String {
        "default".into()
    }
    fn now(&self) -> f64 {
        1.7e9
    }
    fn clock(&self) -> f64 {
        0.0
    }
    fn sleep(&self, _secs: f64) {}
    fn log_event(&self, sid: &str, event: &str, _fields: Vec<(String, Json)>) {
        self.events
            .lock()
            .unwrap()
            .push((sid.to_string(), event.to_string()));
    }
    fn denied_log(&self) -> &DeniedLog {
        &self.denied
    }
}

pub struct W {
    pub tmp: tempfile::TempDir,
    pub core: Arc<WireCore>,
    pub settings: Arc<WireSettings>,
    pub ops: Arc<RemoteOps>,
    pub io: Arc<FakeIo>,
    pub runner: Arc<Runner>,
    pub host: WireTickHost,
    pub notified: Arc<Mutex<Vec<(String, RemoteQuestion)>>>,
}

impl W {
    pub fn root(&self) -> &Path {
        self.tmp.path()
    }
    pub fn state(&self) -> PathBuf {
        self.tmp.path().join("state")
    }
    pub fn bin(&self) -> PathBuf {
        self.tmp.path().join("bin")
    }
}

/// Durum dizinini, `bin/` (PATH) ve `home/`u kurar; `files` = `settings.json` içeriği ek anahtarları, `fixture` bir kez çağrılır.
pub fn world_with(extra_settings: Value, projects: Value, prepare: impl FnOnce(&Path, &Path)) -> W {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let (state, home, bin) = (root.join("state"), root.join("home"), root.join("bin"));
    for d in [&state, &home, &bin, &root.join("repo")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let mut s = json!({"steward": {"enabled": true, "lang": "en"},
                       "stewards": {"iso": {"enabled": false}, "rev": {"role": "reviewer"}}});
    for (k, v) in extra_settings.as_object().cloned().unwrap_or_default() {
        s[k] = v;
    }
    write_json(&state.join("settings.json"), &s);
    write_json(&state.join("steward/projects.json"), &projects);
    prepare(&state, &bin);
    let paths = Paths {
        claudeops_dir: state.to_string_lossy().into_owned(),
        home: home.to_string_lossy().into_owned(),
        repo_dir: root.join("repo").to_string_lossy().into_owned(),
    };
    let env = Env::fixed([
        ("PATH", bin.to_string_lossy().into_owned()),
        ("HOME", home.to_string_lossy().into_owned()),
        (
            "CLAUDEOPS_DIAG_LOG",
            root.join("diag.log").to_string_lossy().into_owned(),
        ),
    ]);
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(&state),
        Some(Backend::Files),
        "",
    ));
    let rt = Arc::new(SpawnRuntime::build(RuntimeParts::new(
        paths,
        env,
        "/usr/bin/python3",
        Arc::new(StateDocStore::new(docs.clone())),
    )));
    let core = Arc::new(
        WireCore::new(rt).with_base_env(vec![("PATH".into(), bin.to_string_lossy().into_owned())]),
    );
    let settings = Arc::new(WireSettings::new(core.clone()));
    let home_s = home.to_string_lossy().into_owned();
    let env = RealReviewEnv::new(
        settings.clone() as Arc<dyn ReviewSettings>,
        RealPaths::under(&home_s, &format!("{home_s}/.claude/claudeops/ucli_api_key")),
    );
    let store = Arc::new(ReviewStore::new(
        docs,
        ReviewPaths::at(state.join("steward")),
    ));
    let runner = Runner::new(Arc::new(env), store, "rev");
    let notified: Arc<Mutex<Vec<(String, RemoteQuestion)>>> = Arc::default();
    let n2 = notified.clone();
    let questions = StewardQuestions::new(&state).with_notifier(Box::new(move |sid, q| {
        n2.lock().unwrap().push((sid.to_string(), q.clone()));
    }));
    let io = Arc::new(FakeIo::default());
    let ops = Arc::new(RemoteOps::new(
        Arc::new(StewardOwnership::new(&state)),
        Arc::new(questions),
        io.clone(),
        runner.clone(),
    ));
    assert!(settings.bind_remote(&ops));
    let host = WireTickHost::new(core.clone(), ops.clone(), "default");
    W {
        tmp,
        core,
        settings,
        ops,
        io,
        runner,
        host,
        notified,
    }
}

pub fn fixture_projects() -> Value {
    json!({
        "far": {"phase": "planned", "host": "node_b"},
        "loc": {"phase": "planned"},
        "rem": {"phase": "planned", "host": "acme", "review_where": "remote"},
        "cpy": {"phase": "planned", "host": "acme", "review_where": "local", "local_path": "/nonexistent/clone"}
    })
}
