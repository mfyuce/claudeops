//! `ucli-proto` ile sapma bekçisi (TBD#529): ucli'nin sözleşme crate'i yazdığı dosyayı bu crate'in planlayıcıları
//! okur, bu crate'in yazdığı dosyayı `ucli-proto` okuyucuları okur. Biçim iki yerde AYRI yazılmadığı için kayma burada
//! kırılır. Python paritesi (`parity_read.rs`) ayrı kalır: bayt eşitliği orada, anlamsal uyum burada.
use cops_ep_ucli::post::{dispatch_post, Caller};
use cops_ep_ucli::real_env::RealUcliEnv;
use cops_ep_ucli::UcliEnv;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
use cops_providers::real::Env as ProcEnv;
use cops_providers::{pyjson::Py, HttpRequest, ModelIo, ModelSources, Paths, RunRequest};
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

struct NoIo;
impl ModelIo for NoIo {
    fn monotonic_secs(&self) -> f64 {
        0.0
    }
    fn wall_secs(&self) -> f64 {
        1_700_000_000.0
    }
    fn claude_models_doc(&self) -> Option<Value> {
        None
    }
    fn read_file(&self, _: &str, _: u64) -> Option<Vec<u8>> {
        None
    }
    fn run_stdout(&self, _: &RunRequest) -> Option<Vec<u8>> {
        None
    }
    fn http_get(&self, _: &HttpRequest) -> Option<Vec<u8>> {
        None
    }
}
struct OpenGate;
impl CostGate for OpenGate {
    fn check_and_reserve(&self, _: &str) -> Result<(), cops_providers::cost::CostRefusal> {
        Ok(())
    }
    fn release(&self, _: &str) {}
}
struct NoSearch;
impl SearchUrl for NoSearch {
    fn search_url(&self, _: &str, _: bool) -> Option<String> {
        None
    }
}

fn env(root: &Path) -> RealUcliEnv {
    let paths = Paths {
        claudeops_dir: root.join("state").to_string_lossy().into_owned(),
        home: root.join("home").to_string_lossy().into_owned(),
        repo_dir: root.to_string_lossy().into_owned(),
    };
    std::fs::create_dir_all(&paths.claudeops_dir).unwrap();
    std::fs::create_dir_all(&paths.home).unwrap();
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(&paths.claudeops_dir),
        Some(Backend::Files),
        "",
    ));
    let deps = RealDeps {
        docs: Arc::new(StateDocStore::new(docs.clone())),
        projects: Arc::new(HomeProjects::new(&paths.home)),
        cost: Arc::new(OpenGate),
        search: Arc::new(NoSearch),
        help: Arc::new(HelpCache::default()),
        panel_port: None,
    };
    let probe = RealProbe::new(paths.clone(), ProcEnv::fixed::<String, String>([]), deps)
        .with_cwd(root.to_string_lossy().into_owned());
    let models = Arc::new(ModelSources::new(Arc::new(NoIo)));
    RealUcliEnv::new(paths, Arc::new(probe), models, docs)
}

fn post(env: &RealUcliEnv, path: &str, body: Value) -> (u16, Value) {
    let py = Py::parse(&body.to_string()).unwrap();
    let who = Caller {
        uid: "t".into(),
        ip: "127.0.0.1".into(),
    };
    let r = dispatch_post(env, path, &py, &who).expect("route");
    (r.status, serde_json::to_value(&r.body).unwrap())
}

#[test]
fn ucli_proto_question_is_answered_and_read_back() {
    let tmp = tempfile::tempdir().unwrap();
    let env = env(tmp.path());
    let dir = Path::new(&env.ask_root()).join("sess1");
    std::fs::create_dir_all(&dir).unwrap();
    let id = ucli_proto::ask::first_question_id();
    ucli_proto::ask::publish_question(&dir, id, "H", "Hangisi?", &["a".into(), "b".into()])
        .unwrap();

    let (st, body) = post(&env, "/api/ucli/ask", json!({"name": "sess1"}));
    assert_eq!(st, 200);
    assert_eq!(body["question"]["question"], "Hangisi?");
    assert_eq!(body["question"]["options"], json!(["a", "b"]));

    let (st, _) = post(
        &env,
        "/api/ucli/ask",
        json!({"name": "sess1", "id": id, "text": "mavi"}),
    );
    assert_eq!(st, 200);
    assert_eq!(
        ucli_proto::ask::poll_answer(&dir, id),
        ucli_proto::ask::Polled::Answered("mavi".into())
    );
}

#[test]
fn checks_mode_file_formats_are_mutually_readable() {
    let tmp = tempfile::tempdir().unwrap();
    let env = env(tmp.path());
    let state = tmp.path().join("sd");
    // Sözleşme dosyası: ucli yazar, panel okur; panel biçimi (Python `json.dumps` aralıklı) ucli okur.
    std::fs::create_dir_all(&state).unwrap();
    let path = ucli_proto::checks::mode_file_path(&state, "s1");
    assert!(ucli_proto::checks::write_mode_file(
        &path,
        ucli_proto::checks::Level::Restricted,
        4,
        Some("repl")
    ));
    let raw = env.read_mode_file(path.to_str().unwrap()).unwrap();
    let doc: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(
        (doc["mode"].as_str(), doc["seq"].as_i64()),
        (Some("restricted"), Some(4))
    );
    let text = format!(
        "{{\"v\": {}, \"mode\": \"full\", \"seq\": 5, \"set_by\": \"u\", \"at\": \"x\"}}",
        ucli_proto::checks::MODE_FILE_VERSION
    );
    std::fs::write(&path, text).unwrap();
    assert_eq!(
        ucli_proto::checks::read_mode_file(&path),
        Some((ucli_proto::checks::Level::Full, 5))
    );
}

/// PROC-07: süreç tablosu okunamazsa "canlı oturum yok" sayılmaz; alt süreç koşmadan 500 (Python'da psutil istisnası).
#[test]
fn io_ask_is_refused_when_processes_cannot_be_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let mut scan = cops_procscan::Config::for_dirs(tmp.path(), tmp.path());
    scan.proc_root = tmp.path().join("yok");
    let env = env(tmp.path()).with_scan(scan);
    assert!(env.live_session_exists("ucli", "s").is_err());
    let cwd = tmp.path().to_str().unwrap();
    let body = json!({"provider": "ucli", "cwd": cwd, "prompt": "x", "session": "s"});
    assert_eq!(post(&env, "/api/io/ask", body).0, 500);
}
