//! A0 okuma uçları paritesi: her vektör aynı dosyalarla (ayar, `ucli_agents.json`, durum/geçmiş/soru/kullanım günlükleri)
//! GERÇEK `web_agents.handle_get` (kehanet `probe.py`: yalnız ağ/ikili/saat yamalı) ve Rust planlayıcıyı koşar; durum kodu
//! ve yanıt gövdesi (`json.dumps`, anahtar sırası dahil) BAYT BAYT eşit olmalı. Python tarafı izole HOME/CLAUDEOPS_DIR
//! altında koşar; canlı dizine/servise dokunmaz.
use cops_ep_agents::real_env::RealAgentsEnv;
use cops_ep_agents::{dispatch_get, resolve_caller, Caller, Credentials, Ctx};
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
use cops_providers::real::Env as ProcEnv;
use cops_providers::settings::Settings;
use cops_providers::Paths;
use cops_state::{Backend, Json, StateDir, StateDocs, TestEnv};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

const PROBE: &str = include_str!("probe.py");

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

    /// Yer tutucuları (`@ROOT@`, `@STATE@`) bu ortama göre doldur.
    fn fill(&self, text: &str) -> String {
        text.replace("@ROOT@", &self.root.to_string_lossy())
            .replace("@STATE@", &self.state.to_string_lossy())
    }

    /// Ayar, defter ve dosyaları yaz (iki taraf da aynı işlevle kurulur).
    fn materialize(&self, spec: &Value) {
        let write = |path: &Path, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        if let Some(s) = spec.get("settings") {
            write(&self.state.join("settings.json"), &s.to_string());
        }
        if let Some(r) = spec.get("registry") {
            write(&self.state.join("ucli_agents.json"), &r.to_string());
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
    let live = strings(spec.get("live_models"));
    let blocks = spec.get("blocks").cloned().unwrap_or(json!({}));
    let now = spec["now"].as_f64().unwrap();
    RealAgentsEnv::new(paths, Arc::new(probe), Box::new(move || running.clone()))
        .with_clock(move || now)
        .with_live_models(move |_| live.clone())
        .with_start_block(move |_: &Settings, service: &str, model: &str| {
            match blocks
                .get(format!("{service}|{model}"))
                .and_then(Value::as_str)
            {
                Some(reason) if !reason.is_empty() => vec![
                    ("startable".to_string(), Json::Bool(false)),
                    ("reason".to_string(), Json::from(reason)),
                ],
                _ => Vec::new(),
            }
        })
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

fn caller_of(spec: &Value) -> Caller {
    match spec.get("caller").and_then(Value::as_array) {
        Some(c) if c[0] == "agent" => Caller::Agent(c[1].as_str().unwrap().to_string()),
        _ => Caller::Human,
    }
}

/// `(durum, gövde)` ya da `Err(())` (Python'da yakalanmayan istisna).
type Outcome = Result<(u16, String), String>;

fn rust_side(spec_text: &str) -> Outcome {
    let e = Env::new();
    let spec: Value = serde_json::from_str(&e.fill(spec_text)).unwrap();
    e.materialize(&spec);
    let env = rust_env(&e, &spec);
    let reply = dispatch_get(
        &Ctx { env: &env },
        spec["path"].as_str().unwrap(),
        spec.get("query").and_then(Value::as_str).unwrap_or(""),
        Some(caller_of(&spec)),
    );
    if reply.status == 500 {
        return Err("raised".into());
    }
    Ok((reply.status, String::from_utf8(reply.body_bytes()).unwrap()))
}

fn oracle(spec_text: &str) -> Outcome {
    let e = Env::new();
    let spec: Value = serde_json::from_str(&e.fill(spec_text)).unwrap();
    e.materialize(&spec);
    let py = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let mut cmd = Command::new("python3");
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    cmd.args([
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
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("python3");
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
    ))
}

// -- vektörler ----------------------------------------------------------------------------------------------------

const CH: &str = "@ROOT@/work/.ucli/chat";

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

fn lines(items: &[(&str, &str)]) -> String {
    items
        .iter()
        .map(|(r, t)| json!({"role": r, "content": t}).to_string() + "\n")
        .collect()
}

struct V {
    tag: String,
    spec: Value,
}

/// Temel vektör: `p_aj1` çalışıyor, insan çağıran, `now`=1000.
fn base(tag: &str, path: &str, query: &str) -> V {
    V {
        tag: tag.into(),
        spec: json!({
            "registry": registry(), "running": ["p", "p_aj1", "q_aj1"], "now": 1000.0,
            "path": path, "query": query, "caller": ["human", ""], "files": {},
        }),
    }
}

impl V {
    fn set(mut self, key: &str, v: Value) -> V {
        self.spec[key] = v;
        self
    }
    fn file(mut self, rel: &str, content: Value) -> V {
        self.spec["files"][rel] = content;
        self
    }
    fn chat(self, name: &str, items: &[(&str, &str)]) -> V {
        self.file(&format!("{CH}/{name}.jsonl"), json!(lines(items)))
    }
    fn status(self, name: &str, body: Value) -> V {
        self.file(&format!("{CH}/{name}.status.json"), json!(body.to_string()))
    }
    fn rec(mut self, name: &str, c: Value) -> V {
        self.spec["registry"]["children"][name] = c;
        self
    }
    fn agent(self, parent: &str) -> V {
        self.set("caller", json!(["agent", parent]))
    }
}

fn status(tag: &str, name: &str) -> V {
    base(tag, "/api/agents/status", &format!("name={name}"))
}

fn result(tag: &str, name: &str) -> V {
    base(tag, "/api/agents/result", &format!("name={name}"))
}

fn models(tag: &str) -> V {
    base(tag, "/api/agents/models", "")
}

fn question(name: &str, q: Value) -> (String, Value) {
    (
        format!("@STATE@/ucli_ask/{name}/question.json"),
        json!(q.to_string()),
    )
}

fn usage_line(t: f64, input: u64, output: u64) -> String {
    json!({"t": t, "usage": {"input_tokens": input, "output_tokens": output}}).to_string() + "\n"
}

fn vectors() -> Vec<V> {
    let mut v: Vec<V> = Vec::new();
    // V1: kapalı ayar (her uç; kapıyı ad denetiminden ÖNCE)
    for (i, off) in [
        json!("off"),
        json!(" OFF "),
        json!("0"),
        json!("false"),
        json!(false),
        json!(0),
        json!("no"),
        json!("none"),
        json!("disabled"),
        json!("kapali"),
        json!("Kapalı"),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(
            models(&format!("v1-kapali-models-{i}")).set("settings", json!({"ucli_agents": off})),
        );
    }
    v.push(status("v1-kapali-status", "p_aj1").set("settings", json!({"ucli_agents": "off"})));
    v.push(
        base("v1-kapali-status-adsiz", "/api/agents/status", "")
            .set("settings", json!({"ucli_agents": "off"})),
    );
    v.push(result("v1-kapali-result", "yok").set("settings", json!({"ucli_agents": "off"})));
    v.push(
        base("v1-kapali-bilinmeyen-yol", "/api/agents/send", "")
            .set("settings", json!({"ucli_agents": "off"})),
    );
    // açık kalanlar (listede olmayan sözcükler)
    for (i, on) in [
        json!("on"),
        json!(""),
        json!("hayır"),
        json!("n"),
        json!(null),
        json!(1),
        json!(true),
    ]
    .into_iter()
    .enumerate()
    {
        v.push(
            models(&format!("v1-acik-{i}"))
                .set("settings", json!({"ucli_agents": on}))
                .set("live_models", json!(["m1"])),
        );
    }
    // V3: models
    v.push(models("v3-yalniz-evren").set("live_models", json!(["m1", "", "m2", "m1"])));
    v.push(models("v3-varsayilan-hizmetler-anahtarsiz").set("live_models", json!(["evren-a"])));
    let services = json!([
        {"id": "anth", "env": "ANTH_KEY", "endpoint": "https://x.test/v1", "wire": "anthropic-messages",
         "models": ["a1", "a2", "m1", "cc", "ü"], "efforts": {"a1": ["low", "high", "max", "bogus"], "a": ["medium"], "cc": []}},
        {"id": "nokey", "env": "NOKEY_KEY", "endpoint": "https://y.test", "models": ["z"]},
        {"id": "bosanahtar", "env": "BLANK_KEY", "endpoint": "https://w.test", "models": ["w"]},
        {"id": "digeri", "env": "OTHER_KEY", "endpoint": "https://o.test", "models": "o1, o2\no3"},
    ]);
    let settings = json!({"ucli_services": services, "byok": {"ucli": {
        "ANTH_KEY": " sk ", "BLANK_KEY": "   ", "OTHER_KEY": 12345, "UCLI_API_KEY": "evren"}}});
    v.push(
        models("v3-anahtarli-hizmetler")
            .set("settings", settings.clone())
            .set("live_models", json!(["m1", "m3"])),
    );
    v.push(
        models("v3-oturum-tavani-startable-false")
            .set("settings", settings.clone())
            .set("live_models", json!(["m1", "m3"]))
            .set(
                "blocks",
                json!({"evren|m3": "m3: fiyat bilinmiyor ü", "anth|a2": "r2", "anth|nope": "x"}),
            ),
    );
    v.push(models("v3-effort-bos-kural-varsayilana").set("settings", json!({"ucli_services": [
        {"id": "svc", "env": "SVC_KEY", "endpoint": "https://s.test", "models": ["b1", "b2"], "efforts": {"b1": []}}],
        "byok": {"ucli": {"SVC_KEY": "k"}}})).set("live_models", json!(["e1"])));
    v.push(
        models("v3-evren-effort-tablosu-yok-sayilir")
            .set(
                "settings",
                json!({"ucli_services": [
        {"id": "evren", "env": "UCLI_API_KEY", "endpoint": "", "efforts": {"e": ["low"]}}]}),
            )
            .set("live_models", json!(["e1"])),
    );
    v.push(
        models("v3-ajan-cagiran-ayni")
            .agent("p")
            .set("live_models", json!(["m1"])),
    );
    // V4/V12: ad ve kapsam
    v.push(status("v4-yok", "yok_aj9"));
    v.push(status("v4-ad-yok", ""));
    v.push(base("v4-sorgu-yok", "/api/agents/status", ""));
    v.push(status("v4-bosluk-ad", "%20%20"));
    v.push(status("v4-adi-kirpar", "%20p_aj1%20"));
    v.push(status("v4-baskasinin-cocugu-ajan", "q_aj1").agent("p"));
    v.push(status("v4-yok-ajan-ayni-govde", "yok").agent("p"));
    v.push(result("v4-result-baskasinin-cocugu", "q_aj1").agent("p"));
    v.push(
        status("v4-kendi-cocugu-ajan", "p_aj1")
            .agent("p")
            .chat("p_aj1", &[("user", "a"), ("assistant", "b")]),
    );
    v.push(status("v4-insan-her-cocuga", "q_aj1").chat("q_aj1", &[("user", "a")]));
    v.push(status("v4-kayit-nesne-degil", "p_aj1").rec("p_aj1", json!("bozuk")));
    v.push(
        status("v4-bozuk-defter", "p_aj1")
            .file("@STATE@/ucli_agents.json", json!("{bozuk"))
            .set("registry", json!(null)),
    );
    v.push(base("v4-bilinmeyen-yol", "/api/agents/send", "name=p_aj1"));
    v.push(base("v4-bilinmeyen-yol-2", "/api/agents/nope", ""));
    v.push(base("v4-start-get", "/api/agents/start", ""));
    // V5: durumlar
    v.push(status("v5-stopped-kaydi", "p_aj2"));
    v.push(
        result("v5-stopped-result", "p_aj2")
            .chat("p_aj2", &[("user", "g"), ("assistant", "eski cevap")]),
    );
    v.push(
        status("v5-starting-taze-oturumsuz", "p_aj1")
            .set("running", json!(["p"]))
            .rec("p_aj1", child("p", "starting", json!({"created": 950.0}))),
    );
    v.push(
        status("v5-starting-bayat", "p_aj1")
            .set("running", json!(["p"]))
            .rec("p_aj1", child("p", "starting", json!({"created": 800.0}))),
    );
    v.push(
        status("v5-starting-sinirda-119", "p_aj1")
            .set("running", json!(["p"]))
            .rec("p_aj1", child("p", "starting", json!({"created": 881.0}))),
    );
    v.push(
        status("v5-starting-sinirda-120", "p_aj1")
            .set("running", json!(["p"]))
            .rec("p_aj1", child("p", "starting", json!({"created": 880.0}))),
    );
    v.push(status("v5-running-ama-oturum-yok", "p_aj1").set("running", json!(["p"])));
    v.push(status("v5-oturum-taramasi-hata", "p_aj1").set("sessions_error", json!(true)));
    v.push(status("v5-dosyasiz-turlar-yok", "p_aj1"));
    v.push(
        status("v5-dosyasiz-son-tur-user", "p_aj1")
            .chat("p_aj1", &[("user", "a"), ("assistant", "b"), ("user", "c")]),
    );
    v.push(
        status("v5-dosyasiz-son-tur-asistan", "p_aj1")
            .chat("p_aj1", &[("user", "a"), ("assistant", "b")]),
    );
    v.push(status("v5-durum-bosta", "p_aj1").status(
        "p_aj1",
        json!({"activity": "waiting_for_stdin", "turns": 2}),
    ));
    v.push(
        status("v5-durum-bosta-yeni-girdi", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"}))
            .rec(
                "p_aj1",
                child("p", "running", json!({"last_input_at": 998.0})),
            ),
    );
    v.push(
        status("v5-durum-bosta-girdi-sinir-4", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"}))
            .rec(
                "p_aj1",
                child("p", "running", json!({"last_input_at": 996.0})),
            ),
    );
    v.push(
        status("v5-durum-bosta-girdi-3.9", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"}))
            .rec(
                "p_aj1",
                child("p", "running", json!({"last_input_at": 996.1})),
            ),
    );
    v.push(
        status("v5-durum-bosta-girdi-metin", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"}))
            .rec(
                "p_aj1",
                child("p", "running", json!({"last_input_at": "997.5"})),
            ),
    );
    v.push(
        status("v5-durum-bosta-girdi-true", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"}))
            .rec(
                "p_aj1",
                child("p", "running", json!({"last_input_at": true})),
            ),
    );
    v.push(
        status("v5-durum-bosta-girdi-liste-istisna", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"}))
            .rec(
                "p_aj1",
                child("p", "running", json!({"last_input_at": [1]})),
            ),
    );
    v.push(
        status("v5-durum-bosta-girdi-bozuk-metin-istisna", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"}))
            .rec(
                "p_aj1",
                child("p", "running", json!({"last_input_at": "abc"})),
            ),
    );
    v.push(status("v5-durum-arac", "p_aj1").status("p_aj1", json!({"activity": "running_tool"})));
    v.push(status("v5-durum-etkinlik-yok", "p_aj1").status("p_aj1", json!({"turns": 1})));
    v.push(
        status("v5-durum-dizi-nesne-degil", "p_aj1")
            .file(&format!("{CH}/p_aj1.status.json"), json!("[1]"))
            .chat("p_aj1", &[("user", "a"), ("assistant", "b")]),
    );
    v.push(
        status("v5-durum-bozuk-json", "p_aj1")
            .file(&format!("{CH}/p_aj1.status.json"), json!("{x"))
            .chat("p_aj1", &[("user", "a")]),
    );
    v.push(status("v5-gecmis-bozuk", "p_aj1").file(
        &format!("{CH}/p_aj1.jsonl"),
        json!(
            "{\"role\":\"user\",\"content\":\"a\"}\nbozuk\n{\"role\":\"user\",\"content\":\"b\"}\n"
        ),
    ));
    v.push(status("v5-gecmis-yarim-son-satir", "p_aj1").file(&format!("{CH}/p_aj1.jsonl"), json!("{\"role\":\"user\",\"content\":\"a\"}\n{\"role\":\"assistant\",\"content\":\"b\"}\n{\"role\":\"us")));
    v.push(status("v5-gecmis-sema-basligi", "p_aj1").file(&format!("{CH}/p_aj1.jsonl"), json!("{\"schema\":1}\n{\"role\":\"user\",\"content\":\"a\"}\n{\"role\":\"assistant\",\"content\":\"b\"}\n")));
    v.push(
        status("v5-gecmis-icerik-yok", "p_aj1")
            .file(&format!("{CH}/p_aj1.jsonl"), json!("{\"role\":\"user\"}\n")),
    );
    // soru bekleyen
    let (qp, qc) = question(
        "p_aj1",
        json!({"id": 4, "header": "Onay", "question": "Silinsin mi?", "options": ["e", "h"]}),
    );
    v.push(status("v5-soru-bekliyor", "p_aj1").file(&qp, qc).status(
        "p_aj1",
        json!({"activity": "waiting_for_stdin", "turns": 3}),
    ));
    let (qp, qc) = question(
        "p_aj1",
        json!({"id": 4, "header": "ü".repeat(250), "question": "ğ".repeat(2500)}),
    );
    v.push(status("v5-soru-kirpma", "p_aj1").file(&qp, qc));
    let (qp, qc) = question("p_aj1", json!({"id": 1, "question": "yalniz soru"}));
    v.push(status("v5-soru-baslik-yok", "p_aj1").file(&qp, qc));
    let (qp, qc) = question("p_aj1", json!({"id": true, "header": "h", "question": "q"}));
    v.push(status("v5-soru-id-bool", "p_aj1").file(&qp, qc));
    let (qp, qc) = question("p_aj1", json!({"id": "4", "header": "h", "question": "q"}));
    v.push(
        status("v5-soru-id-metin-yok-sayilir", "p_aj1")
            .file(&qp, qc)
            .chat("p_aj1", &[("user", "a"), ("assistant", "b")]),
    );
    let (qp, qc) = question(
        "p_aj1",
        json!({"id": 2, "header": ["x", 1], "question": {"k": null}}),
    );
    v.push(status("v5-soru-liste-alan", "p_aj1").file(&qp, qc));
    v.push(
        status("v5-soru-bozuk-json", "p_aj1")
            .file("@STATE@/ucli_ask/p_aj1/question.json", json!("{"))
            .chat("p_aj1", &[("user", "a"), ("assistant", "b")]),
    );
    v.push(
        status("v5-soru-nesne-degil", "p_aj1")
            .file("@STATE@/ucli_ask/p_aj1/question.json", json!("[1]")),
    );
    let (qp, qc) = question("p_aj1", json!({"id": 9, "header": "h", "question": "q"}));
    v.push(
        status("v5-soru-durmus-cocukta-yok-sayilir", "p_aj2")
            .file(&qp.replace("p_aj1", "p_aj2"), qc),
    );
    let (qp, qc) = question("p_aj1", json!({"id": 9, "header": "h", "question": "q"}));
    v.push(
        result("v5-result-soru-bekliyor", "p_aj1")
            .file(&qp, qc)
            .chat("p_aj1", &[("user", "a"), ("assistant", "yarim")]),
    );
    // V6: turns
    for (i, t) in [
        json!(7),
        json!(0),
        json!(-1),
        json!(true),
        json!(false),
        json!(3.5),
        json!("4"),
        json!(null),
        json!([1]),
        json!("BIG"),
    ]
    .into_iter()
    .enumerate()
    {
        // serde_json 128 bit sayıyı taşımaz: dev sayı ham metinde yazılır
        let body = json!({"activity": "waiting_for_stdin", "turns": t})
            .to_string()
            .replace("\"BIG\"", "123456789012345678901234567890");
        v.push(
            status(&format!("v6-turns-{i}"), "p_aj1")
                .file(&format!("{CH}/p_aj1.status.json"), json!(body))
                .chat(
                    "p_aj1",
                    &[
                        ("user", "a"),
                        ("assistant", "b"),
                        ("user", "c"),
                        ("assistant", "d"),
                        ("summary", "s"),
                    ],
                ),
        );
    }
    v.push(
        status("v6-turns-yok-gecmis-yok", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"})),
    );
    // maliyet
    let ulog = |n: &str| format!("@STATE@/ucli_usage/{n}.jsonl");
    v.push(status("v6-maliyet-yok", "p_aj1").status("p_aj1", json!({"turns": 1})));
    v.push(status("v6-maliyet-claude-gunlugu", "p_aj1").file(
        &ulog("p_aj1"),
        json!(format!(
            "{}{}{}",
            usage_line(1.0, 1_000_000, 100_000),
            usage_line(2.0, 12345, 678),
            usage_line(3.0, 7, 7)
        )),
    ));
    v.push(status("v6-maliyet-opus-modeli", "p_aj1").file(
        &ulog("p_aj1"),
        json!(format!(
            "{}{}",
            json!({"event": "task_start", "model": "claude-opus-5-5"}).to_string() + "\n",
            usage_line(1.0, 2_000_000, 50_000)
        )),
    ));
    v.push(status("v6-maliyet-onbellek-ttl-5m", "p_aj1").set("settings", json!({"ucli_cost": {"cache_ttl": "5m"}}))
        .file(&ulog("p_aj1"), json!(json!({"t": 1.0, "usage": {"cache_creation_input_tokens": 3_000_000, "output_tokens": 1}}).to_string() + "\n")));
    v.push(status("v6-maliyet-onbellek-ttl-1h", "p_aj1").set("settings", json!({"ucli_cost": {"cache_ttl": "1h"}}))
        .file(&ulog("p_aj1"), json!(json!({"t": 1.0, "usage": {"cache_creation_input_tokens": 3_000_000, "output_tokens": 1}}).to_string() + "\n")));
    v.push(status("v6-maliyet-bozuk-satir", "p_aj1").file(
        &ulog("p_aj1"),
        json!(format!(
            "{}bozuk\n{}",
            usage_line(1.0, 1000, 1000),
            usage_line(2.0, 1000, 1000)
        )),
    ));
    v.push(status("v6-maliyet-yarim-son-satir", "p_aj1").file(
        &ulog("p_aj1"),
        json!(format!("{}{{\"t\": 2", usage_line(1.0, 1000, 1000))),
    ));
    v.push(status("v6-maliyet-negatif-sayac", "p_aj1").file(
        &ulog("p_aj1"),
        json!(format!(
            "{}{}",
            usage_line(1.0, 1000, 1000),
            json!({"t": 2.0, "usage": {"input_tokens": -5}}).to_string() + "\n"
        )),
    ));
    // V7: result
    v.push(
        result("v7-cevap", "p_aj1")
            .chat("p_aj1", &[("user", "g"), ("assistant", "cevap")])
            .status("p_aj1", json!({"activity": "waiting_for_stdin"})),
    );
    v.push(result("v7-yeni-tur-cevapsiz", "p_aj1").chat(
        "p_aj1",
        &[("user", "g"), ("assistant", "eski"), ("user", "yeni")],
    ));
    v.push(result("v7-gecmis-yok", "p_aj1"));
    v.push(result("v7-son-bos-asistan-eskiyi-bulur", "p_aj1").chat(
        "p_aj1",
        &[("user", "g"), ("assistant", "A"), ("assistant", "  \n ")],
    ));
    v.push(result("v7-bos-asistan-user-sinirinda-durur", "p_aj1").chat(
        "p_aj1",
        &[("assistant", "once"), ("user", "g"), ("assistant", " ")],
    ));
    v.push(result("v7-ozet-turu-atlanir", "p_aj1").chat(
        "p_aj1",
        &[
            ("user", "g"),
            ("assistant", "A"),
            ("summary", "s"),
            ("boundary", "b"),
        ],
    ));
    v.push(result("v7-metin-olmayan-icerik", "p_aj1").file(&format!("{CH}/p_aj1.jsonl"),
        json!("{\"role\":\"user\",\"content\":\"g\"}\n{\"role\":\"assistant\",\"content\":\"A\"}\n{\"role\":\"assistant\",\"content\":[1,2]}\n{\"role\":\"assistant\",\"content\":null}\n")));
    v.push(result("v7-kirpma-256kib", "p_aj1").chat(
        "p_aj1",
        &[("user", "g"), ("assistant", &"a".repeat(300_000))],
    ));
    v.push(result("v7-kirpma-cok-baytli", "p_aj1").chat(
        "p_aj1",
        &[("user", "g"), ("assistant", &"ü".repeat(300_000))],
    ));
    v.push(result("v7-unicode-ascii-kacisi", "p_aj1").chat(
        "p_aj1",
        &[("user", "g"), ("assistant", "çğ😀\u{7f}\n\t\"\\")],
    ));
    v.push(
        result("v7-agent-kendi-cocugu", "p_aj1")
            .agent("p")
            .chat("p_aj1", &[("user", "g"), ("assistant", "ok")]),
    );
    v.push(result("v7-agent-baskasinin", "q_aj1").agent("p"));
    v.push(result("v7-ad-yok", ""));
    v.push(
        result("v7-istisna-last-input", "p_aj1")
            .status("p_aj1", json!({"activity": "waiting_for_stdin"}))
            .rec(
                "p_aj1",
                child("p", "running", json!({"last_input_at": {"a": 1}})),
            ),
    );
    // kayıtta cwd eksik/başka
    v.push(result("v8-cwd-yok", "p_aj1").rec("p_aj1", json!({"parent": "p", "status": "running"})));
    v.push(
        status("v8-cwd-yok-status", "p_aj1")
            .rec("p_aj1", json!({"parent": "p", "status": "running"})),
    );
    v.push(
        status("v8-created-bozuk-starting", "p_aj1")
            .set("running", json!(["p"]))
            .rec("p_aj1", child("p", "starting", json!({"created": "x"}))),
    );
    v.push(
        status("v8-created-bozuk-calisiyor-sorun-degil", "p_aj1")
            .rec("p_aj1", child("p", "starting", json!({"created": "x"}))),
    );
    v
}

#[test]
fn read_endpoints_match_python() {
    let mut bad = Vec::new();
    let all = vectors();
    let n = all.len();
    for v in all {
        let text = v.spec.to_string();
        let want = oracle(&text);
        let got = rust_side(&text);
        if std::env::var_os("COPS_DUMP").is_some() {
            eprintln!("{}: {want:?}", v.tag);
        }
        if got != want {
            bad.push(format!("{}:\n  rust   {got:?}\n  python {want:?}", v.tag));
        }
    }
    assert!(n >= 100, "vektör sayısı {n}");
    assert!(
        bad.is_empty(),
        "{} / {n} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// Kehanetin kendisinin anlamlı olduğunu sabitler (Python tarafı değişirse sessizce her şey 404'e düşmesin).
#[test]
fn oracle_pins_python_behaviour() {
    let get = |v: V| oracle(&v.spec.to_string()).unwrap();
    let (s, b) = get(status("x", "p_aj1")
        .chat("p_aj1", &[("user", "a"), ("assistant", "b")])
        .status("p_aj1", json!({"activity": "waiting_for_stdin"})));
    assert_eq!(
        (s, b.as_str()),
        (
            200,
            r#"{"ok": true, "state": "idle", "cost_usd": 0.0, "turns": 1}"#
        )
    );
    let (s, b) = get(status("x", "q_aj1").agent("p"));
    assert_eq!(
        (s, b.as_str()),
        (404, r#"{"ok": false, "error": "unknown agent"}"#)
    );
    let (s, b) = get(models("x").set("settings", json!({"ucli_agents": "off"})));
    assert_eq!(
        (s, b.as_str()),
        (
            403,
            r#"{"ok": false, "error": "agents are disabled (settings ucli_agents=off)"}"#
        )
    );
    let (s, b) = get(models("x").set("live_models", json!(["m1"])));
    assert_eq!(
        (s, b.as_str()),
        (
            200,
            r#"{"ok": true, "models": [{"id": "m1", "service": "evren", "efforts": ["medium", "high"]}]}"#
        )
    );
}

// -- Python'a gitmeyen kimlik/401 ---------------------------------------------------------------------------------

#[test]
fn missing_credentials_is_401_before_anything() {
    let e = Env::new();
    let spec = json!({"now": 1.0, "settings": {"ucli_agents": "off"}});
    e.materialize(&spec);
    let env = rust_env(&e, &spec);
    // kimlik denetimi ayar denetiminden ÖNCE (web.py do_GET): kapalı ayarda bile 401
    for path in [
        "/api/agents/models",
        "/api/agents/status",
        "/api/agents/result",
        "/api/agents/nope",
    ] {
        let r = dispatch_get(&Ctx { env: &env }, path, "name=x", None);
        assert_eq!(r.status, 401, "{path}");
        assert_eq!(
            r.body_bytes(),
            br#"{"ok": false, "error": "missing or invalid token"}"#
        );
    }
}

#[test]
fn caller_resolution() {
    let e = Env::new();
    let spec = json!({"now": 1.0});
    let env = rust_env(&e, &spec);
    let registry = cops_providers::real::agents::AgentRegistry::new(&e.paths());
    registry.issue_token("p").unwrap();
    let token = std::fs::read_to_string(registry.token_file("p")).unwrap();
    let bearer = format!("Bearer {token}");
    let c = |cookie, panel, auth: Option<&str>| {
        resolve_caller(
            &Credentials {
                cookie_principal: cookie,
                panel_token_ok: panel,
                authorization: auth,
            },
            &registry,
        )
    };
    assert_eq!(c(true, false, None), Some(Caller::Human));
    assert_eq!(c(false, true, None), Some(Caller::Human));
    // panel token'ı Bearer'dan önce: insan (tüm çocuklar)
    assert_eq!(c(false, true, Some(&bearer)), Some(Caller::Human));
    assert_eq!(
        c(false, false, Some(&bearer)),
        Some(Caller::Agent("p".into()))
    );
    assert_eq!(
        c(false, false, Some(&format!("Bearer  {token} \n"))),
        Some(Caller::Agent("p".into()))
    );
    assert_eq!(c(false, false, Some(&token)), None, "Bearer öneki zorunlu");
    assert_eq!(c(false, false, Some(&format!("bearer {token}"))), None);
    assert_eq!(c(false, false, Some("Bearer yanlis")), None);
    assert_eq!(c(false, false, Some("Bearer ")), None);
    assert_eq!(
        c(false, false, Some(&format!("Bearer {}", "a".repeat(300)))),
        None
    );
    assert_eq!(c(false, false, None), None);
    // iptal edilen üstün token'ı geçmez
    registry.revoke_parent("p").unwrap();
    assert_eq!(c(false, false, Some(&bearer)), None);
    drop(env);
}
