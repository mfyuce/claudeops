//! A1 yazan uç paritesi (V8/V9 + V1/V4 POST biçimleri): her vektör aynı dosyalarla GERÇEK `web_agents.handle_post`
//! (kehanet `probe_post.py`; yalnız saat/ops sahte) ve Rust planlayıcıyı koşar. Yanıt kodu + gövde, `ops` çağrı günlüğü
//! (+ web.py'nin başarıda `notify`si) ve `ucli_agents.json` BAYT BAYT eşit olmalı. Gerçek oturum/tmux/canlı dizin YOK.
use cops_ep_agents::real_env::RealAgentsEnv;
use cops_ep_agents::{dispatch_post, AgentOps, Caller, Ctx, StopErr};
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

const PROBE: &str = include_str!("probe_post.py");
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

/// Sahte `ops`: çağrı günlüğü Python probe ile aynı biçimde. `{"ok":..,"error":..}` sonucu `res.get("ok")` /
/// `str(res.get("error") or "...")` kuralıyla kodlanır.
struct FakeOps {
    calls: RefCell<Vec<Value>>,
    send_result: Value,
    stop_result: Value,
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

impl AgentOps for FakeOps {
    fn send(&self, name: &str, text: &str) -> Result<(), String> {
        self.calls.borrow_mut().push(json!(["send", name, text]));
        result_of(&self.send_result)
    }
    fn stop(&self, name: &str) -> Result<(), StopErr> {
        self.calls.borrow_mut().push(json!(["stop", name]));
        result_of(&self.stop_result).map_err(|e| {
            if e == "not_running" {
                StopErr::NotRunning
            } else {
                StopErr::Failed(e)
            }
        })
    }
    fn notify_status_changed(&self) {
        self.calls.borrow_mut().push(json!(["notify"]));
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
        strings(spec.get("running")).into_iter().collect()
    };
    let after: Option<HashSet<String>> = spec
        .get("running_after")
        .map(|v| strings(Some(v)).into_iter().collect());
    let scans = std::sync::atomic::AtomicUsize::new(0);
    let sessions = move || {
        let n = scans.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        after.clone().filter(|_| n > 0).unwrap_or_else(|| running.clone())
    };
    RealAgentsEnv::new(paths, Arc::new(probe), Box::new(sessions))
        .with_clock(fixed_now)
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

fn rust_side(spec_text: &str) -> Outcome {
    let e = Env::new();
    let spec: Value = serde_json::from_str(&e.fill(spec_text)).unwrap();
    e.materialize(&spec);
    let env = rust_env(&e, &spec);
    let ops = FakeOps {
        calls: RefCell::new(vec![]),
        send_result: spec
            .get("send_result")
            .cloned()
            .unwrap_or(json!({"ok": true})),
        stop_result: spec
            .get("stop_result")
            .cloned()
            .unwrap_or(json!({"ok": true})),
    };
    let body = Py::parse(&spec["body"].to_string()).unwrap();
    let reply = dispatch_post(
        &Ctx { env: &env },
        &ops,
        spec["path"].as_str().unwrap(),
        &body,
        Some(caller_of(&spec)),
    );
    if reply.status == 500 {
        return Err("raised".into());
    }
    Ok((
        reply.status,
        String::from_utf8(reply.body_bytes()).unwrap(),
        Value::Array(ops.calls.into_inner()),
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
        out["calls"].clone(),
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

struct V {
    tag: String,
    spec: Value,
}

fn base(tag: &str, path: &str, body: Value) -> V {
    V {
        tag: tag.into(),
        spec: json!({
            "registry": registry(), "running": ["p", "p_aj1", "q_aj1"], "now": NOW,
            "path": path, "body": body, "caller": ["human", ""], "files": {},
        }),
    }
}

impl V {
    fn set(mut self, key: &str, v: Value) -> V {
        self.spec[key] = v;
        self
    }
    fn rec(mut self, name: &str, c: Value) -> V {
        self.spec["registry"]["children"][name] = c;
        self
    }
    fn agent(self, parent: &str) -> V {
        self.set("caller", json!(["agent", parent]))
    }
    fn off(self) -> V {
        self.set("settings", json!({"ucli_agents": "off"}))
    }
}

fn send(tag: &str, body: Value) -> V {
    base(tag, "/api/agents/send", body)
}

fn stop(tag: &str, body: Value) -> V {
    base(tag, "/api/agents/stop", body)
}

fn vectors() -> Vec<V> {
    let mut v: Vec<V> = Vec::new();
    // V1: kapalı ayar (kapı ad/metin denetiminden ÖNCE)
    v.push(send("v1-send-kapali", json!({"name": "p_aj1", "text": "x"})).off());
    v.push(send("v1-send-kapali-adsiz", json!({})).off());
    v.push(stop("v1-stop-kapali", json!({"name": "p_aj1"})).off());
    v.push(base("v1-bilinmeyen-yol", "/api/agents/nope", json!({})));
    v.push(base("v1-bilinmeyen-yol-kapali", "/api/agents/nope", json!({})).off());
    // V4 (POST): ad ve kapsam
    for (i, b) in [
        json!({}),
        json!({"name": ""}),
        json!({"name": "   "}),
        json!({"name": null}),
        json!({"name": 5}),
        json!({"name": ["p_aj1"]}),
        json!({"name": true}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut b = b;
        b["text"] = json!("x");
        v.push(send(&format!("v4-send-ad-{i}"), b.clone()));
        v.push(stop(&format!("v4-stop-ad-{i}"), b));
    }
    v.push(send("v4-send-yok", json!({"name": "yok_aj9", "text": "x"})));
    v.push(stop("v4-stop-yok", json!({"name": "yok_aj9"})));
    v.push(send("v4-send-yok-ajan", json!({"name": "yok", "text": "x"})).agent("p"));
    v.push(send("v4-send-baskasinin", json!({"name": "q_aj1", "text": "x"})).agent("p"));
    v.push(stop("v4-stop-baskasinin", json!({"name": "q_aj1"})).agent("p"));
    v.push(stop("v4-stop-yok-ajan", json!({"name": "yok"})).agent("p"));
    v.push(
        send(
            "v4-send-kendi-ajan",
            json!({"name": "p_aj1", "text": "merhaba"}),
        )
        .agent("p"),
    );
    v.push(stop("v4-stop-kendi-ajan", json!({"name": "p_aj1"})).agent("p"));
    v.push(send(
        "v4-send-insan-her-cocuga",
        json!({"name": "q_aj1", "text": "x"}),
    ));
    v.push(stop("v4-stop-insan-her-cocuga", json!({"name": "q_aj1"})));
    v.push(send(
        "v4-send-adi-kirpar",
        json!({"name": "  p_aj1 ", "text": "x"}),
    ));
    v.push(stop("v4-stop-adi-kirpar", json!({"name": "\tp_aj1\n"})));
    v.push(
        send(
            "v4-send-kayit-nesne-degil",
            json!({"name": "p_aj1", "text": "x"}),
        )
        .rec("p_aj1", json!("bozuk")),
    );
    v.push(stop("v4-stop-kayit-nesne-degil", json!({"name": "p_aj1"})).rec("p_aj1", json!([1])));
    // V8: send
    for (i, t) in [
        json!(null),
        json!(""),
        json!("   "),
        json!("\n\r\n\t"),
        json!(0),
        json!(false),
        json!([]),
        json!({}),
        json!("\u{1}\u{2}"),
        json!("\u{a0}"),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(send(
            &format!("v8-bos-metin-{i}"),
            json!({"name": "p_aj1", "text": t}),
        ));
    }
    v.push(send("v8-metin-yok", json!({"name": "p_aj1"})));
    for (i, t) in [
        json!("merhaba dünya"),
        json!("a\r\nb\rc\n\n  d  \t e"),
        json!("/komut"),
        json!("!kabuk"),
        json!("@ad"),
        json!("x/y"),
        json!("a\u{0}b\u{7f}c\u{1b}d\u{b}e\u{c}f"),
        json!("\u{3000}tam genişlik\u{3000}"),
        json!(12),
        json!(1.5),
        json!(true),
        json!([1, "a"]),
        json!({"k": "v"}),
        json!("ü".repeat(20005)),
        json!("/".repeat(20005)),
        json!(format!("{}\n{}", "a".repeat(19999), "bcd")),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(send(
            &format!("v8-basari-{i}"),
            json!({"name": "p_aj1", "text": t}),
        ));
    }
    v.push(send(
        "v8-stopped-409",
        json!({"name": "p_aj2", "text": "x"}),
    ));
    v.push(
        send(
            "v8-stopped-oturum-calisiyor-yine-409",
            json!({"name": "p_aj2", "text": "x"}),
        )
        .set("running", json!(["p_aj2"])),
    );
    v.push(send(
        "v8-stopped-bos-metin-once-400",
        json!({"name": "p_aj2", "text": ""}),
    ));
    v.push(
        send(
            "v8-starting-taze-oturumsuz-canli",
            json!({"name": "p_aj1", "text": "x"}),
        )
        .set("running", json!(["p"]))
        .rec("p_aj1", child("p", "starting", json!({"created": 950.0}))),
    );
    v.push(
        send(
            "v8-starting-bayat-409",
            json!({"name": "p_aj1", "text": "x"}),
        )
        .set("running", json!(["p"]))
        .rec("p_aj1", child("p", "starting", json!({"created": 100.0}))),
    );
    v.push(
        send(
            "v8-oturum-yok-running-kayit-409",
            json!({"name": "p_aj1", "text": "x"}),
        )
        .set("running", json!(["p"])),
    );
    v.push(
        send("v8-kesif-hatasi-409", json!({"name": "p_aj1", "text": "x"}))
            .set("sessions_error", json!(true)),
    );
    for (i, r) in [
        json!({"ok": false, "error": "term_mask_blocked"}),
        json!({"ok": false}),
        json!({"ok": false, "error": ""}),
        json!({"ok": false, "error": 5}),
        json!({"ok": false, "error": null}),
        json!({"error": "x"}),
        json!({"ok": 0, "error": "y"}),
        json!({"ok": false, "error": "not_running"}),
        json!({"ok": true, "error": "yok sayilir"}),
        json!({"ok": 1}),
        json!({"ok": "yes"}),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(
            send(
                &format!("v8-ops-sonucu-{i}"),
                json!({"name": "p_aj1", "text": "x"}),
            )
            .set("send_result", r),
        );
    }
    // son girdi zamanı kaydı: önceki değer korunur/ezilir
    v.push(
        send(
            "v8-last-input-ezilir",
            json!({"name": "p_aj1", "text": "x"}),
        )
        .rec(
            "p_aj1",
            child(
                "p",
                "running",
                json!({"last_input_at": 5.0, "extra": [1, {"a": null}]}),
            ),
        ),
    );
    v.push(
        send(
            "v8-durum-dosyasi-last-input-liste-500",
            json!({"name": "p_aj1", "text": "x"}),
        )
        .rec(
            "p_aj1",
            child("p", "running", json!({"last_input_at": [1]})),
        )
        .set(
            "files",
            json!({"@ROOT@/work/.ucli/chat/p_aj1.status.json": "{\"state\": \"idle\"}"}),
        ),
    );
    v.push(
        send(
            "v8-ajan-kendi-cocugu-hata-502",
            json!({"name": "p_aj1", "text": "x"}),
        )
        .agent("p")
        .set(
            "send_result",
            json!({"ok": false, "error": "ambiguous_name"}),
        ),
    );
    // V9: stop
    v.push(stop("v9-calisiyor", json!({"name": "p_aj1"})));
    v.push(
        stop("v9-calismiyor-yalniz-isaretler", json!({"name": "p_aj1"}))
            .set("running", json!(["p"])),
    );
    v.push(
        stop(
            "v9-zaten-durmus-calisiyor-yine-stop",
            json!({"name": "p_aj2"}),
        )
        .set("running", json!(["p_aj2"])),
    );
    v.push(stop("v9-zaten-durmus-calismiyor", json!({"name": "p_aj2"})));
    v.push(
        stop("v9-kesif-hatasi-yalniz-isaretler", json!({"name": "p_aj1"}))
            .set("sessions_error", json!(true)),
    );
    for (i, r) in [
        json!({"ok": false, "error": "not_running"}),
        json!({"ok": false, "error": "ambiguous_name"}),
        json!({"ok": false, "error": "no_exact_match"}),
        json!({"ok": false}),
        json!({"ok": false, "error": ""}),
        json!({"ok": false, "error": 7}),
        json!({"ok": false, "error": null}),
        json!({"error": "x"}),
        json!({"ok": true}),
        json!({"ok": 1, "result": ["clean"]}),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(stop(&format!("v9-ops-sonucu-{i}"), json!({"name": "p_aj1"})).set("stop_result", r));
    }
    v.push(
        stop("v9-hata-kayit-degismez-ajan", json!({"name": "p_aj1"}))
            .agent("p")
            .set(
                "stop_result",
                json!({"ok": false, "error": "term_session_gone"}),
            ),
    );
    // `no_exact_match`: tarama adı artık listelemiyorsa çocuk gitti (işaretlenir), hâlâ listeliyorsa 502 ve kayıt değişmez
    for (tag, after) in [("gitti", json!(["p"])), ("duruyor", json!(["p", "p_aj1"]))] {
        v.push(
            stop(
                &format!("v9-tam-ad-yok-{tag}"),
                json!({"name": "p_aj1"}),
            )
            .set("running_after", after)
            .set("stop_result", json!({"ok": false, "error": "no_exact_match"})),
        );
    }
    // `_term_input` ret sözlükleri gerçek metinleriyle (ASCII dışı gövde kaçışı dahil)
    for key in ["term_mask_blocked", "question_open", "not_tmux_backed", "term_session_gone"] {
        let e = cops_ep_session::err_in("tr", key, &[("name", "p_aj1")]);
        v.push(
            send(
                &format!("v8-ret-metni-{key}"),
                json!({"name": "p_aj1", "text": "x"}),
            )
            .agent("p")
            .set("send_result", serde_json::from_str(&e.to_compact()).unwrap()),
        );
    }
    v.push(stop("v9-defter-yok", json!({"name": "p_aj1"})).set("registry", json!(null)));
    v.push(stop("v9-bozuk-alan-korunur", json!({"name": "p_aj1"})).rec(
        "p_aj1",
        child(
            "p",
            "running",
            json!({"reason": "eski", "x": {"y": [1, 2.5, "ü"]}}),
        ),
    ));
    v
}

#[test]
fn write_parity_vectors() {
    let mut failures: Vec<String> = Vec::new();
    let all = vectors();
    for v in &all {
        let spec = v.spec.to_string();
        let (py, rs) = (oracle(&spec), rust_side(&spec));
        if py != rs {
            failures.push(format!("{}\n  python: {py:?}\n  rust:   {rs:?}", v.tag));
        }
    }
    assert!(
        failures.is_empty(),
        "{} / {} vektör farklı:\n{}",
        failures.len(),
        all.len(),
        failures.join("\n")
    );
}

#[test]
fn unauthenticated_post_is_401_before_anything() {
    let e = Env::new();
    let spec = json!({"now": NOW, "settings": {"ucli_agents": "off"}, "registry": registry()});
    e.materialize(&spec);
    let env = rust_env(&e, &spec);
    let ops = FakeOps {
        calls: RefCell::new(vec![]),
        send_result: json!({"ok": true}),
        stop_result: json!({"ok": true}),
    };
    let body = Py::parse(r#"{"name": "p_aj1", "text": "x"}"#).unwrap();
    for path in [
        "/api/agents/send",
        "/api/agents/stop",
        "/api/agents/start",
        "/api/agents/nope",
    ] {
        let r = dispatch_post(&Ctx { env: &env }, &ops, path, &body, None);
        assert_eq!(r.status, 401, "{path}");
        assert_eq!(
            r.body_bytes(),
            br#"{"ok": false, "error": "missing or invalid token"}"#
        );
    }
    assert!(ops.calls.borrow().is_empty());
}

#[test]
fn start_is_not_wired_yet() {
    let e = Env::new();
    let spec = json!({"now": NOW, "registry": registry()});
    e.materialize(&spec);
    let env = rust_env(&e, &spec);
    let ops = FakeOps {
        calls: RefCell::new(vec![]),
        send_result: json!({"ok": true}),
        stop_result: json!({"ok": true}),
    };
    let body = Py::parse("{}").unwrap();
    let r = dispatch_post(
        &Ctx { env: &env },
        &ops,
        "/api/agents/start",
        &body,
        Some(Caller::Human),
    );
    assert_eq!(r.status, 501);
    assert!(
        ops.calls.borrow().is_empty(),
        "başarısız yanıtta bildirim yok"
    );
}
