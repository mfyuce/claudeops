//! A2 `start` paritesi (V10-V16): her vektör aynı dosyalarla GERÇEK `web_agents.handle_post("/api/agents/start")`
//! (kehanet `probe_start.py`; yalnız saat/ağ/ops/`emit_child`/`read_cmdline` sahte) ve Rust planlayıcıyı koşar. Yanıt kodu +
//! gövde, `ops`+`emit_child` çağrı günlüğü (+ web.py'nin başarıda `notify`si) ve `ucli_agents.json` BAYT BAYT eşit olmalı.
//! Gerçek oturum/spawn/tmux/canlı dizin YOK.
use cops_ep_agents::real_env::RealAgentsEnv;
use cops_ep_agents::{
    dispatch_post, AgentOps, Caller, Ctx, ParentSession, StartFail, StartOps, StopErr,
};
use cops_providers::pyjson::Py;
use cops_providers::real::agents::Sources;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
use cops_providers::real::Env as ProcEnv;
use cops_providers::Paths;
use cops_state::{Backend, StateDir, StateDocs, TestEnv};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

const PROBE: &str = include_str!("probe_start.py");
const NOW: f64 = 1000.0;

fn fixed_now() -> f64 {
    NOW
}

struct Env {
    _tmp: TestEnv,
    root: PathBuf,
    state: PathBuf,
}

impl Env {
    fn new() -> Env {
        let tmp = TestEnv::new().unwrap();
        let root = tmp.root().to_path_buf();
        let state = tmp.dir().root().to_path_buf();
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("work")).unwrap();
        Env {
            _tmp: tmp,
            root,
            state,
        }
    }
    fn paths(&self) -> Paths {
        Paths {
            claudeops_dir: self.state.to_string_lossy().into_owned(),
            home: self.root.join("home").to_string_lossy().into_owned(),
            repo_dir: self.root.to_string_lossy().into_owned(),
        }
    }
    fn fill(&self, text: &str) -> String {
        text.replace("@ROOT@", &self.root.to_string_lossy())
            .replace("@STATE@", &self.state.to_string_lossy())
    }
    fn ledger(&self) -> PathBuf {
        self.state.join("ucli_agents.json")
    }
    fn materialize(&self, spec: &Value) {
        let write = |path: &Path, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        if let Some(s) = spec.get("settings") {
            write(&self.state.join("settings.json"), &s.to_string());
        }
        if let Some(r) = spec.get("registry") {
            write(&self.ledger(), &r.to_string());
        }
        if let Some(files) = spec.get("files").and_then(Value::as_object) {
            for (rel, content) in files {
                let text = match content {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                write(Path::new(rel), &text);
            }
        }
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

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Sahte `ops` + `emit_child` + `sessions`: çağrı günlüğü Python probe ile aynı biçimde.
struct FakeOps {
    calls: RefCell<Vec<Value>>,
    spec: Value,
}

fn result_of(v: &Value) -> Result<(), String> {
    let truthy = |x: Option<&Value>| match x {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(_) => true,
    };
    if truthy(v.get("ok")) {
        return Ok(());
    }
    let e = match v.get("error") {
        Some(x) if truthy(Some(x)) => Py::parse(&x.to_string()).unwrap().py_str(),
        _ => String::new(),
    };
    Err(e)
}

impl FakeOps {
    fn log(&self, v: Value) {
        self.calls.borrow_mut().push(v);
    }
    fn raises(&self, key: &str) -> Option<String> {
        self.spec
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
    }
    fn res(&self, key: &str) -> Value {
        self.spec.get(key).cloned().unwrap_or(json!({"ok": true}))
    }
}

impl AgentOps for FakeOps {
    fn send(&self, name: &str, text: &str) -> Result<(), String> {
        self.log(json!(["send", name, text]));
        result_of(&self.res("send_result"))
    }
    fn stop(&self, name: &str) -> Result<(), StopErr> {
        self.log(json!(["stop", name]));
        if self.spec.get("stop_raises").is_some() {
            return Err(StopErr::Failed("RuntimeError".into()));
        }
        result_of(&self.res("stop_result")).map_err(StopErr::Failed)
    }
    fn notify_status_changed(&self) {
        self.log(json!(["notify"]));
    }
    fn as_start(&self) -> Option<&dyn StartOps> {
        Some(self)
    }
}

impl StartOps for FakeOps {
    fn parent_session(&self, name: &str) -> Option<ParentSession> {
        let s = self.spec.get("sessions")?.get(name)?;
        Some(ParentSession {
            cli: s.get("cli").and_then(Value::as_str).unwrap_or("").into(),
            permission_mode: s
                .get("permission_mode")
                .and_then(Value::as_str)
                .map(String::from),
            cwd: s.get("cwd").and_then(Value::as_str).unwrap_or("").into(),
            pid: s.get("pid").and_then(Value::as_u64).map(|p| p as u32),
        })
    }
    fn read_cmdline(&self, _: Option<u32>) -> Vec<String> {
        strings(self.spec.get("argv"))
    }
    fn name_taken(&self, name: &str) -> bool {
        self.log(json!(["name_taken", name]));
        strings(self.spec.get("taken")).iter().any(|n| n == name)
    }
    fn emit_child(&self, parent: &str, name: &str) -> Result<(), String> {
        self.log(json!(["emit_child", "", parent, name]));
        self.raises("emit_raises").map_or(Ok(()), Err)
    }
    fn register(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        pm: &str,
        effort: &str,
    ) -> Result<(), String> {
        self.log(json!(["register", name, cwd, model, pm, effort]));
        self.raises("register_raises").map_or(Ok(()), Err)
    }
    fn forget(&self, name: &str) -> Result<(), String> {
        self.log(json!(["forget", name]));
        if self.spec.get("forget_raises").is_some() {
            return Err("RuntimeError".into());
        }
        Ok(())
    }
    fn start(
        &self,
        name: &str,
        _cwd: &str,
        model: &str,
        pm: &str,
        effort: &str,
        cli_opts: &[(String, Py)],
    ) -> Result<(), StartFail> {
        let opts: serde_json::Map<String, Value> = cli_opts
            .iter()
            .map(|(k, v)| (k.clone(), v.to_value()))
            .collect();
        self.log(json!([
            "start",
            name,
            model,
            pm,
            effort,
            Value::Object(opts)
        ]));
        if let Some(class) = self.raises("start_raises") {
            return Err(StartFail::Raised(class));
        }
        result_of(&self.res("start_result")).map_err(StartFail::Error)
    }
}

fn rust_env(e: &Env, spec: &Value) -> RealAgentsEnv {
    let paths = e.paths();
    let docs = StateDocs::isolated(StateDir::at(&paths.claudeops_dir), Some(Backend::Files), "");
    let deps = RealDeps {
        docs: Arc::new(StateDocStore::new(Arc::new(docs))),
        projects: Arc::new(HomeProjects::new(&paths.home)),
        cost: Arc::new(OpenGate),
        search: Arc::new(NoSearch),
        help: Arc::new(HelpCache::default()),
        panel_port: None,
    };
    let probe = RealProbe::new(paths.clone(), ProcEnv::fixed::<String, String>([]), deps)
        .with_cwd(e.root.to_string_lossy().into_owned());
    let running: HashSet<String> = if spec.get("sessions_error").is_some() {
        HashSet::new()
    } else {
        spec.get("sessions")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    };
    let live = strings(spec.get("live_models"));
    RealAgentsEnv::new(paths, Arc::new(probe), Box::new(move || running.clone()))
        .with_clock(fixed_now)
        .with_live_models(move |_| live.clone())
        .with_sources(Sources {
            now: fixed_now,
            ..Sources::default()
        })
}

fn caller_of(spec: &Value) -> Caller {
    match spec.get("caller").and_then(Value::as_array) {
        Some(c) if c[0] == "agent" => Caller::Agent(c[1].as_str().unwrap().to_string()),
        _ => Caller::Human,
    }
}

/// `(durum, gövde, çağrılar, defter)` ya da `Err` (yakalanmayan istisna).
type Outcome = Result<(u16, String, Value, Option<String>), String>;

/// Çağrı günlüğündeki geçici kök dizin `@ROOT@` olur (iki taraf ayrı geçici dizinde koşar).
fn norm_calls(calls: Value, e: &Env) -> Value {
    let text = calls
        .to_string()
        .replace(e.root.to_str().unwrap(), "@ROOT@");
    serde_json::from_str(&text).unwrap()
}

fn rust_side(spec_text: &str) -> Outcome {
    let e = Env::new();
    let spec: Value = serde_json::from_str(&e.fill(spec_text)).unwrap();
    e.materialize(&spec);
    let env = rust_env(&e, &spec);
    let ops = FakeOps {
        calls: RefCell::new(vec![]),
        spec: spec.clone(),
    };
    let body = Py::parse(&spec["body"].to_string()).unwrap();
    let reply = dispatch_post(
        &Ctx { env: &env },
        &ops,
        "/api/agents/start",
        &body,
        Some(caller_of(&spec)),
    );
    if reply.status == 500 {
        return Err("raised".into());
    }
    Ok((
        reply.status,
        String::from_utf8(reply.body_bytes()).unwrap(),
        norm_calls(Value::Array(ops.calls.into_inner()), &e),
        std::fs::read_to_string(e.ledger())
            .ok()
            .map(|l| l.replace(e.root.to_str().unwrap(), "@ROOT@")),
    ))
}

fn oracle(spec_text: &str) -> Outcome {
    let e = Env::new();
    let mut spec: Value = serde_json::from_str(&e.fill(spec_text)).unwrap();
    spec["ledger_path"] = json!(e.ledger().to_string_lossy());
    e.materialize(&spec);
    let py = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let mut child = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE}"),
        ])
        .arg(py)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("HOME", e.root.join("home"))
        .env("CLAUDEOPS_DIR", &e.state)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("PYTHONUSERBASE", userbase)
        .env("CLAUDEOPS_STORE_BACKEND", "files")
        .current_dir(&e.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("python3");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python hata:\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out: Value = serde_json::from_slice(o.stdout.trim_ascii_end()).unwrap();
    if out.get("raised").is_some() {
        return Err("raised".into());
    }
    Ok((
        out["s"].as_u64().unwrap() as u16,
        out["b"].as_str().unwrap().to_string(),
        norm_calls(out["calls"].clone(), &e),
        out["ledger"]
            .as_str()
            .map(|l| l.replace(e.root.to_str().unwrap(), "@ROOT@")),
    ))
}

// -- vektörler ----------------------------------------------------------------------------------------------------

fn child(parent: &str, status: &str, extra: Value) -> Value {
    let mut c = json!({"parent": parent, "status": status, "created": 900.0, "cwd": "@ROOT@/work", "model": "m"});
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

fn registry() -> Value {
    json!({
        "parents": {"p": {"seq": 2, "issued": 1.0}, "q": {"seq": 1}},
        "children": {
            "p_aj1": child("p", "running", json!({})),
            "p_aj2": child("p", "stopped", json!({"stopped_at": 950.0, "reason": "stopped_by_request"})),
            "q_aj1": child("q", "running", json!({})),
        }
    })
}

fn settings() -> Value {
    json!({
        "ucli_services": [
            {"id": "anth", "env": "ANTH_KEY", "endpoint": "https://x.test/v1", "wire": "anthropic-messages",
             "models": ["a1", "a2", "nomed", "ü-m"],
             "efforts": {"a1": ["low", "high", "max", "bogus"], "nomed": ["low", "high"], "a2": []}},
            {"id": "nokey", "env": "NOKEY_KEY", "endpoint": "https://y.test", "models": ["z"]},
        ],
        "byok": {"ucli": {"ANTH_KEY": "k"}},
    })
}

fn sessions() -> Value {
    json!({
        "p": {"cli": "ucli", "permission_mode": "allow-edit", "cwd": "@ROOT@/work", "pid": 4242},
        "p_aj1": {"cli": "ucli", "cwd": "@ROOT@/work"},
        "q_aj1": {"cli": "ucli", "cwd": "@ROOT@/work"},
        "q": {"cli": "ucli", "permission_mode": "read-only", "cwd": "@ROOT@/other", "pid": 4243},
    })
}

struct V {
    tag: String,
    spec: Value,
}

fn start(tag: &str, body: Value) -> V {
    V {
        tag: tag.into(),
        spec: json!({
            "registry": registry(), "sessions": sessions(), "now": NOW, "settings": settings(),
            "live_models": ["m1"], "body": body, "caller": ["human", ""], "files": {},
        }),
    }
}

/// Başarılı çekirdek gövde (insan çağıran, üst `p`).
fn ok_body() -> Value {
    json!({"model": "a2", "effort": "medium", "task": "ilk iş", "mode": "read", "parent": "p"})
}

impl V {
    fn set(mut self, key: &str, v: Value) -> V {
        self.spec[key] = v;
        self
    }
    fn body(mut self, key: &str, v: Value) -> V {
        self.spec["body"][key] = v;
        self
    }
    fn sess(mut self, name: &str, v: Value) -> V {
        self.spec["sessions"][name] = v;
        self
    }
    fn rec(mut self, name: &str, c: Value) -> V {
        self.spec["registry"]["children"][name] = c;
        self
    }
    fn agent(self, parent: &str) -> V {
        self.set("caller", json!(["agent", parent]))
    }
    fn conf(mut self, key: &str, v: Value) -> V {
        self.spec["settings"][key] = v;
        self
    }
}

fn vectors() -> Vec<V> {
    let mut v: Vec<V> = Vec::new();
    let ok = ok_body;
    // üst `--ask-edit` edit çocuğuna geçer (genel ayar kapalı)
    v.push(
        start("v12-ust-ask-edit", ok())
            .body("mode", json!("edit"))
            .set(
                "cmdline",
                json!(["ucli", "code", "--allow-edit", "--ask-edit"]),
            ),
    );
    // V1: kapalı ayar (kapı doğrulamadan ÖNCE)
    v.push(start("v1-kapali", ok()).conf("ucli_agents", json!("off")));
    v.push(start("v1-kapali-bos-govde", json!({})).conf("ucli_agents", json!("off")));
    // V10: doğrulama sırası (her kırmızı çıkış ayrı vektör)
    for (i, m) in [
        json!(null),
        json!(""),
        json!("   "),
        json!(0),
        json!(false),
        json!([]),
        json!({}),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v10-model-bos-{i}"), ok()).body("model", m));
    }
    v.push(start("v10-model-yok", json!({"mode": "read", "task": "x"})));
    v.push(start("v10-gövde-bos", json!({})));
    for (i, m) in [
        json!(null),
        json!(""),
        json!("rw"),
        json!("write"),
        json!("read-only"),
        json!(1),
        json!(["read"]),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v10-mode-gecersiz-{i}"), ok()).body("mode", m));
    }
    v.push(start(
        "v10-mode-eksik",
        json!({"model": "a2", "task": "x", "parent": "p"}),
    ));
    for (i, m) in [
        json!("READ"),
        json!(" Edit "),
        json!("EDIT\n"),
        json!("\tread"),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v10-mode-kucultulur-{i}"), ok()).body("mode", m));
    }
    for (i, t) in [
        json!(null),
        json!(""),
        json!("   "),
        json!("\n\r\n\t"),
        json!(0),
        json!(false),
        json!([]),
        json!("\u{1}\u{2}"),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v10-task-bos-{i}"), ok()).body("task", t));
    }
    v.push(start(
        "v10-task-eksik",
        json!({"model": "a2", "mode": "read", "parent": "p"}),
    ));
    v.push(start("v10-bilinmeyen-model", ok()).body("model", json!("yok-model")));
    v.push(start("v10-bilinmeyen-model-unicode", ok()).body("model", json!("ğüş'\"")));
    v.push(start("v10-anahtarsiz-hizmet-modeli", ok()).body("model", json!("z")));
    v.push(start("v10-model-kirpilir", ok()).body("model", json!("  a2\n")));
    v.push(start("v10-model-sayi-metne", ok()).body("model", json!(5)));
    v.push(start("v10-evren-modeli", ok()).body("model", json!("m1")));
    v.push(start("v10-unicode-model", ok()).body("model", json!("ü-m")));
    // sıra: model > mode > task > bilinmeyen model > parent
    v.push(start("v10-sira-model-mode", json!({"mode": "x"})));
    v.push(start(
        "v10-sira-mode-task",
        json!({"model": "a2", "mode": "x"}),
    ));
    v.push(start(
        "v10-sira-task-model",
        json!({"model": "yok", "mode": "read"}),
    ));
    v.push(start(
        "v10-sira-bilinmeyen-parent",
        json!({"model": "yok", "mode": "read", "task": "x"}),
    ));
    v.push(start(
        "v10-sira-effort-parent",
        json!({"model": "a1", "mode": "read", "task": "x", "effort": "max"}),
    ));
    // V11: effort
    for (i, e) in [
        json!("low"),
        json!("high"),
        json!("HIGH"),
        json!(" Low "),
        json!("max"),
        json!("bogus"),
        json!("ultra"),
        json!("xhigh"),
        json!(""),
        json!(null),
        json!(5),
        json!(true),
        json!(["x"]),
        json!({"a": 1}),
        json!("o'brien"),
        json!("çok-çok-uzun-effort-değeri-yirmiden-fazla"),
        json!("a\"b'c"),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(
            start(&format!("v11-a1-effort-{i}"), ok())
                .body("model", json!("a1"))
                .body("effort", e),
        );
    }
    // `medium` desteklenmeyen modelde: boş -> "", desteklenmeyen istek -> uyarı "the panel default"
    for (i, e) in [
        json!(""),
        json!(null),
        json!("medium"),
        json!("low"),
        json!("zzz"),
        json!("high"),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(
            start(&format!("v11-nomed-effort-{i}"), ok())
                .body("model", json!("nomed"))
                .body("effort", e),
        );
    }
    v.push(start(
        "v11-effort-yok-govde",
        json!({"model": "a2", "mode": "read", "task": "x", "parent": "p"}),
    ));
    v.push(
        start("v11-evren-varsayilan", ok())
            .body("model", json!("m1"))
            .body("effort", json!("high")),
    );
    v.push(
        start("v11-evren-desteklenmeyen", ok())
            .body("model", json!("m1"))
            .body("effort", json!("max")),
    );
    // V12: üst çözümü
    for (i, p) in [json!(null), json!(""), json!("   "), json!(0), json!(false)]
        .into_iter()
        .enumerate()
    {
        v.push(start(&format!("v12-panel-parent-yok-{i}"), ok()).body("parent", p));
    }
    v.push(start(
        "v12-panel-parent-alan-yok",
        json!({"model": "a2", "mode": "read", "task": "x"}),
    ));
    v.push(start("v12-parent-kirpilir", ok()).body("parent", json!("  p\n")));
    v.push(start("v12-parent-sayi", ok()).body("parent", json!(5)));
    v.push(start("v12-cocuk-adi-ust-insan", ok()).body("parent", json!("p_aj1")));
    v.push(start("v12-cocuk-adi-ust-ajan", ok()).agent("p_aj1"));
    v.push(start("v12-cocuk-adi-ust-ajan-calismiyor", ok()).agent("p_aj7"));
    v.push(start("v12-ust-calismiyor", ok()).body("parent", json!("yok")));
    v.push(start("v12-ust-oturum-yok", ok()).set("sessions", json!({})));
    v.push(start("v12-kesif-hatasi", ok()).set("sessions_error", json!(true)));
    v.push(start("v12-ust-cli-claude", ok()).sess(
        "p",
        json!({"cli": "claude", "permission_mode": "allow-edit", "cwd": "@ROOT@/work", "pid": 1}),
    ));
    v.push(start("v12-ust-cli-yok", ok()).sess(
        "p",
        json!({"permission_mode": "allow-edit", "cwd": "@ROOT@/work"}),
    ));
    v.push(
        start("v12-ust-cli-buyuk-harf", ok())
            .sess("p", json!({"cli": "UCLI", "cwd": "@ROOT@/work"})),
    );
    v.push(start("v12-edit-ust-allow-edit", ok()).body("mode", json!("edit")));
    v.push(
        start("v12-edit-ust-read-only", ok())
            .body("mode", json!("edit"))
            .body("parent", json!("q")),
    );
    v.push(
        start("v12-edit-ust-izin-yok", ok())
            .body("mode", json!("edit"))
            .sess("p", json!({"cli": "ucli", "cwd": "@ROOT@/work"})),
    );
    v.push(
        start("v12-edit-ust-izin-baska", ok())
            .body("mode", json!("edit"))
            .sess(
                "p",
                json!({"cli": "ucli", "permission_mode": "auto", "cwd": "@ROOT@/work"}),
            ),
    );
    v.push(start("v12-read-ust-read-only", ok()).body("parent", json!("q")));
    v.push(start("v12-cwd-bos", ok()).sess(
        "p",
        json!({"cli": "ucli", "permission_mode": "allow-edit", "cwd": ""}),
    ));
    v.push(
        start("v12-cwd-eksik", ok())
            .sess("p", json!({"cli": "ucli", "permission_mode": "allow-edit"})),
    );
    v.push(
        start("v12-cwd-bosluk-korunur", ok())
            .sess("p", json!({"cli": "ucli", "cwd": "  @ROOT@/work "})),
    );
    v.push(
        start("v12-ajan-kendi-ust", ok())
            .agent("p")
            .body("parent", json!("q")),
    );
    v.push(
        start(
            "v12-ajan-ust-gövdede-yok-sayilir",
            json!({"model": "a2", "mode": "read", "task": "x"}),
        )
        .agent("p"),
    );
    v.push(start("v12-ajan-ust-calismiyor", ok()).agent("yok"));
    v.push(
        start("v12-edit-sirasi-cwd-once-izin", ok())
            .body("mode", json!("edit"))
            .sess(
                "p",
                json!({"cli": "ucli", "permission_mode": "read-only", "cwd": ""}),
            ),
    );
    // V13: sınır, ad atlama, seq, prune
    v.push(
        start("v13-iki-canli-ucuncu-429", ok())
            .rec("p_aj2", child("p", "running", json!({})))
            .sess("p_aj2", json!({"cli": "ucli"})),
    );
    v.push(
        start("v13-starting-taze-canli-sayilir", ok())
            .rec("p_aj2", child("p", "starting", json!({"created": 950.0}))),
    );
    v.push(
        start("v13-starting-bayat-canli-degil", ok())
            .rec("p_aj2", child("p", "starting", json!({"created": 100.0}))),
    );
    v.push(
        start("v13-calismayan-running-canli-degil", ok())
            .rec("p_aj2", child("p", "running", json!({}))),
    );
    v.push(start("v13-ad-atlama-taken", ok()).set("taken", json!(["p_aj3"])));
    v.push(
        start("v13-ad-atlama-taken-ardisik", ok()).set("taken", json!(["p_aj3", "p_aj4", "p_aj5"])),
    );
    v.push(
        start("v13-ad-atlama-defterde-var", ok())
            .rec("p_aj3", child("p", "stopped", json!({"stopped_at": 800.0}))),
    );
    v.push(
        start("v13-seq-yok-yeni-ust", ok().clone())
            .sess("z", json!({"cli": "ucli", "cwd": "@ROOT@/work"}))
            .body("parent", json!("z")),
    );
    v.push(start("v13-seq-kalici-silinen-adi-tekrarlamaz", ok()).set(
        "registry",
        json!({"parents": {"p": {"seq": 7}}, "children": {}}),
    ));
    v.push(start("v13-seq-bozuk-metin", ok()).set(
        "registry",
        json!({"parents": {"p": {"seq": "4"}}, "children": {}}),
    ));
    v.push(start("v13-seq-bozuk-liste-500", ok()).set(
        "registry",
        json!({"parents": {"p": {"seq": [1]}}, "children": {}}),
    ));
    v.push(start("v13-seq-null", ok()).set(
        "registry",
        json!({"parents": {"p": {"seq": null}}, "children": {}}),
    ));
    v.push(
        start("v13-ust-kaydi-nesne-degil-500", ok())
            .set("registry", json!({"parents": {"p": "x"}, "children": {}})),
    );
    v.push(start("v13-defter-yok", ok()).set("registry", json!(null)));
    v.push(start("v13-bozuk-cocuk-kaydi-yok-sayilir", ok()).rec("p_aj2", json!("bozuk")));
    v.push(
        start("v13-baskasinin-canlilari-sayilmaz", ok())
            .rec("q_aj2", child("q", "running", json!({})))
            .sess("q_aj2", json!({})),
    );
    let mut many = registry();
    for i in 3..=60 {
        many["children"][format!("p_aj{i}")] = child(
            "p",
            "stopped",
            json!({"created": 100.0 + f64::from(i), "stopped_at": 200.0}),
        );
    }
    many["parents"]["p"]["seq"] = json!(60);
    v.push(start("v13-prune-50-durmus", ok()).set("registry", many));
    // V14: başarı çağrı günlüğü
    v.push(start("v14-basari-insan", ok()));
    v.push(start("v14-basari-ajan", ok()).agent("p"));
    v.push(start("v14-basari-edit", ok()).body("mode", json!("edit")));
    v.push(start("v14-basari-gorev-katlanir", ok()).body("task", json!("a\r\nb\n\n  c\t d /x")));
    v.push(start("v14-basari-gorev-slash", ok()).body("task", json!("/komut")));
    v.push(start("v14-basari-gorev-uzun", ok()).body("task", json!("ü".repeat(20010))));
    v.push(start("v14-basari-evren", ok()).body("model", json!("m1")));
    v.push(start("v14-basari-unicode-model", ok()).body("model", json!("ü-m")));
    v.push(start(
        "v14-basari-effort-bos-gövdede",
        json!({"model": "a1", "mode": "read", "task": "t", "parent": "p"}),
    ));
    v.push(start("v14-basari-effort-uyari", ok()).body("effort", json!("zzz")));
    v.push(start("v14-basari-defter-bos", ok()).set("registry", json!({})));
    // V15: başarısızlık
    for (i, r) in [
        json!({"ok": false, "error": "boom"}),
        json!({"ok": false}),
        json!({"ok": false, "error": ""}),
        json!({"ok": false, "error": 5}),
        json!({"ok": false, "error": null}),
        json!({"error": "x"}),
        json!({"ok": 0, "error": "y"}),
        json!({"ok": false, "error": "ü hata \"q\""}),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v15-start-sonucu-{i}"), ok()).set("start_result", r));
    }
    for (i, c) in ["ValueError", "OSError", "KeyError", "TimeoutError"]
        .into_iter()
        .enumerate()
    {
        v.push(start(&format!("v15-start-firlatir-{i}"), ok()).set("start_raises", json!(c)));
        v.push(start(&format!("v15-emit-child-firlatir-{i}"), ok()).set("emit_raises", json!(c)));
        v.push(start(&format!("v15-register-firlatir-{i}"), ok()).set("register_raises", json!(c)));
    }
    v.push(
        start("v15-forget-firlatir-yutulur", ok())
            .set("start_result", json!({"ok": false, "error": "e"}))
            .set("forget_raises", json!(true)),
    );
    v.push(
        start("v15-ajan-cagiran-basarisiz", ok())
            .agent("p")
            .set("start_result", json!({"ok": false, "error": "e"})),
    );
    for (i, r) in [
        json!({"ok": false}),
        json!({"ok": false, "error": "term_mask_blocked"}),
        json!({"ok": 0}),
        json!({"error": "x"}),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v15-gorev-gitmedi-{i}"), ok()).set("send_result", r));
    }
    v.push(
        start("v15-gorev-gitmedi-stop-hata-yutulur", ok())
            .set("send_result", json!({"ok": false}))
            .set("stop_result", json!({"ok": false, "error": "x"})),
    );
    v.push(
        start("v15-gorev-gitmedi-stop-firlatir", ok())
            .set("send_result", json!({"ok": false}))
            .set("stop_raises", json!(true)),
    );
    v.push(
        start("v15-gorev-gitmedi-ajan", ok())
            .agent("p")
            .set("send_result", json!({"ok": false})),
    );
    // V16: cli_opts birleşimi
    for (i, a) in [
        json!("on"),
        json!("1"),
        json!("true"),
        json!(" YES "),
        json!("True"),
        json!(true),
        json!(1),
        json!("off"),
        json!("0"),
        json!(""),
        json!(null),
        json!(false),
        json!(1.0),
        json!("evet"),
        json!(["on"]),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v16-ask-{i}"), ok()).conf("ucli_agents_ask", a.clone()));
        v.push(
            start(&format!("v16-ask-edit-modunda-{i}"), ok())
                .body("mode", json!("edit"))
                .conf("ucli_agents_ask", a.clone()),
        );
        v.push(
            start(&format!("v16-ask-edit-ayari-read-modda-{i}"), ok())
                .conf("ucli_agents_ask_edit", a.clone()),
        );
        v.push(
            start(&format!("v16-ask-edit-ayari-edit-modda-{i}"), ok())
                .body("mode", json!("edit"))
                .conf("ucli_agents_ask_edit", a),
        );
    }
    for (i, c) in [
        json!(0),
        json!("0"),
        json!(0.0),
        json!(5),
        json!("3,5"),
        json!(" 4.25 "),
        json!("abc"),
        json!("-1"),
        json!(-2),
        json!("inf"),
        json!("nan"),
        json!("1e2"),
        json!(1000),
        json!(100),
        json!("100.5"),
        json!(""),
        json!(null),
        json!(true),
        json!(false),
        json!(["2"]),
        json!("1_0"),
        json!("0.0001"),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v16-cap-{i}"), ok()).conf("ucli_agents_max_cost_usd", c));
    }
    v.push(start("v16-cap-ayar-yok-varsayilan", ok()));
    // parent_caps: üst argv'sinden
    for (i, argv) in [
        json!([]),
        json!(["ucli", "chat"]),
        json!(["--search-url", "http://s"]),
        json!(["--search-url=http://s"]),
        json!(["--allow-fetch"]),
        json!([
            "--allow-fetch",
            "--allow-fetch-domain",
            "a.test",
            "--allow-fetch-domain=b.test"
        ]),
        json!(["--allow-fetch-domain", "a.test"]),
        json!(["--allow-fetch", "--allow-fetch-domain"]),
        json!(["--allow-fetch", "--allow-fetch-domain="]),
        json!(["--allow-script"]),
        json!(["--allow-script=full"]),
        json!(["--allow-script=read"]),
        json!(["--allow-script="]),
        json!(["--allow-script=ozel"]),
        json!(["--allow-script", "full"]),
        json!(["--allow-script=full", "--allow-script=read"]),
        json!([
            "--search-url",
            "--allow-fetch",
            "--allow-fetch-domain",
            "d.test",
            "--allow-script=full",
            "x"
        ]),
        json!(["--search-flavor", "x", "--search-token-env", "T"]),
        json!(["ü", "--allow-fetch-domain", "ü.test", "--allow-fetch"]),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(start(&format!("v16-parent-caps-{i}"), ok()).set("argv", argv));
    }
    v.push(
        start("v16-parent-caps-pid-yok", ok())
            .sess("p", json!({"cli": "ucli", "cwd": "@ROOT@/work"}))
            .set("argv", json!(["--search-url", "x"])),
    );
    v
}

#[test]
fn start_parity_vectors() {
    let mut failures: Vec<String> = Vec::new();
    let all = vectors();
    for v in &all {
        let spec = v.spec.to_string();
        let (py, rs) = (oracle(&spec), rust_side(&spec));
        if py != rs {
            failures.push(format!("{}\n  python: {py:?}\n  rust:   {rs:?}", v.tag));
        }
    }
    eprintln!("start parite vektörü: {}", all.len());
    assert!(
        failures.is_empty(),
        "{} / {} vektör farklı:\n{}",
        failures.len(),
        all.len(),
        failures.join("\n")
    );
}

/// Vektör kümesi her çıkışı (200/400/403/409/429/502/yakalanmayan istisna), uyarı gövdesini ve görev-gitmedi yolunu
/// GERÇEKTEN içeriyor (kümenin boş geçmediğinin kanıtı; yalnız Rust tarafı, hızlı).
#[test]
fn vectors_cover_every_exit() {
    let mut seen: std::collections::BTreeSet<String> = Default::default();
    let all = vectors();
    for v in &all {
        match rust_side(&v.spec.to_string()) {
            Ok((s, b, calls, _)) => {
                seen.insert(s.to_string());
                if b.contains("effort_ignored") {
                    seen.insert("notice".into());
                }
                if b.contains("task could not be delivered") {
                    seen.insert("task_not_delivered".into());
                }
                if b.contains("start failed: ") {
                    seen.insert("start_failed_class".into());
                }
                if calls.to_string().contains("\"forget\"") {
                    seen.insert("forget".into());
                }
            }
            Err(_) => {
                seen.insert("raised".into());
            }
        }
    }
    for want in [
        "200",
        "400",
        "403",
        "409",
        "429",
        "502",
        "raised",
        "notice",
        "task_not_delivered",
        "start_failed_class",
        "forget",
    ] {
        assert!(
            seen.contains(want),
            "vektör kümesinde yok: {want} (görülen: {seen:?})"
        );
    }
    assert!(all.len() > 250, "{} vektör", all.len());
}
