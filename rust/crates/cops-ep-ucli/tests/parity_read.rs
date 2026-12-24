//! A0/D0 okuma uçları paritesi: her vektör AYNI dosyalarla (ayar, kayıtlar, sohbet/mod dosyaları; tek geçici ortam, iki taraf
//! da yalnız OKUR) GERÇEK `web._Handler.do_GET` (kehanet `probe.py`: yalnız hizmet `/models` açıcısı ve saat yamalı) ve Rust
//! planlayıcıyı koşar; durum kodu, yanıt gövdesi (`json.dumps`, anahtar sırası dahil) ve (service-models) giden istek
//! (URL + başlıklar) BAYT BAYT eşit olmalı. Python tarafı izole HOME/CLAUDEOPS_DIR altında koşar; canlı dizine/servise
//! dokunmaz, gerçek ağ/alt süreç YOK.
use cops_ep_ucli::real_env::RealUcliEnv;
use cops_ep_ucli::{dispatch_get, Ctx, Viewer};
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
use cops_providers::real::Env as ProcEnv;
use cops_providers::{HttpRequest, ModelIo, ModelSources, Paths, RunRequest};
use cops_state::{Backend, StateDir, StateDocs, TestEnv};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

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

    /// `ucli_client.state_dir_for(cwd)` (CLAUDEOPS_DIR ortak kökte DEĞİL: yazma kökü `<state>/ucli-state`).
    fn state_dir_for(&self, cwd: &str) -> String {
        let real = std::fs::canonicalize(cwd)
            .map_or_else(|_| cwd.to_string(), |p| p.to_string_lossy().into_owned());
        cops_providers::ucli::state_dir_for(&format!("{}/ucli-state", self.state.display()), &real)
    }

    /// `@ROOT@`, `@STATE@`, `@SD:<cwd>@` (oturum durum dizini) yer tutucuları.
    fn fill(&self, text: &str) -> String {
        let mut s = text
            .replace("@ROOT@", &self.root.to_string_lossy())
            .replace("@STATE@", &self.state.to_string_lossy());
        while let Some(i) = s.find("@SD:") {
            let rest = &s[i + 4..];
            let end = rest.find('@').unwrap();
            let sd = self.state_dir_for(&rest[..end]);
            s = format!("{}{}{}", &s[..i], sd, &rest[end + 1..]);
        }
        s
    }

    fn materialize(&self, spec: &Value) {
        let write = |path: &Path, data: &[u8]| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, data).unwrap();
        };
        if let Some(s) = spec.get("settings") {
            write(&self.state.join("settings.json"), s.to_string().as_bytes());
        }
        if let Some(i) = spec.get("instances") {
            write(
                &self.state.join("instances.json"),
                json!({"instances": i}).to_string().as_bytes(),
            );
        }
        if let Some(rows) = spec.get("metrics") {
            let c = rusqlite::Connection::open(self.state.join("ucli_metrics.db")).unwrap();
            c.execute_batch(
                "PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS samples(session TEXT NOT NULL, ts REAL NOT NULL, \
                 rss_kib INT, cpu_pct REAL, io_r INT, io_w INT, procs INT, disk_b INT NULL); \
                 CREATE INDEX IF NOT EXISTS samples_session_ts ON samples(session, ts);",
            )
            .unwrap();
            for r in rows.as_array().unwrap() {
                let cell = |i: usize| -> rusqlite::types::Value {
                    match &r[i] {
                        Value::Null => rusqlite::types::Value::Null,
                        Value::String(t) => rusqlite::types::Value::Text(t.clone()),
                        Value::Number(n) if n.is_i64() => {
                            rusqlite::types::Value::Integer(n.as_i64().unwrap())
                        }
                        Value::Number(n) => rusqlite::types::Value::Real(n.as_f64().unwrap()),
                        _ => panic!("hücre"),
                    }
                };
                c.execute(
                    "INSERT INTO samples VALUES(?,?,?,?,?,?,?,?)",
                    rusqlite::params![
                        cell(0),
                        cell(1),
                        cell(2),
                        cell(3),
                        cell(4),
                        cell(5),
                        cell(6),
                        cell(7)
                    ],
                )
                .unwrap();
            }
        }
        if spec.get("metrics_empty_db").is_some() {
            rusqlite::Connection::open(self.state.join("ucli_metrics.db")).unwrap();
        }
        if spec.get("metrics_garbage_db").is_some() {
            std::fs::write(
                self.state.join("ucli_metrics.db"),
                b"not a database at all, just text\n".repeat(200),
            )
            .unwrap();
        }
        for d in spec["dirs"].as_array().into_iter().flatten() {
            std::fs::create_dir_all(d.as_str().unwrap()).unwrap();
        }
        for (rel, content) in spec["files"].as_object().into_iter().flatten() {
            let text = match content {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            write(Path::new(rel), text.as_bytes());
        }
        for (rel, hex) in spec["bytes"].as_object().into_iter().flatten() {
            let h = hex.as_str().unwrap();
            let data: Vec<u8> = (0..h.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
                .collect();
            write(Path::new(rel), &data);
        }
        for (link, target) in spec["links"].as_object().into_iter().flatten() {
            std::fs::create_dir_all(Path::new(link).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(target.as_str().unwrap(), link).unwrap();
        }
        for (rel, mode) in spec["modes"].as_object().into_iter().flatten() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                rel,
                std::fs::Permissions::from_mode(mode.as_u64().unwrap() as u32),
            )
            .unwrap();
        }
        for (rel, secs) in spec["mtimes"].as_object().into_iter().flatten() {
            let f = std::fs::OpenOptions::new().write(true).open(rel).unwrap();
            f.set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs.as_u64().unwrap()),
            )
            .unwrap();
        }
    }
}

// -- sahte ağ -----------------------------------------------------------------------------------------------------

#[derive(Default)]
struct FakeNet {
    /// `None` = ağ hatası; `Some(gövde)`.
    body: Mutex<Option<String>>,
    calls: Mutex<Vec<Value>>,
    now: Arc<AtomicU64>,
}

struct FakeIo(Arc<FakeNet>);

impl ModelIo for FakeIo {
    fn monotonic_secs(&self) -> f64 {
        0.0
    }
    fn wall_secs(&self) -> f64 {
        f64::from_bits(self.0.now.load(Ordering::SeqCst))
    }
    fn claude_models_doc(&self) -> Option<Value> {
        None
    }
    fn read_file(&self, _: &str, _: u64) -> Option<Vec<u8>> {
        None
    }
    fn run_stdout(&self, _: &RunRequest) -> Option<Vec<u8>> {
        panic!("alt süreç YOK");
    }
    fn http_get(&self, req: &HttpRequest) -> Option<Vec<u8>> {
        let mut headers: Vec<Value> = req
            .headers
            .iter()
            .map(|(k, v)| {
                json!([
                    k.to_lowercase(),
                    String::from_utf8_lossy(v.expose()).into_owned()
                ])
            })
            .collect();
        headers.sort_by_key(Value::to_string);
        self.0
            .calls
            .lock()
            .unwrap()
            .push(json!({"url": req.url, "headers": headers}));
        self.0.body.lock().unwrap().clone().map(String::into_bytes)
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

fn rust_env(e: &Env, net: &Arc<FakeNet>, spec: &Value) -> RealUcliEnv {
    let paths = e.paths();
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
        .with_cwd(e.root.to_string_lossy().into_owned());
    let models = Arc::new(ModelSources::new(Arc::new(FakeIo(net.clone()))));
    let now = net.now.clone();
    let vars: std::collections::BTreeMap<String, String> = spec["env"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
        .collect();
    RealUcliEnv::new(paths, Arc::new(probe), models, docs)
        .with_clock(move || f64::from_bits(now.load(Ordering::SeqCst)))
        .with_env_vars(vars)
}

// -- iki taraf ------------------------------------------------------------------------------------------------------

/// İstek başına sonuç: `Err` = Python'da yakalanmayan istisna (Rust'ta 500).
type Outcome = Result<(u16, String, Value), String>;

fn viewer_of(req: &Value) -> Viewer {
    match req.get("principal") {
        None => Viewer::all(),
        Some(p) => {
            let admin = p["roles"]
                .as_array()
                .is_some_and(|r| r.iter().any(|x| x == "admin"));
            Viewer {
                uid: p["uid"].as_str().unwrap().to_string(),
                all_users: p["kind"] == "legacy" || admin,
            }
        }
    }
}

fn rust_side(e: &Env, spec: &Value) -> Vec<Outcome> {
    let net = Arc::new(FakeNet::default());
    let resumes: Arc<std::sync::Mutex<Vec<(String, String)>>> = Arc::default();
    let log = resumes.clone();
    let env = rust_env(e, &net, spec).with_resume_hook(Arc::new(move |k, id| {
        log.lock().unwrap().push((k.to_string(), id.to_string()));
    }));
    spec["reqs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            net.now
                .store(r["now"].as_f64().unwrap_or(0.0).to_bits(), Ordering::SeqCst);
            *net.body.lock().unwrap() = r
                .get("http")
                .filter(|h| h["fail"] != true)
                .map(|h| h["body"].as_str().unwrap().to_string());
            net.calls.lock().unwrap().clear();
            let reply = dispatch_get(
                &Ctx { env: &env },
                r["path"].as_str().unwrap(),
                r["query"].as_str().unwrap_or(""),
                &viewer_of(r),
            )
            .expect("tanınan yol");
            let calls = Value::Array(net.calls.lock().unwrap().clone());
            Ok((
                reply.status,
                String::from_utf8(reply.body_bytes()).unwrap(),
                calls,
            ))
        })
        .collect()
}

fn oracle(e: &Env, spec: &Value) -> Vec<Outcome> {
    let py = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let userbase = std::env::var_os("PYTHONUSERBASE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local")))
        .unwrap_or_default();
    let mut cmd = Command::new("python3");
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
    .envs(
        spec["env"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())),
    )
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
    let out: Vec<Value> = serde_json::from_slice(o.stdout.trim_ascii_end()).unwrap();
    out.into_iter()
        .map(|r| {
            // yakalanmayan istisna (`do_GET` TypeError/ValueError/AttributeError/KeyError dışındakiler): Python bağlantıyı
            // düşürür, Rust aynı 500 gövdesini verir (`cops_ep_ucli` modül belgesi). Yakalananlarda Python da bu gövdeyi döner.
            if r.get("raised").is_some() {
                return Ok((
                    500,
                    r#"{"ok": false, "error": "internal error"}"#.to_string(),
                    json!([]),
                ));
            }
            Ok((
                r["s"].as_u64().unwrap() as u16,
                r["b"].as_str().unwrap().to_string(),
                r["calls"].clone(),
            ))
        })
        .collect()
}

// -- vektörler ------------------------------------------------------------------------------------------------------

struct V {
    tag: String,
    spec: Value,
}

fn get(tag: &str, path: &str, query: &str) -> V {
    V {
        tag: tag.into(),
        spec: json!({"reqs": [{"path": path, "query": query}], "files": {}}),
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
    fn mode(mut self, rel: &str, mode: u32) -> V {
        self.spec["modes"][rel] = json!(mode);
        self
    }
    fn req(mut self, path: &str, query: &str, extra: Value) -> V {
        let mut r = json!({"path": path, "query": query});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        self.spec["reqs"].as_array_mut().unwrap().push(r);
        self
    }
}

fn svc_settings() -> Value {
    json!({
        "ucli_services": [
            {"id": "ds", "endpoint": "https://api.ds.test/v1/", "env": "DS_KEY"},
            {"id": "an", "wire": "anthropic-messages", "endpoint": "https://api.an.test/v1", "env": "AN_KEY"},
            {"id": "nokey", "endpoint": "https://api.nk.test/v1", "env": "NK_KEY"}
        ],
        "byok": {"ucli": {"DS_KEY": "  sk-ds-secret  ", "AN_KEY": "sk-an-secret"}}
    })
}

fn ok_models(ids: &[&str]) -> Value {
    let data: Vec<Value> = ids.iter().map(|i| json!({"id": i})).collect();
    json!({"body": json!({"data": data}).to_string()})
}

const CWD: &str = "@ROOT@/work";
const CH: &str = "@ROOT@/work/.ucli/chat";
const AP: &str = "@STATE@/ucli_approval";

fn lines(items: &[(&str, &str)]) -> String {
    items
        .iter()
        .map(|(r, t)| json!({"role": r, "content": t}).to_string() + "\n")
        .collect()
}

fn vectors() -> Vec<V> {
    let mut v: Vec<V> = Vec::new();
    let sm = |tag: &str, q: &str| {
        get(tag, "/api/ucli/service-models", q).set("settings", svc_settings())
    };
    // UA1: anahtarsız / evren / bilinmeyen / boş / çözülen ad / ilk değer
    v.push(get("sm default no param", "/api/ucli/service-models", ""));
    v.push(get(
        "sm default evren",
        "/api/ucli/service-models",
        "service=evren",
    ));
    v.push(get(
        "sm default claude nokey",
        "/api/ucli/service-models",
        "service=claude",
    ));
    v.push(sm("sm unknown", "service=zzz"));
    v.push(sm("sm upper", "service=DS"));
    v.push(sm("sm empty", "service="));
    v.push(sm("sm nokey", "service=nokey"));
    v.push(sm("sm evren", "service=evren"));
    v.push(sm("sm non-ascii", "service=%C3%A7%C4%B1k"));
    // başarılı çekim: kimlik sıralı + tekrarsız; satır sonu/boşluk anahtar kırpılır
    v.push(
        sm("sm ds ok", "service=ds")
            .req(
                "/api/ucli/service-models",
                "service=ds",
                json!({"now": 0.0}),
            )
            .set(
                "reqs",
                json!([
        {"path": "/api/ucli/service-models", "query": "service=ds", "now": 1000.0,
         "http": ok_models(&["zeta", "alpha", "alpha", "mid"])}]),
            ),
    );
    v.push(sm("sm an ok anthropic headers", "service=an").set("reqs", json!([
        {"path": "/api/ucli/service-models", "query": "service=an", "now": 1000.0, "http": ok_models(&["claude-x"])}])));
    v.push(sm("sm percent-decoded name", "service=%64s").set("reqs", json!([
        {"path": "/api/ucli/service-models", "query": "service=%64s", "now": 1000.0, "http": ok_models(&["m"])}])));
    v.push(sm("sm first of two", "service=ds&service=an").set("reqs", json!([
        {"path": "/api/ucli/service-models", "query": "service=ds&service=an", "now": 1000.0, "http": ok_models(&["m"])}])));
    // gövde biçimleri
    for (tag, body) in [
        (
            "array",
            json!([{"id": "a"}, {"id": ""}, {"id": 5}, "x", {"name": "q"}]).to_string(),
        ),
        ("data null", json!({"data": null}).to_string()),
        ("no data", json!({"x": 1}).to_string()),
        ("data dict", json!({"data": {"id": "a"}}).to_string()),
        ("not json", "<html>".to_string()),
        ("empty", String::new()),
        ("data scalar", json!({"data": 5}).to_string()),
    ] {
        v.push(sm(&format!("sm body {tag}"), "service=ds").set("reqs", json!([
            {"path": "/api/ucli/service-models", "query": "service=ds", "now": 1000.0, "http": {"body": body}}])));
    }
    // UA2: ağ hatası, önbellek, eski dolu liste korunur, yeniden deneme penceresi
    let steps = |list: Vec<(f64, Value)>| -> Value {
        Value::Array(list.into_iter().map(|(now, http)| {
            json!({"path": "/api/ucli/service-models", "query": "service=ds", "now": now, "http": http})
        }).collect())
    };
    v.push(sm("sm fail then retry window", "service=ds").set(
        "reqs",
        steps(vec![
            (1000.0, json!({"fail": true})),
            (1030.0, ok_models(&["a"])),
            (1061.0, ok_models(&["a"])),
            (1062.0, ok_models(&["b"])),
        ]),
    ));
    v.push(
        sm("sm success cached then stale fail keeps list", "service=ds").set(
            "reqs",
            steps(vec![
                (1000.0, ok_models(&["a", "b"])),
                (2000.0, json!({"fail": true})),
                (87500.0, json!({"fail": true})),
                (87501.0, ok_models(&["c"])),
                (87559.0, ok_models(&["d"])),
                (87561.0, ok_models(&["d"])),
            ]),
        ),
    );
    v.push(sm("sm ttl boundary", "service=ds").set(
        "reqs",
        steps(vec![
            (1000.0, ok_models(&["a"])),
            (87399.0, ok_models(&["b"])),
            (87400.0, ok_models(&["b"])),
        ]),
    ));
    v.push(
        sm("sm number byok", "service=ds")
            .set(
                "settings",
                json!({
        "ucli_services": [{"id": "ds", "endpoint": "https://api.ds.test/v1", "env": "DS_KEY"}],
        "byok": {"ucli": {"DS_KEY": 12345}}}),
            )
            .set("reqs", steps(vec![(1000.0, ok_models(&["a"]))])),
    );
    v.push(
        sm("sm blank byok", "service=ds")
            .set(
                "settings",
                json!({
        "ucli_services": [{"id": "ds", "endpoint": "https://api.ds.test/v1", "env": "DS_KEY"}],
        "byok": {"ucli": {"DS_KEY": "   "}}}),
            )
            .set("reqs", steps(vec![(1000.0, ok_models(&["a"]))])),
    );
    v.push(
        sm("sm byok not dict", "service=ds")
            .set(
                "settings",
                json!({
        "ucli_services": [{"id": "ds", "endpoint": "https://api.ds.test/v1", "env": "DS_KEY"}],
        "byok": {"ucli": "x"}}),
            )
            .set("reqs", steps(vec![(1000.0, ok_models(&["a"]))])),
    );

    // UA3: approvals GET
    let idx = json!({
        "rk_b": {"cwd": "/w", "session": "s1", "owner": "u1", "state": "done", "created_at": 12.5,
                 "result": {"answer": "x", "nested": [1, 2.0, null]}, "argv_resume": ["secret", "argv"]},
        "rk_a": {"cwd": "/w2", "session": "s2", "owner": "u2", "state": "suspended", "created_at": 7,
                 "argv_resume": ["--resume"]},
        "rk_c": "not a record",
        "rk_d": ["list"],
        "rk_e": {"state": "suspended"},
        "rk_f": {"owner": "u1", "state": "resuming", "created_at": null, "result": null},
        "../bad": {"owner": "u1", "state": "suspended"},
    });
    let cards = |v: V| -> V {
        v.file(&format!("{AP}/rk_a/pending/p1.json"), json!({"id": "a1", "status": "pending", "kind": "tool", "tool": "bash", "summary": "run ls", "created_at": 5.5, "expires_at": 2000})
            .to_string().into())
         .file(&format!("{AP}/rk_a/pending/p2.json"), json!({"id": "a2", "status": "pending", "expires_at": 500, "kind": null, "tool": 5, "summary": ["x"]}).to_string().into())
         .file(&format!("{AP}/rk_a/pending/p3.json"), json!({"id": "a3", "status": "resumed"}).to_string().into())
         .file(&format!("{AP}/rk_a/pending/p4.json"), json!({"id": "bad id!", "status": "pending"}).to_string().into())
         .file(&format!("{AP}/rk_a/pending/p5.json"), "{broken".into())
         .file(&format!("{AP}/rk_a/pending/p6.json"), json!({"id": "a6", "status": "pending", "expires_at": true}).to_string().into())
         .file(&format!("{AP}/rk_a/pending/p7.json"), json!({"id": "a7", "status": "pending", "expires_at": 1000.0}).to_string().into())
         .file(&format!("{AP}/rk_a/pending/p8.txt"), json!({"id": "a8", "status": "pending"}).to_string().into())
         .file(&format!("{AP}/rk_a/pending/p0.json"), json!({"id": "a0", "status": "pending", "expires_at": "soon"}).to_string().into())
         .file(&format!("{AP}/rk_e/pending/q.json"), json!({"id": "e1", "status": "pending"}).to_string().into())
    };
    let ap = |tag: &str| {
        cards(
            get(tag, "/api/ucli/approvals", "")
                .file(&format!("{AP}/index.json"), idx.to_string().into()),
        )
        .set(
            "reqs",
            json!([{"path": "/api/ucli/approvals", "query": "", "now": 1000.0}]),
        )
    };
    v.push(ap("ap legacy sees all"));
    let mut a = ap("ap admin");
    a.spec["reqs"][0]["principal"] = json!({"uid": "boss", "kind": "human", "roles": ["admin"]});
    v.push(a);
    let mut a = ap("ap user u1");
    a.spec["reqs"][0]["principal"] = json!({"uid": "u1", "kind": "human", "roles": ["user"]});
    v.push(a);
    let mut a = ap("ap user u2 sees pending");
    a.spec["reqs"][0]["principal"] = json!({"uid": "u2", "kind": "human", "roles": []});
    v.push(a);
    let mut a = ap("ap user nobody");
    a.spec["reqs"][0]["principal"] = json!({"uid": "", "kind": "human", "roles": []});
    v.push(a);
    v.push(get("ap no index", "/api/ucli/approvals", ""));
    for (tag, content) in [
        ("empty obj", "{}"),
        ("array", "[1]"),
        ("corrupt", "{oops"),
        ("empty file", ""),
        ("string", "\"x\""),
        (
            "dup keys last wins",
            r#"{"k":{"state":"done","owner":"a"},"j":{"state":"done"},"k":{"state":"expired","owner":"b"}}"#,
        ),
        ("nan", r#"{"k":{"state":"done","created_at":NaN}}"#),
        ("unicode", r#"{"ké":{"cwd":"/ç","state":"done"}}"#),
        ("deep", &format!("{}1{}", "[".repeat(600), "]".repeat(600))),
    ] {
        v.push(
            get(&format!("ap index {tag}"), "/api/ucli/approvals", "")
                .file(&format!("{AP}/index.json"), content.into()),
        );
    }
    v.push(
        get("ap index is dir", "/api/ucli/approvals", "")
            .set("dirs", json!([format!("{AP}/index.json")])),
    );

    // UA7: checks GET
    let reg = "@STATE@/ucli_checks/owner.json";
    let good = json!({"check": [{"name": "unit", "argv": ["python3", "-m", "unittest"], "cwd": "x"},
                                {"name": "lint_2", "argv": ["ruff", "check"], "network": "host"}]});
    v.push(get("ck none", "/api/ucli/checks", ""));
    v.push(
        get("ck good", "/api/ucli/checks", "")
            .file(reg, good.to_string().into())
            .mode(reg, 0o600),
    );
    v.push(
        get("ck good empty list", "/api/ucli/checks", "")
            .file(reg, json!({"check": []}).to_string().into())
            .mode(reg, 0o600),
    );
    v.push(
        get("ck mode 644", "/api/ucli/checks", "")
            .file(reg, good.to_string().into())
            .mode(reg, 0o644),
    );
    v.push(
        get("ck mode 640", "/api/ucli/checks", "")
            .file(reg, good.to_string().into())
            .mode(reg, 0o640),
    );
    v.push(
        get("ck mode 400", "/api/ucli/checks", "")
            .file(reg, good.to_string().into())
            .mode(reg, 0o400),
    );
    for (tag, content) in [
        ("not json", "{x".to_string()),
        ("array root", "[]".to_string()),
        ("check not list", json!({"check": {}}).to_string()),
        ("bad name", json!({"check": [{"name": "Bad", "argv": ["a"]}]}).to_string()),
        ("name missing", json!({"check": [{"argv": ["a"]}]}).to_string()),
        ("dup name", json!({"check": [{"name": "a", "argv": ["x"]}, {"name": "a", "argv": ["y"]}]}).to_string()),
        ("argv empty", json!({"check": [{"name": "a", "argv": []}]}).to_string()),
        ("argv empty str", json!({"check": [{"name": "a", "argv": ["x", ""]}]}).to_string()),
        ("argv non str", json!({"check": [{"name": "a", "argv": ["x", 1]}]}).to_string()),
        ("item not dict", json!({"check": ["a"]}).to_string()),
        ("201 checks", json!({"check": (0..201).map(|i| json!({"name": format!("c{i}"), "argv": ["x"]})).collect::<Vec<_>>()}).to_string()),
        ("200 checks", json!({"check": (0..200).map(|i| json!({"name": format!("c{i}"), "argv": ["x"]})).collect::<Vec<_>>()}).to_string()),
        ("too big", format!("{{\"check\": [], \"pad\": \"{}\"}}", "a".repeat(262_200))),
        ("empty file", String::new()),
        ("bom", format!("\u{feff}{}", good)),
        ("dup keys", r#"{"check": [], "check": [{"name":"z","argv":["q"]}]}"#.to_string()),
    ] {
        v.push(get(&format!("ck {tag}"), "/api/ucli/checks", "").file(reg, content.into()).mode(reg, 0o600));
    }
    v.push(
        get("ck non-utf8", "/api/ucli/checks", "")
            .set("bytes", json!({reg: "7b22636865636b223a5b5d2cff7d"}))
            .mode(reg, 0o600),
    );
    v.push(
        get("ck symlink", "/api/ucli/checks", "")
            .file("@STATE@/real_reg.json", good.to_string().into())
            .mode("@STATE@/real_reg.json", 0o600)
            .set("links", json!({reg: "@STATE@/real_reg.json"})),
    );
    v.push(get("ck is dir", "/api/ucli/checks", "").set("dirs", json!([reg])));
    v.push(
        get(
            "ck host param ignored here",
            "/api/ucli/checks",
            "host=local",
        )
        .file(reg, good.to_string().into())
        .mode(reg, 0o600),
    );

    // UA9: checks-mode GET
    let inst = |extra: Value| -> Value {
        let mut i = json!({"cwd": CWD, "cli": "ucli"});
        for (k, v) in extra.as_object().unwrap() {
            i[k] = v.clone();
        }
        i
    };
    let mf = |name: &str| format!("@SD:{CWD}@/{name}.checks.json");
    let cm = |tag: &str, name: &str, inst_v: Value| {
        get(tag, "/api/ucli/checks-mode", &format!("name={name}"))
            .set("instances", json!({name: inst_v}))
    };
    v.push(get("cm no name", "/api/ucli/checks-mode", ""));
    v.push(get(
        "cm unknown instance",
        "/api/ucli/checks-mode",
        "name=zz",
    ));
    v.push(cm("cm no cli_opts", "a1", inst(json!({}))));
    v.push(cm("cm cli_opts empty", "a1", inst(json!({"cli_opts": {}}))));
    v.push(cm(
        "cm ucli_checks empty",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": {}}})),
    ));
    v.push(cm(
        "cm ucli_checks null",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": null}})),
    ));
    v.push(cm(
        "cm ucli_checks false",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": false}})),
    ));
    v.push(cm(
        "cm enabled default max",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": {"x": 1}}})),
    ));
    v.push(cm(
        "cm enabled max full",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": {"max": "full"}}})),
    ));
    v.push(cm(
        "cm enabled mode field",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": {"mode": "restricted"}}})),
    ));
    v.push(cm(
        "cm max number",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": {"max": 5}}})),
    ));
    v.push(cm(
        "cm max list",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": {"max": ["x", 1]}}})),
    ));
    v.push(cm(
        "cm max empty falls to mode",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": {"max": "", "mode": "m"}}})),
    ));
    v.push(cm(
        "cm cli_opts string raises",
        "a1",
        inst(json!({"cli_opts": "x"})),
    ));
    v.push(cm(
        "cm cli_opts list raises",
        "a1",
        inst(json!({"cli_opts": [1]})),
    ));
    v.push(cm(
        "cm ucli_checks string raises",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": "x"}})),
    ));
    v.push(cm(
        "cm ucli_checks list raises",
        "a1",
        inst(json!({"cli_opts": {"ucli_checks": [1]}})),
    ));
    v.push(cm("cm record is list", "a1", json!([1])));
    v.push(cm("cm record empty list", "a1", json!([])));
    v.push(cm("cm record string raises", "a1", json!("x")));
    v.push(cm(
        "cm cwd missing",
        "a1",
        json!({"cli_opts": {"ucli_checks": {"max": "full"}}}),
    ));
    v.push(cm(
        "cm cwd number",
        "a1",
        inst(json!({"cwd": 5, "cli_opts": {"ucli_checks": {"max": "full"}}})),
    ));
    let en = inst(json!({"cli_opts": {"ucli_checks": {"max": "full"}}}));
    for (tag, content) in [
        (
            "mode ok",
            json!({"v": 1, "mode": "full", "seq": 9}).to_string(),
        ),
        (
            "mode restricted",
            json!({"mode": "restricted", "seq": 2}).to_string(),
        ),
        ("mode off", json!({"mode": "off", "seq": 4}).to_string()),
        (
            "mode unknown",
            json!({"mode": "weird", "seq": 4}).to_string(),
        ),
        ("mode missing", json!({"seq": 3}).to_string()),
        ("mode empty", json!({"mode": "", "seq": 3}).to_string()),
        ("mode number", json!({"mode": 1, "seq": 3}).to_string()),
        ("seq missing", json!({"mode": "full"}).to_string()),
        ("seq str", json!({"mode": "full", "seq": "7"}).to_string()),
        (
            "seq str spaces",
            json!({"mode": "full", "seq": " 7 "}).to_string(),
        ),
        (
            "seq str underscore",
            json!({"mode": "full", "seq": "1_0"}).to_string(),
        ),
        (
            "seq str bad",
            json!({"mode": "full", "seq": "x"}).to_string(),
        ),
        ("seq float", json!({"mode": "full", "seq": 3.9}).to_string()),
        (
            "seq neg float",
            json!({"mode": "full", "seq": -0.5}).to_string(),
        ),
        ("seq big float", r#"{"mode":"full","seq":1e30}"#.to_string()),
        (
            "seq big int",
            r#"{"mode":"full","seq":123456789012345678901234567890}"#.to_string(),
        ),
        (
            "seq inf raises",
            r#"{"mode":"full","seq":Infinity}"#.to_string(),
        ),
        ("seq nan", r#"{"mode":"full","seq":NaN}"#.to_string()),
        ("seq true", json!({"mode": "full", "seq": true}).to_string()),
        (
            "seq false",
            json!({"mode": "full", "seq": false}).to_string(),
        ),
        ("seq null", json!({"mode": "full", "seq": null}).to_string()),
        ("seq list", json!({"mode": "full", "seq": [1]}).to_string()),
        (
            "seq obj",
            json!({"mode": "full", "seq": {"a": 1}}).to_string(),
        ),
        (
            "seq empty list",
            json!({"mode": "full", "seq": []}).to_string(),
        ),
        ("file not json", "{x".to_string()),
        ("file empty", String::new()),
        ("file array raises", "[1]".to_string()),
        ("file string raises", "\"x\"".to_string()),
        ("file number raises", "5".to_string()),
        ("file null raises", "null".to_string()),
    ] {
        v.push(cm(&format!("cm {tag}"), "a1", en.clone()).file(&mf("a1"), content.into()));
    }
    v.push(
        cm("cm file non-utf8", "a1", en.clone())
            .set("bytes", json!({mf("a1"): "7b226d6f6465223a22ff227d"})),
    );
    v.push(cm("cm file is dir", "a1", en.clone()).set("dirs", json!([mf("a1")])));
    v.push(cm("cm invalid name has space", "a b", en.clone()).file(
        &mf("a b"),
        json!({"mode": "full", "seq": 2}).to_string().into(),
    ));
    v.push(cm("cm invalid name dotdot", "../x", en.clone()));
    v.push(cm("cm invalid name leading dot", ".hid", en.clone()).file(
        &mf(".hid"),
        json!({"mode": "full", "seq": 2}).to_string().into(),
    ));
    v.push(cm("cm name 64 chars", &"a".repeat(64), en.clone()).file(
        &mf(&"a".repeat(64)),
        json!({"mode": "restricted", "seq": 2}).to_string().into(),
    ));
    v.push(cm("cm name 65 chars", &"a".repeat(65), en.clone()).file(
        &mf(&"a".repeat(65)),
        json!({"mode": "restricted", "seq": 2}).to_string().into(),
    ));
    v.push(cm("cm host param ignored", "a1", en.clone()).set(
        "reqs",
        json!([{"path": "/api/ucli/checks-mode", "query": "name=a1&host=local"}]),
    ));

    // instructions-check
    let ic = |tag: &str, q: &str| get(tag, "/api/ucli/instructions-check", q);
    v.push(ic("ic no cwd", ""));
    v.push(ic("ic relative", "cwd=work"));
    v.push(ic("ic nul", "cwd=%2Ftmp%00x"));
    v.push(ic("ic missing dir", "cwd=%2Fnonexistent%2Fzz"));
    v.push(ic("ic empty dir", &format!("cwd={CWD}")).set("dirs", json!([CWD])));
    v.push(
        ic("ic both", &format!("cwd={CWD}"))
            .file(&format!("{CWD}/AGENTS.md"), "a".repeat(100).into())
            .file(&format!("{CWD}/CLAUDE.md"), "b".repeat(40_960).into()),
    );
    v.push(
        ic("ic over by one", &format!("cwd={CWD}"))
            .file(&format!("{CWD}/CLAUDE.md"), "b".repeat(40_961).into()),
    );
    v.push(
        ic("ic only claude", &format!("cwd={CWD}")).file(&format!("{CWD}/CLAUDE.md"), "".into()),
    );
    v.push(
        ic("ic claude is dir", &format!("cwd={CWD}"))
            .set("dirs", json!([format!("{CWD}/CLAUDE.md")])),
    );
    v.push(
        ic("ic symlink outside", &format!("cwd={CWD}"))
            .file("@ROOT@/outside.md", "z".repeat(10).into())
            .set(
                "links",
                json!({format!("{CWD}/CLAUDE.md"): "@ROOT@/outside.md"}),
            ),
    );
    v.push(
        ic("ic symlink inside", &format!("cwd={CWD}"))
            .file(&format!("{CWD}/AGENTS.md"), "a".repeat(7).into())
            .set("links", json!({format!("{CWD}/CLAUDE.md"): "AGENTS.md"})),
    );
    v.push(
        ic("ic cwd symlink", "cwd=@ROOT@/lnk")
            .file(&format!("{CWD}/AGENTS.md"), "a".repeat(9).into())
            .set("links", json!({"@ROOT@/lnk": CWD})),
    );
    v.push(
        ic("ic trailing slash", &format!("cwd={CWD}/"))
            .file(&format!("{CWD}/AGENTS.md"), "a".repeat(9).into()),
    );
    v.push(
        ic("ic dotdot", &format!("cwd={CWD}/../work"))
            .file(&format!("{CWD}/AGENTS.md"), "a".repeat(9).into()),
    );
    v.push(ic("ic cwd is file", &format!("cwd={CWD}/f")).file(&format!("{CWD}/f"), "x".into()));

    // IO1
    v.push(get("io providers", "/api/io/providers", ""));
    v.push(get("io providers extra query", "/api/io/providers", "x=1"));
    // IO2: sessions
    let ios = |tag: &str, q: &str| get(tag, "/api/io/sessions", q);
    v.push(ios("io s no params", ""));
    v.push(ios("io s unknown provider", "provider=zz&cwd=@ROOT@/work"));
    v.push(ios(
        "io s provider quote",
        "provider=it%27s&cwd=@ROOT@/work",
    ));
    v.push(ios(
        "io s provider both quotes",
        "provider=a%27b%22c&cwd=@ROOT@/work",
    ));
    v.push(ios(
        "io s provider unicode",
        "provider=%C3%A7&cwd=@ROOT@/work",
    ));
    v.push(ios("io s provider case", "provider=UCLI&cwd=@ROOT@/work"));
    v.push(ios("io s no cwd", "provider=ucli"));
    v.push(ios("io s cwd not dir", "provider=ucli&cwd=@ROOT@/nope"));
    v.push(
        ios("io s cwd is file", &format!("provider=ucli&cwd={CWD}/f"))
            .file(&format!("{CWD}/f"), "x".into()),
    );
    v.push(ios("io s cwd blank", "provider=ucli&cwd=%20%20"));
    // göreli yol süreç dizinine göre çözülür (iki süreçte farklı): yalnız var olmayan göreli ad karşılaştırılır
    v.push(ios(
        "io s cwd relative",
        "provider=ucli&cwd=no_such_rel_dir",
    ));
    v.push(ios("io s cwd nul", "provider=ucli&cwd=a%00b"));
    v.push(ios("io s cwd quote", "provider=ucli&cwd=%27x%22"));
    v.push(ios("io s empty dir", "provider=ucli&cwd=@ROOT@/work").set("dirs", json!([CH])));
    v.push(ios("io s cwd padded", "provider=ucli&cwd=%20@ROOT@/work%20").set("dirs", json!([CH])));
    v.push(
        ios("io s cwd dotdot", "provider=ucli&cwd=@ROOT@/work/../work")
            .file(&format!("{CH}/a.jsonl"), "".into()),
    );
    let mut sess = ios("io s ordered", "provider=ucli&cwd=@ROOT@/work");
    for (n, t) in [("old", 100u64), ("newest", 300), ("mid", 200), ("a.b", 250)] {
        sess = sess.file(&format!("{CH}/{n}.jsonl"), "".into());
        sess.spec["mtimes"][format!("{CH}/{n}.jsonl")] = json!(t);
    }
    sess = sess
        .file(&format!("{CH}/.hidden.jsonl"), "".into())
        .file(&format!("{CH}/x.json"), "".into())
        .file(&format!("{CH}/x.jsonl.bak"), "".into())
        .file(&format!("{CH}/status.json"), "".into())
        .set("dirs", json!([format!("{CH}/d.jsonl")]));
    v.push(sess);
    // iki dizin: yeni (state-dir açık) + eski; aynı ad yalnız en yenisi bir kez
    let mut two = ios("io s two dirs dedupe", "provider=ucli&cwd=@ROOT@/work")
        .set("settings", json!({"ucli_limits": {"state_dir": "on"}}))
        .file(&format!("@SD:{CWD}@/dup.jsonl"), "".into())
        .file(&format!("@SD:{CWD}@/only_new.jsonl"), "".into())
        .file(&format!("{CH}/dup.jsonl"), "".into())
        .file(&format!("{CH}/only_old.jsonl"), "".into());
    for (p, t) in [
        (format!("@SD:{CWD}@/dup.jsonl"), 500u64),
        (format!("@SD:{CWD}@/only_new.jsonl"), 100),
        (format!("{CH}/dup.jsonl"), 900),
        (format!("{CH}/only_old.jsonl"), 50),
    ] {
        two.spec["mtimes"][p] = json!(t);
    }
    v.push(two);
    let mut newdir = ios(
        "io s new dir exists even when setting off",
        "provider=ucli&cwd=@ROOT@/work",
    )
    .file(&format!("@SD:{CWD}@/n.jsonl"), "".into())
    .file(&format!("{CH}/o.jsonl"), "".into());
    newdir.spec["mtimes"][format!("@SD:{CWD}@/n.jsonl")] = json!(10);
    newdir.spec["mtimes"][format!("{CH}/o.jsonl")] = json!(20);
    v.push(newdir);
    v.push(
        ios(
            "io s broken symlink raises",
            "provider=ucli&cwd=@ROOT@/work",
        )
        .file(&format!("{CH}/ok.jsonl"), "".into())
        .set("links", json!({format!("{CH}/b.jsonl"): "@ROOT@/missing"})),
    );
    v.push(
        ios("io s symlinked jsonl", "provider=ucli&cwd=@ROOT@/work")
            .file("@ROOT@/elsewhere.txt", "".into())
            .set(
                "links",
                json!({format!("{CH}/l.jsonl"): "@ROOT@/elsewhere.txt"}),
            ),
    );
    v.push(
        ios("io s unicode name", "provider=ucli&cwd=@ROOT@/work")
            .file(&format!("{CH}/çay.jsonl"), "".into()),
    );
    v.push(
        ios("io s chat is a file", "provider=ucli&cwd=@ROOT@/work")
            .file(&format!("{CWD}/.ucli/chat"), "".into()),
    );

    // IO3: history
    let ioh = |tag: &str, q: &str| get(tag, "/api/io/history", q);
    let hq = |s: &str| format!("provider=ucli&cwd=@ROOT@/work&session={s}");
    v.push(ioh("io h no params", ""));
    v.push(ioh(
        "io h unknown provider",
        "provider=x&cwd=@ROOT@/work&session=a",
    ));
    v.push(ioh(
        "io h bad cwd",
        "provider=ucli&cwd=@ROOT@/nope&session=a",
    ));
    v.push(ioh("io h no session", &hq("")));
    v.push(ioh("io h missing session", &hq("nope")).set("dirs", json!([CH])));
    v.push(ioh("io h ok", &hq("s1")).file(
        &format!("{CH}/s1.jsonl"),
        json!(lines(&[
            ("user", "merhaba ç"),
            ("assistant", "selam"),
            ("user", "q")
        ])),
    ));
    v.push(
        ioh("io h padded session", &hq("%20s1%20"))
            .file(&format!("{CH}/s1.jsonl"), json!(lines(&[("user", "a")]))),
    );
    v.push(ioh("io h schema header", &hq("s1")).file(
        &format!("{CH}/s1.jsonl"),
        json!(format!(
            "{{\"ucli_session_schema_version\":1}}\n{}",
            lines(&[("user", "a")])
        )),
    ));
    v.push(ioh("io h corrupt middle", &hq("s1")).file(
        &format!("{CH}/s1.jsonl"),
        json!(format!(
            "{}{{broken\n{}",
            lines(&[("user", "a")]),
            lines(&[("assistant", "b")])
        )),
    ));
    v.push(ioh("io h truncated last", &hq("s1")).file(
        &format!("{CH}/s1.jsonl"),
        json!(format!("{}{{\"role\": \"assis", lines(&[("user", "a")]))),
    ));
    v.push(ioh("io h truncated last with newline", &hq("s1")).file(
        &format!("{CH}/s1.jsonl"),
        json!(format!("{}{{\"role\": \"assis\n", lines(&[("user", "a")]))),
    ));
    v.push(ioh("io h role without content", &hq("s1")).file(
        &format!("{CH}/s1.jsonl"),
        json!(format!(
            "{}{{\"role\":\"user\"}}\n",
            lines(&[("user", "a")])
        )),
    ));
    v.push(ioh("io h non-dict lines", &hq("s1")).file(
        &format!("{CH}/s1.jsonl"),
        json!(format!(
            "[1]\n\"x\"\n5\nnull\n\n   \n{}",
            lines(&[("user", "a")])
        )),
    ));
    v.push(ioh("io h odd content types", &hq("s1")).file(&format!("{CH}/s1.jsonl"),
        json!("{\"role\":\"user\",\"content\":null}\n{\"role\":5,\"content\":[1,{\"a\":2.5}]}\n{\"role\":\"assistant\",\"content\":12345678901234567890}\n")));
    v.push(ioh("io h crlf", &hq("s1")).file(&format!("{CH}/s1.jsonl"),
        json!("{\"role\":\"user\",\"content\":\"a\"}\r\n{\"role\":\"assistant\",\"content\":\"b\"}\r\n")));
    v.push(ioh("io h session slash", &hq("a%2Fb")));
    v.push(ioh(
        "io h session dotdot escape",
        &hq("..%2F..%2F..%2Fetc%2Fpasswd"),
    ));
    v.push(ioh("io h session dotdot only", &hq("..")));
    v.push(ioh("io h session nul", &hq("a%00b")));
    v.push(ioh("io h session is dir", &hq("d")).set("dirs", json!([format!("{CH}/d.jsonl")])));
    v.push(ioh("io h non-utf8 file", &hq("s1")).set("bytes", json!({format!("{CH}/s1.jsonl"): "7b22726f6c65223a2275736572222c22636f6e74656e74223a22ff227d0a"})));
    v.push(
        ioh(
            "io h escape via cwd dotdot",
            "provider=ucli&cwd=@ROOT@/work/..&session=x",
        )
        .set("dirs", json!([format!("{CWD}/../.ucli/chat")])),
    );
    v.push(
        ioh("io h new dir preferred", &hq("s1"))
            .set("settings", json!({"ucli_limits": {"state_dir": "1"}}))
            .file(
                &format!("@SD:{CWD}@/s1.jsonl"),
                json!(lines(&[("user", "new")])),
            )
            .file(&format!("{CH}/s1.jsonl"), json!(lines(&[("user", "old")]))),
    );
    v.push(
        ioh("io h old fallback", &hq("s1"))
            .set("settings", json!({"ucli_limits": {"state_dir": "1"}}))
            .file(&format!("{CH}/s1.jsonl"), json!(lines(&[("user", "old")]))),
    );
    v.extend(slice2_vectors());
    v
}

fn run_vector(v: &V) -> Result<(), String> {
    let e = Env::new();
    let spec: Value = serde_json::from_str(&e.fill(&v.spec.to_string())).unwrap();
    e.materialize(&spec);
    let want = oracle(&e, &spec);
    let got = rust_side(&e, &spec);
    if std::env::var_os("COPS_DUMP").is_some() {
        eprintln!("{}: {want:?}", v.tag);
    }
    if got == want {
        return Ok(());
    }
    // temizlenmiş çıktı: kök yolu yerine @ROOT@
    let root = e.root.to_string_lossy().into_owned();
    Err(format!(
        "{}:\n  rust   {:?}\n  python {:?}",
        v.tag,
        got.iter()
            .map(|x| format!("{x:?}").replace(&root, "@ROOT@"))
            .collect::<Vec<_>>(),
        want.iter()
            .map(|x| format!("{x:?}").replace(&root, "@ROOT@"))
            .collect::<Vec<_>>()
    ))
}

#[test]
fn read_endpoints_match_python() {
    let all = vectors();
    let n = all.len();
    // her vektör kendi geçici ortamında bir Python süreci: sekiz iş parçacığında koş
    let next = std::sync::atomic::AtomicUsize::new(0);
    let bad: Vec<String> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                sc.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        let Some(v) = all.get(i) else { break };
                        if let Err(e) = run_vector(v) {
                            out.push(e);
                        }
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    assert!(
        bad.is_empty(),
        "{} / {n} vektör ayrıştı:\n{}",
        bad.len(),
        bad.join("\n")
    );
    assert!(n >= 250, "vektör sayısı {n}"); // freshness vektörleri silindi (270 -> 253)
}

fn one(v: V) -> (u16, String) {
    let e = Env::new();
    let spec: Value = serde_json::from_str(&e.fill(&v.spec.to_string())).unwrap();
    e.materialize(&spec);
    let (s, b, _) = oracle(&e, &spec).remove(0).unwrap();
    (s, b)
}

/// Kehanetin kendisinin anlamlı olduğunu sabitler (Python tarafı değişirse sessizce her şey aynı yanıta düşmesin) ve
/// Rust'ın bağımsız yanıtını gerçek Python gövdeleriyle karşılaştırır.
#[test]
fn oracle_pins_python_behaviour() {
    let (s, b) = one(get("x", "/api/io/providers", ""));
    assert_eq!(s, 200);
    assert!(b.starts_with(
        r#"{"ok": true, "providers": {"ucli": {"fields": [{"key": "model", "label": "Model""#
    ));
    let (s, b) = one(get("x", "/api/io/sessions", "provider=zz&cwd=/tmp"));
    assert_eq!(
        (s, b.as_str()),
        (
            200,
            r#"{"ok": false, "error": "bilinmeyen provider: 'zz'"}"#
        )
    );
    let (s, b) = one(get("x", "/api/ucli/checks", ""));
    assert_eq!(s, 200);
    assert!(
        b.starts_with(
            r#"{"ok": true, "checks": [], "error": "", "templates": {"claudeops unittest""#
        ),
        "{b}"
    );
    let (s, b) = one(get("x", "/api/ucli/checks-mode", "name=zz"));
    assert_eq!((s, b.as_str()), (200, r#"{"ok": true, "enabled": false}"#));
    let (s, b) = one(get("x", "/api/ucli/service-models", "service=evren"));
    assert_eq!(
        (s, b.as_str()),
        (200, r#"{"ok": true, "service": "evren", "models": []}"#)
    );
}

/// API anahtarı hiçbir yanıta girmez; giden istekte yalnız başlıkta (URL'de değil).
#[test]
fn api_key_stays_in_header_only() {
    let e = Env::new();
    let spec = json!({"reqs": [{"path": "/api/ucli/service-models", "query": "service=ds", "now": 1000.0,
        "http": ok_models(&["m1"])}], "settings": svc_settings(), "files": {}});
    e.materialize(&spec);
    let got = rust_side(&e, &spec);
    let (s, body, calls) = got[0].clone().unwrap();
    assert_eq!(s, 200);
    assert!(!body.contains("sk-ds-secret"), "{body}");
    let call = calls[0].to_string();
    assert!(call.contains("sk-ds-secret"), "{call}");
    assert!(!calls[0]["url"].as_str().unwrap().contains("secret"));
    // BYOK değeri ayardan hiçbir diğer uçtan sızmaz
    let leak = rust_side(
        &e,
        &json!({"reqs": [{"path": "/api/ucli/checks", "query": ""}, {"path": "/api/ucli/approvals", "query": ""},
            {"path": "/api/io/providers", "query": ""}]}),
    );
    for r in leak {
        assert!(!r.unwrap().1.contains("secret"));
    }
}

#[test]
fn unknown_path_falls_through() {
    let e = Env::new();
    let net = Arc::new(FakeNet::default());
    let env = rust_env(&e, &net, &json!({}));
    for p in [
        "/api/ucli/metrics/x",
        "/api/ucli/compare/x",
        "/api/io/ask",
        "/api/ucli/ask",
        "/api/ucli/service-models/x",
        "",
    ] {
        assert!(
            dispatch_get(&Ctx { env: &env }, p, "", &Viewer::all()).is_none(),
            "{p}"
        );
    }
    for p in cops_ep_ucli::GET_PATHS {
        assert!(
            dispatch_get(&Ctx { env: &env }, p, "", &Viewer::all()).is_some(),
            "{p}"
        );
    }
}

// -- dilim 2: metrics, metrics/sessions, compare, freshness -----------------------------------------------------------

const HOME_USAGE: &str = "@ROOT@/home/.claude/claudeops/ucli_usage";
const OWN_USAGE: &str = "@STATE@/ucli_usage";

fn mrow(s: &str, ts: f64, rss: i64, cpu: f64, ior: i64, iow: i64, procs: i64) -> Value {
    json!([s, ts, rss, cpu, ior, iow, procs, null])
}

fn base_metrics() -> Value {
    json!([
        mrow("a", 10.0, 100, 1.5, 1000, 500, 2),
        mrow("a", 20.0, 300, 2.25, 1500, 700, 3),
        mrow("a", 30.0, 200, 0.5, 2500, 900, 3),
        mrow("b", 15.0, 50, 10.0, 10, 10, 1),
        mrow("b", 25.0, 60, 20.0, 40, 30, 1),
        ["c", 5.0, null, null, null, null, 1, 4096]
    ])
}

fn rec(items: &[Value]) -> String {
    items.iter().map(|v| v.to_string() + "\n").collect()
}

fn usage_file(model: &str, reqs: &[(f64, f64, i64, i64)]) -> String {
    let mut items = vec![json!({"event": "task_start", "model": model})];
    for (t, secs, inp, out) in reqs {
        items.push(json!({"event": "request", "t": t, "seconds": secs,
            "usage": {"input_tokens": inp, "output_tokens": out, "cache_read_input_tokens": 7, "cache_creation_input_tokens": 3}}));
    }
    rec(&items)
}

fn slice2_vectors() -> Vec<V> {
    let mut v: Vec<V> = Vec::new();
    let m = |tag: &str, q: &str| get(tag, "/api/ucli/metrics", q).set("metrics", base_metrics());
    // UA11 metrics
    v.push(get("mt no name", "/api/ucli/metrics", ""));
    v.push(get("mt no db", "/api/ucli/metrics", "name=a"));
    v.push(m("mt a", "name=a"));
    v.push(m("mt missing name", "name=zz"));
    v.push(m("mt since", "name=a&since=20"));
    v.push(m("mt since float", "name=a&since=20.5"));
    v.push(m("mt since text", "name=a&since=abc"));
    v.push(m("mt since nan", "name=a&since=nan"));
    v.push(m("mt since inf", "name=a&since=inf"));
    v.push(m("mt since -inf", "name=a&since=-inf"));
    v.push(m("mt since underscore", "name=a&since=1_0"));
    v.push(m("mt since space", "name=a&since=%2015%20"));
    v.push(m("mt since exp", "name=a&since=1e1"));
    v.push(m("mt since empty", "name=a&since="));
    v.push(m("mt limit 2", "name=a&limit=2"));
    v.push(m("mt limit 0", "name=a&limit=0"));
    v.push(m("mt limit neg", "name=a&limit=-5"));
    v.push(m("mt limit big", "name=a&limit=99999999999999999999999"));
    v.push(m(
        "mt limit neg big",
        "name=a&limit=-99999999999999999999999",
    ));
    v.push(m("mt limit float", "name=a&limit=5.0"));
    v.push(m("mt limit text", "name=a&limit=x"));
    v.push(m("mt limit space", "name=a&limit=%203%20"));
    v.push(m("mt limit underscore", "name=a&limit=1_0"));
    v.push(m("mt limit empty", "name=a&limit="));
    v.push(m("mt b", "name=b"));
    v.push(m("mt nulls", "name=c"));
    v.push(m("mt since after all", "name=a&since=999"));
    v.push(m("mt both bad", "name=a&since=x&limit=y"));
    v.push(get("mt io decreasing", "/api/ucli/metrics", "name=d").set(
        "metrics",
        json!([
            mrow("d", 1.0, 10, 1.0, 900, 900, 1),
            mrow("d", 2.0, 20, 2.0, 100, 100, 1)
        ]),
    ));
    v.push(
        get("mt non-ascii", "/api/ucli/metrics", "name=%C3%A7%C4%B1k").set(
            "metrics",
            json!([
                mrow("çık", 1.0, 5, 0.333, 1, 1, 1),
                mrow("çık", 2.0, 7, 0.666, 2, 2, 1)
            ]),
        ),
    );
    v.push(get("mt cpu rounding", "/api/ucli/metrics", "name=r").set(
        "metrics",
        json!([
            mrow("r", 1.0, 1, 0.125, 0, 0, 1),
            mrow("r", 2.0, 1, 0.375, 0, 0, 1),
            mrow("r", 3.0, 1, 0.1, 0, 0, 1)
        ]),
    ));
    v.push(get("mt empty db", "/api/ucli/metrics", "name=a").set("metrics_empty_db", json!(true)));
    v.push(
        get("mt garbage db", "/api/ucli/metrics", "name=a").set("metrics_garbage_db", json!(true)),
    );
    v.push(get("mts no db", "/api/ucli/metrics/sessions", ""));
    v.push(get("mts", "/api/ucli/metrics/sessions", "").set("metrics", base_metrics()));
    v.push(
        get("mts empty db", "/api/ucli/metrics/sessions", "").set("metrics_empty_db", json!(true)),
    );
    v.push(
        get("mts garbage db", "/api/ucli/metrics/sessions", "")
            .set("metrics_garbage_db", json!(true)),
    );

    // UA12 compare
    let cp = |tag: &str, q: &str| get(tag, "/api/ucli/compare", q);
    let two = || {
        cp("x", "")
            .file(
                &format!("{HOME_USAGE}/s1.jsonl"),
                json!(usage_file(
                    "claude-opus-5-5",
                    &[(1_000_000.0, 1.5, 1000, 200), (1_120_000.0, 2.5, 3000, 400)]
                )),
            )
            .file(
                &format!("{HOME_USAGE}/s2.jsonl"),
                json!(usage_file(
                    "claude-sonnet-5-5",
                    &[(2_000_000.0, 0.5, 500, 50)]
                )),
            )
    };
    v.push(cp("cmp empty", ""));
    v.push(cp("cmp since bad", "since=abc"));
    v.push(cp("cmp since nan", "since=nan"));
    let t = |mut x: V, tag: &str| {
        x.tag = tag.into();
        x
    };
    v.push(t(two(), "cmp two claude"));
    v.push(t(
        two().set(
            "metrics",
            json!([
                mrow("s1", 1.0, 100, 2.0, 10, 10, 1),
                mrow("s1", 2.0, 300, 4.0, 30, 20, 1),
                mrow("s2", 1.0, 50, 1.0, 1, 1, 1)
            ]),
        ),
        "cmp with res",
    ));
    v.push(t(
        two().set(
            "metrics",
            json!([
                mrow("s1", 1.0, 100, 2.0, 10, 10, 1),
                mrow("clionly", 5.0, 80, 3.0, 5, 5, 2),
                mrow("clionly", 9.0, 90, 4.0, 9, 9, 2)
            ]),
        ),
        "cmp cli only",
    ));
    v.push(t(
        two()
            .set("metrics", json!([mrow("clionly", 5.0, 80, 3.0, 5, 5, 2)]))
            .req("/api/ucli/compare", "since=6", json!({})),
        "cmp cli since",
    ));
    v.push(t(two().file(&format!("{HOME_USAGE}/other/e1.jsonl"), json!(rec(&[json!({"event":"task_start","model":"glm-5"}), json!({"event":"request","t":5000,"seconds":0.25,"usage":{"prompt_tokens":10,"completion_tokens":5,"cached_tokens":2}})]))), "cmp other"));
    v.push(t(
        two()
            .file(
                &format!("{OWN_USAGE}/s3.jsonl"),
                json!(usage_file("claude-opus-5-5", &[(9_000_000.0, 1.0, 10, 10)])),
            )
            .file(
                &format!("{OWN_USAGE}/other/e2.jsonl"),
                json!(rec(&[
                    json!({"event":"request","t":1,"seconds":1,"usage":{"output_tokens":9}})
                ])),
            ),
        "cmp own dir",
    ));
    v.push(t(
        two().file(
            &format!("{OWN_USAGE}/s1.jsonl"),
            json!(usage_file("claude-opus-5-5", &[(9_000_000.0, 1.0, 10, 10)])),
        ),
        "cmp same name both dirs",
    ));
    v.push(t(
        two()
            .file(&format!("{HOME_USAGE}/notes.txt"), json!("x"))
            .set("dirs", json!([format!("{HOME_USAGE}/dir.jsonl")])),
        "cmp ignores non jsonl and dirs",
    ));
    v.push(t(two().file(&format!("{HOME_USAGE}/bad.jsonl"), json!("not json\n[1,2]\n\"x\"\n{\"event\":\"request\",\"t\":\"x\",\"seconds\":\"y\",\"usage\":[1]}\n{\"event\":\"request\",\"t\":true,\"seconds\":false}\n")), "cmp bad lines"));
    v.push(t(
        two().file(
            &format!("{HOME_USAGE}/nomodel.jsonl"),
            json!(rec(&[
                json!({"event":"request","t":1000,"seconds":1,"usage":{"input_tokens":100}}),
                json!({"event":"request","t":2000,"seconds":1})
            ])),
        ),
        "cmp no model",
    ));
    v.push(t(two().file(&format!("{HOME_USAGE}/crlf.jsonl"), json!("{\"event\":\"task_start\",\"model\":\"m\"}\r{\"event\":\"request\",\"t\":10,\"seconds\":1}\r\n{\"event\":\"request\",\"t\":20,\"seconds\":1}\n")), "cmp cr lines"));
    v.push(t(two().file(&format!("{HOME_USAGE}/torn.jsonl"), json!("{\"event\":\"request\",\"t\":10,\"seconds\":1}\n{\"event\":\"request\",\"t\":20,\"sec")), "cmp torn last line"));
    v.push(t(
        two().file(
            &format!("{HOME_USAGE}/zero.jsonl"),
            json!(rec(&[
                json!({"event":"request","t":0,"seconds":2.5}),
                json!({"event":"request","t":500.0,"seconds":0.1})
            ])),
        ),
        "cmp t zero",
    ));
    v.push(t(
        two().file(
            &format!("{HOME_USAGE}/short.jsonl"),
            json!(usage_file(
                "claude-opus-5-5",
                &[(1000.0, 1.0, 10, 10), (30_000.0, 1.0, 10, 10)]
            )),
        ),
        "cmp short span",
    ));
    v.push(t(
        two().file(&format!("{HOME_USAGE}/empty.jsonl"), json!("")),
        "cmp empty file",
    ));
    v.push(t(
        two().file(
            &format!("{HOME_USAGE}/multi.jsonl"),
            json!(rec(&[
                json!({"event":"task_start","model":"a"}),
                json!({"event":"task_start"}),
                json!({"event":"task_start","model":"claude-haiku-5-5"})
            ])),
        ),
        "cmp multi task",
    ));
    v.push(t(
        two().file(
            &format!("{HOME_USAGE}/nan.jsonl"),
            json!(
                "{\"event\":\"request\",\"t\":1,\"seconds\":1,\"usage\":{\"input_tokens\":NaN}}\n"
            ),
        ),
        "cmp nan tokens",
    ));
    v.push(t(two().file(&format!("{HOME_USAGE}/inf.jsonl"), json!("{\"event\":\"request\",\"t\":1,\"seconds\":1,\"usage\":{\"input_tokens\":Infinity}}\n")), "cmp inf tokens"));
    v.push(t(two().file(&format!("{HOME_USAGE}/fl.jsonl"), json!("{\"event\":\"request\",\"t\":1,\"seconds\":1,\"usage\":{\"input_tokens\":12.9,\"output_tokens\":-3.7,\"prompt_tokens\":0,\"cached_tokens\":\"5\"}}\n")), "cmp float tokens"));
    v.push(t(
        two().req("/api/ucli/compare", "since=1000000000", json!({})).set("mtimes", json!({format!("{HOME_USAGE}/s1.jsonl"): 1_000_000_100u64, format!("{HOME_USAGE}/s2.jsonl"): 500u64})),
        "cmp since mtime",
    ));
    v.push(t(
        two()
            .set("mtimes", json!({format!("{HOME_USAGE}/s1.jsonl"): 100u64}))
            .req("/api/ucli/compare", "since=50", json!({}))
            .req("/api/ucli/compare", "since=150", json!({})),
        "cmp since multi",
    ));
    v
}

// -- dilim 2b: POST ask / checks-mode (yalnız yazılım hazırlığı) -------------------------------------------------------

const PROBE_POST: &str = include_str!("probe_post.py");

type PostOut = Result<(u16, String, Value), String>;

fn norm_at(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("\"at\": \"") {
        out.push_str(&rest[..i + 7]);
        let tail = &rest[i + 7..];
        let j = tail.find('"').unwrap();
        out.push('T');
        rest = &tail[j..];
    }
    out + rest
}

fn snap_files(spec: &Value, resumes: &[(String, String)]) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("@resumes".into(), json!(resumes));
    for p in spec["watch"].as_array().into_iter().flatten() {
        let p = p.as_str().unwrap();
        if p.ends_with('/') {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                |q: &Path| std::fs::symlink_metadata(q).unwrap().permissions().mode() & 0o7777;
            let v = std::fs::read_dir(p).map_or(Value::Null, |rd| {
                let mut names: Vec<String> = rd
                    .map(|x| x.unwrap().file_name().to_string_lossy().into_owned())
                    .collect();
                names.sort();
                let mut out = vec![Value::String(format!(".:{:o}", mode(Path::new(p))))];
                out.extend(
                    names
                        .iter()
                        .map(|n| Value::String(format!("{n}:{:o}", mode(&Path::new(p).join(n))))),
                );
                Value::Array(out)
            });
            m.insert(p.to_string(), v);
            continue;
        }
        m.insert(
            p.to_string(),
            std::fs::read_to_string(p).map_or(Value::Null, |t| Value::String(norm_at(&t))),
        );
    }
    Value::Object(m)
}

fn rust_post(e: &Env, spec: &Value) -> Vec<PostOut> {
    let net = Arc::new(FakeNet::default());
    let resumes: Arc<std::sync::Mutex<Vec<(String, String)>>> = Arc::default();
    let log = resumes.clone();
    let live: Vec<(String, String)> = spec["live"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| (p[0].as_str().unwrap().into(), p[1].as_str().unwrap().into()))
        .collect();
    let env = rust_env(e, &net, spec)
        .with_resume_hook(Arc::new(move |k, id| {
            log.lock().unwrap().push((k.to_string(), id.to_string()));
        }))
        .with_live_sessions(live);
    spec["reqs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let who = match r.get("principal") {
                Some(p) => cops_ep_ucli::post::Caller {
                    uid: p["uid"].as_str().unwrap().into(),
                    ip: "127.0.0.1".into(),
                },
                None => cops_ep_ucli::post::Caller {
                    uid: "owner".into(),
                    ip: "127.0.0.1".into(),
                },
            };
            let body = cops_providers::pyjson::Py::parse(&r["body"].to_string()).unwrap();
            let reply =
                cops_ep_ucli::post::dispatch_post(&env, r["path"].as_str().unwrap(), &body, &who)
                    .expect("tanınan yol");
            if reply.status == 500 {
                return Err("raised".into());
            }
            let text = String::from_utf8(reply.body_bytes()).unwrap();
            // `/api/io/ask` formundaki anahtar hiçbir yanıt gövdesinde geçmemeli
            assert!(!text.contains("sk-SECRET"), "anahtar yanıta sızdı: {text}");
            Ok((
                reply.status,
                text,
                snap_files(spec, &resumes.lock().unwrap()),
            ))
        })
        .collect()
}

fn oracle_post(e: &Env, spec: &Value) -> Vec<PostOut> {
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
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE_POST}"),
        ])
        .arg(py)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("HOME", e.root.join("home"))
        .env("CLAUDEOPS_DIR", &e.state)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("PYTHONUSERBASE", userbase)
        .envs(
            spec["env"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())),
        )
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
    let out: Vec<Value> = serde_json::from_slice(o.stdout.trim_ascii_end()).unwrap();
    out.into_iter()
        .map(|r| {
            if r.get("raised").is_some() {
                return Err("raised".into());
            }
            Ok((
                r["s"].as_u64().unwrap() as u16,
                r["b"].as_str().unwrap().to_string(),
                r["files"].clone(),
            ))
        })
        .collect()
}

fn post_vec(tag: &str, reqs: Value) -> V {
    V {
        tag: tag.into(),
        spec: json!({
            "reqs": reqs,
            "instances": {"s1": {"cwd": "@ROOT@/work", "cli_opts": {"ucli_checks": {"max": "full"}}},
                           "lo": {"cwd": "@ROOT@/work", "cli_opts": {"ucli_checks": {"max": "restricted"}}},
                           "plain": {"cwd": "@ROOT@/work"}},
            "watch": ["@SD:@ROOT@/work@/s1.checks.json", "@SD:@ROOT@/work@/lo.checks.json",
                      "@STATE@/ucli_checks/audit.jsonl", "@STATE@/ucli_ask/s1/answer.json"],
            "dirs": ["@ROOT@/work"],
            "files": {},
        }),
    }
}

fn post_vectors() -> Vec<V> {
    let mode = |name: &str, m: &str, confirm: Value| json!({"path": "/api/ucli/checks-mode", "body": {"name": name, "mode": m, "confirm": confirm}});
    let ask = |b: Value| json!({"path": "/api/ucli/ask", "body": b});
    let q = |id: Value| json!({"id": id, "header": "H çş", "question": "Q?", "options": ["a", 2, null]});
    let qfile = "@STATE@/ucli_ask/s1/question.json";
    let mut v = vec![
        post_vec("pm no instance", json!([mode("zz", "off", json!(false))])),
        post_vec("pm no checks", json!([mode("plain", "off", json!(false))])),
        post_vec("pm bad mode", json!([mode("s1", "weird", json!(true))])),
        post_vec("pm empty mode", json!([mode("s1", "", json!(true))])),
        post_vec(
            "pm widen no confirm",
            json!([mode("s1", "restricted", json!(false))]),
        ),
        post_vec(
            "pm widen confirm",
            json!([mode("s1", "restricted", json!(true))]),
        ),
        post_vec(
            "pm seq chain",
            json!([
                mode("s1", "restricted", json!(true)),
                mode("s1", "full", json!(1)),
                mode("s1", "restricted", json!(false)),
                mode("s1", "off", json!(null)),
                mode("s1", "off", json!(false)),
                mode("s1", "full", json!("yes"))
            ]),
        ),
        post_vec(
            "pm over cap",
            json!([
                mode("lo", "full", json!(true)),
                mode("lo", "restricted", json!(true))
            ]),
        ),
        post_vec(
            "pm no name key",
            json!([{"path": "/api/ucli/checks-mode", "body": {"mode": "off"}}]),
        ),
        post_vec(
            "pm user principal",
            json!([{"path": "/api/ucli/checks-mode", "body": {"name": "s1", "mode": "restricted", "confirm": true},
            "principal": {"uid": "ali", "roles": ["admin"], "kind": "human"}}]),
        ),
        post_vec("pm non-ascii name", json!([mode("çş", "off", json!(true))])),
    ];
    // mevcut mod dosyası
    let sd = "@SD:@ROOT@/work@/s1.checks.json";
    for (tag, content) in [
        (
            "pm existing seq 7",
            r#"{"v":1,"mode":"restricted","seq":7}"#,
        ),
        ("pm existing bad json", "not json"),
        ("pm existing seq text", r#"{"mode":"full","seq":"x"}"#),
        ("pm existing seq neg", r#"{"mode":"full","seq":-3}"#),
        ("pm existing mode weird", r#"{"mode":"weird","seq":2}"#),
        ("pm existing not dict", "[1,2]"),
        (
            "pm existing seq float",
            r#"{"mode":"restricted","seq":2.9}"#,
        ),
        (
            "pm existing seq big",
            r#"{"mode":"restricted","seq":99999999999999999999}"#,
        ),
    ] {
        let mut x = post_vec(
            tag,
            json!([
                mode("s1", "full", json!(true)),
                mode("s1", "off", json!(false))
            ]),
        );
        x.spec["files"][sd] = json!(content);
        v.push(x);
    }
    // ask
    v.push(post_vec(
        "ask no file",
        json!([
            ask(json!({"name": "s1"})),
            ask(json!({"name": "s1", "id": 1, "text": "x"}))
        ]),
    ));
    for (tag, qf, reqs) in [
        (
            "ask pending",
            q(json!(5)).to_string(),
            json!([ask(json!({"name": "s1"}))]),
        ),
        (
            "ask answer ok",
            q(json!(5)).to_string(),
            json!([ask(json!({"name": "s1", "id": 5, "text": "evet çş"}))]),
        ),
        (
            "ask answer str id",
            q(json!(5)).to_string(),
            json!([ask(json!({"name": "s1", "id": "5", "text": "t"}))]),
        ),
        (
            "ask answer float id",
            q(json!(5)).to_string(),
            json!([ask(json!({"name": "s1", "id": 5.9, "text": "t"}))]),
        ),
        (
            "ask answer bool id",
            q(json!(1)).to_string(),
            json!([ask(json!({"name": "s1", "id": true, "text": "t"}))]),
        ),
        (
            "ask bool question id",
            q(json!(true)).to_string(),
            json!([
                ask(json!({"name": "s1"})),
                ask(json!({"name": "s1", "id": 1, "text": "t"}))
            ]),
        ),
        (
            "ask stale id",
            q(json!(5)).to_string(),
            json!([ask(json!({"name": "s1", "id": 6, "text": "t"}))]),
        ),
        (
            "ask bad id",
            q(json!(5)).to_string(),
            json!([
                ask(json!({"name": "s1", "id": "abc"})),
                ask(json!({"name": "s1", "id": null})),
                ask(json!({"name": "s1", "id": [1]})),
                ask(json!({"name": "s1", "id": {}}))
            ]),
        ),
        (
            "ask no text",
            q(json!(5)).to_string(),
            json!([ask(json!({"name": "s1", "id": 5}))]),
        ),
        (
            "ask text non-str",
            q(json!(5)).to_string(),
            json!([ask(json!({"name": "s1", "id": 5, "text": 12}))]),
        ),
        (
            "ask too large",
            q(json!(5)).to_string(),
            json!([ask(
                json!({"name": "s1", "id": 5, "text": "x".repeat(65537)})
            )]),
        ),
        (
            "ask max size",
            q(json!(5)).to_string(),
            json!([ask(
                json!({"name": "s1", "id": 5, "text": "x".repeat(65536)})
            )]),
        ),
        (
            "ask bad name",
            q(json!(5)).to_string(),
            json!([
                ask(json!({"name": "../s1"})),
                ask(json!({"name": "../s1", "id": 5, "text": "t"})),
                ask(json!({"name": 7}))
            ]),
        ),
        (
            "ask broken question",
            "{\"id\": \"x\"}".to_string(),
            json!([ask(json!({"name": "s1"}))]),
        ),
        (
            "ask question no options",
            json!({"id": 3}).to_string(),
            json!([ask(json!({"name": "s1"}))]),
        ),
        (
            "ask options non list",
            json!({"id": 3, "options": "ab", "header": 5, "question": null}).to_string(),
            json!([ask(json!({"name": "s1"}))]),
        ),
        (
            "ask big id",
            "{\"id\": 99999999999999999999}".to_string(),
            json!([
                ask(json!({"name": "s1"})),
                ask(json!({"name": "s1", "id": 7}))
            ]),
        ),
    ] {
        let mut x = post_vec(tag, reqs);
        x.spec["files"][qfile] = json!(qf);
        v.push(x);
    }
    v.extend(checks_post_vectors());
    v.extend(approvals_post_vectors());
    v
}

/// UA4-UA6: `POST /api/ucli/approvals` (cevap yazımı + sürdürme isteği).
fn approvals_post_vectors() -> Vec<V> {
    let idx = "@STATE@/ucli_approval/index.json";
    let card = |k: &str, id: &str| format!("@STATE@/ucli_approval/{k}/pending/{id}.json");
    let rec = |state: &str| json!({"cwd": "/c", "session": "", "argv_resume": ["/bin/true"], "owner": "", "created_at": 1.0, "state": state});
    let live = |id: &str, status: &str, exp: f64| json!({"id": id, "kind": "edit", "tool": "write_file", "summary": "s", "expires_at": exp, "status": status});
    let post = |b: Value| json!({"path": "/api/ucli/approvals", "body": b});
    let ans = |a: Value| {
        json!({"run_key": "k1", "id": "a1", "decision": "approve"})
            .as_object()
            .unwrap()
            .iter()
            .chain(a.as_object().unwrap().iter())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<serde_json::Map<_, _>>()
    };
    let watch = json!([
        idx,
        "@STATE@/ucli_approval/k1/answers/",
        "@STATE@/ucli_approval/k1/answers/a1.json",
        "@STATE@/ucli_approval/k1/answers/a2.json"
    ]);
    let mk = |tag: &str, index: Value, cards: Vec<(&str, &str, Value)>, reqs: Vec<Value>| {
        let mut files = serde_json::Map::new();
        files.insert(idx.to_string(), json!(index.to_string()));
        for (k, id, c) in cards {
            files.insert(card(k, id), json!(c.to_string()));
        }
        V {
            tag: format!("ap {tag}"),
            spec: json!({"reqs": reqs, "instances": {}, "watch": watch, "dirs": [], "files": files}),
        }
    };
    let far = 9e12;
    let susp = json!({"k1": rec("suspended")});
    let ok_card = vec![("k1", "a1", live("a1", "pending", far))];
    let mut v = vec![
        mk(
            "no index",
            json!({}),
            vec![],
            vec![post(
                json!({"run_key": "k1", "id": "a1", "decision": "approve"}),
            )],
        ),
        mk(
            "no body",
            json!({"k1": rec("suspended")}),
            vec![],
            vec![post(json!({}))],
        ),
        mk(
            "state done",
            json!({"k1": rec("done")}),
            ok_card.clone(),
            vec![post(json!(ans(json!({}))))],
        ),
        mk(
            "state running",
            json!({"k1": rec("running")}),
            ok_card.clone(),
            vec![post(json!(ans(json!({}))))],
        ),
        mk(
            "state resuming",
            json!({"k1": rec("resuming")}),
            ok_card.clone(),
            vec![post(json!(ans(json!({}))))],
        ),
        mk(
            "record not object",
            json!({"k1": [1]}),
            vec![],
            vec![post(json!(ans(json!({}))))],
        ),
        mk(
            "no card",
            susp.clone(),
            vec![],
            vec![post(json!(ans(json!({}))))],
        ),
        mk(
            "card resumed",
            susp.clone(),
            vec![("k1", "a1", live("a1", "resumed", far))],
            vec![post(json!(ans(json!({}))))],
        ),
        mk(
            "card expired",
            susp.clone(),
            vec![("k1", "a1", live("a1", "pending", 1.0))],
            vec![post(json!(ans(json!({}))))],
        ),
        mk(
            "other id",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"id": "zz"}))))],
        ),
        mk(
            "bad decision",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"decision": "maybe"}))))],
        ),
        mk(
            "no decision",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!({"run_key": "k1", "id": "a1"}))],
        ),
        mk(
            "decision number",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"decision": 5}))))],
        ),
        mk(
            "edit without args",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"decision": "edit"}))))],
        ),
        mk(
            "edit null args",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(
                json!({"decision": "edit", "edited_arguments": null})
            )))],
        ),
        mk(
            "approve with args",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"edited_arguments": {"a": 1}}))))],
        ),
        mk(
            "approve null args",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"edited_arguments": null}))))],
        ),
        mk(
            "edit list args",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(
                json!({"decision": "edit", "edited_arguments": [1]})
            )))],
        ),
        mk(
            "edit too big",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(
                json!({"decision": "edit", "edited_arguments": {"x": "é".repeat(11000)}})
            )))],
        ),
        mk(
            "edit big ascii ok",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(
                json!({"decision": "edit", "edited_arguments": {"x": "a".repeat(60000)}})
            )))],
        ),
        mk(
            "note too big",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"note": "n".repeat(4097)}))))],
        ),
        mk(
            "note exactly max",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"note": "n".repeat(4096)}))))],
        ),
        mk(
            "bad id chars",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"id": "../x"}))))],
        ),
        mk(
            "empty id",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"id": ""}))))],
        ),
        mk(
            "success approve",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({}))))],
        ),
        mk(
            "success approve_session",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(json!({"decision": "approve_session"}))))],
        ),
        mk(
            "success reject note",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(
                json!({"decision": "reject", "note": "hayır çş"})
            )))],
        ),
        mk(
            "success edit unicode",
            susp.clone(),
            ok_card.clone(),
            vec![post(json!(ans(
                json!({"decision": "edit", "edited_arguments": {"p": "/ü", "n": [1, 2.5, null, true]}})
            )))],
        ),
        mk(
            "run_key number",
            json!({"1": rec("suspended")}),
            vec![("1", "a1", live("a1", "pending", far))],
            vec![post(
                json!({"run_key": 1, "id": "a1", "decision": "approve"}),
            )],
        ),
        mk(
            "bad key format present",
            json!({"Bad Key": rec("suspended")}),
            vec![],
            vec![post(
                json!({"run_key": "Bad Key", "id": "a1", "decision": "approve"}),
            )],
        ),
        mk(
            "two cards second id",
            susp.clone(),
            vec![
                ("k1", "a1", live("a1", "resumed", far)),
                ("k1", "a2", live("a2", "pending", far)),
            ],
            vec![post(json!(ans(json!({"id": "a2"}))))],
        ),
        mk(
            "answered twice",
            susp.clone(),
            ok_card.clone(),
            vec![
                post(json!(ans(json!({})))),
                post(json!(ans(json!({"decision": "reject"})))),
            ],
        ),
    ];
    // başarı: cevap dosyası 0600
    v.push(mk(
        "success then bad",
        susp,
        ok_card,
        vec![post(json!(ans(json!({})))), post(json!({"run_key": "zz"}))],
    ));
    v
}

// -- dilim 2c: POST checks (ucli doğrulama alt süreci; sahte `ucli` betiği) ---------------------------------------------

/// Sahte `ucli`: her çağrıyı (geçici dosya yolu normalize) ve doğrulanan kaydın metnini günlüğe yazar.
fn fake_ucli(help: &str, validate: &str) -> String {
    format!(
        "#!/bin/sh\necho \"$@\" | sed 's#--checks-file [^ ]*#--checks-file TMP#' >> \"@ROOT@/fake/log\"\n\
         if [ \"$3\" = \"--help\" ]; then {help}; fi\ncat \"$4\" >> \"@ROOT@/fake/log\"; echo >> \"@ROOT@/fake/log\"\n{validate}\n"
    )
}

fn say(out: &str, rc: i32) -> String {
    format!("printf '%s' '{out}'; exit {rc}")
}

struct Ck {
    tag: String,
    script: Option<String>,
    env_bin: Option<&'static str>,
    registry: Option<(String, u32)>,
    reqs: Vec<Value>,
}

fn ck(tag: &str, script: Option<String>, reqs: Vec<Value>) -> Ck {
    Ck {
        tag: tag.into(),
        script,
        env_bin: None,
        registry: None,
        reqs,
    }
}

impl Ck {
    fn reg(mut self, text: &str, mode: u32) -> Ck {
        self.registry = Some((text.into(), mode));
        self
    }
    fn bin(mut self, b: &'static str) -> Ck {
        self.env_bin = Some(b);
        self
    }
    fn into_v(self) -> V {
        let mut env = json!({"PATH": "/usr/bin:/bin"});
        let mut files = serde_json::Map::new();
        let mut modes = serde_json::Map::new();
        if let Some(sc) = &self.script {
            files.insert("@ROOT@/fake/ucli".into(), json!(sc));
            modes.insert("@ROOT@/fake/ucli".into(), json!(0o755));
            env["UCLI_BIN"] = json!("@ROOT@/fake/ucli");
        }
        if let Some(b) = self.env_bin {
            env["UCLI_BIN"] = json!(b);
        }
        if let Some((t, m)) = &self.registry {
            files.insert("@STATE@/ucli_checks/owner.json".into(), json!(t));
            modes.insert("@STATE@/ucli_checks/owner.json".into(), json!(m));
        }
        V {
            tag: self.tag,
            spec: json!({
                "reqs": self.reqs,
                "env": env,
                "files": files,
                "modes": modes,
                "dirs": ["@ROOT@/fake"],
                "watch": ["@STATE@/ucli_checks/owner.json", "@STATE@/ucli_checks/", "@ROOT@/fake/log"],
            }),
        }
    }
}

fn chk_post(body: Value) -> Value {
    json!({"path": "/api/ucli/checks", "body": body})
}

fn good() -> Value {
    json!([{"name": "pods", "argv": ["kubectl", "get", "pods"]},
           {"name": "çş-ok", "argv": ["echo", "çş\u{1F600}"]}])
}

fn checks_post_vectors() -> Vec<V> {
    let ok = fake_ucli("exit 0", &say("{\"ok\": true}", 0));
    let bad_names = json!([{"name": "Bad", "argv": ["x"]}]);
    let mut v: Vec<Ck> = vec![
        ck("pc no binary", None, vec![chk_post(json!({"check": good()}))]),
        ck("pc ok validated", Some(ok.clone()), vec![chk_post(json!({"check": good()}))]),
        ck(
            "pc old binary",
            Some(fake_ucli("exit 2", &say("{}", 0))),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc help rc1",
            Some(fake_ucli("exit 1", &say("{}", 0))),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc help signal",
            Some(fake_ucli("kill -9 $$", &say("{}", 0))),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck("pc missing bin", None, vec![chk_post(json!({"check": good()}))]).bin("@ROOT@/nope/ucli"),
        ck("pc nonexec bin", None, vec![chk_post(json!({"check": good()}))]).bin("/etc/passwd"),
        ck(
            "pc validate errors",
            Some(fake_ucli(
                "exit 0",
                &say(
                    "{\"ok\": false, \"errors\": [{\"check\": \"pods\", \"field\": \"argv\", \"message\": \"kötü\"}, {\"field\": \"x\"}, {\"check\": \"\", \"message\": null}, \"düz\", 5, {\"check\": 1.5, \"field\": [1], \"message\": {\"a\": true}}]}",
                    1,
                ),
            )),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate errors empty",
            Some(fake_ucli("exit 0", &say("{\"ok\": false, \"errors\": []}", 1))),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate errors not list",
            Some(fake_ucli("exit 0", &say("{\"ok\": false, \"errors\": \"x\"}", 1))),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate ok but rc1",
            Some(fake_ucli("exit 0", &say("{\"ok\": true}", 1))),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate ok string",
            Some(fake_ucli("exit 0", &say("{\"ok\": \"true\"}", 0))),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate garbage",
            Some(fake_ucli("exit 0", "echo '  garbage out  '; echo 'boom err ' >&2; exit 3")),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate garbage stdout only",
            Some(fake_ucli("exit 0", "echo '  yalnız çıktı  '; exit 3")),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate garbage long",
            Some(fake_ucli(
                "exit 0",
                &format!("echo '{}' >&2; exit 3", "ş".repeat(400)),
            )),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate empty out",
            Some(fake_ucli("exit 0", "exit 0")),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate array",
            Some(fake_ucli("exit 0", &say("[1]", 0))),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate non utf8",
            Some(fake_ucli("exit 0", "printf '\\377'; exit 1")),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate crlf",
            Some(fake_ucli("exit 0", "printf 'x\\r\\ny\\rz' >&2; exit 1")),
            vec![chk_post(json!({"check": good()}))],
        ),
        ck(
            "pc validate long errors",
            Some(fake_ucli(
                "exit 0",
                &say(
                    &format!(
                        "{{\"ok\": false, \"errors\": [{{\"message\": \"{}\"}}]}}",
                        "é".repeat(700)
                    ),
                    1,
                ),
            )),
            vec![chk_post(json!({"check": good()}))],
        ),
    ];
    for (tag, body) in [
        ("shape no check", json!({})),
        ("shape check null", json!({"check": null})),
        ("shape check dict", json!({"check": {}})),
        ("shape bad name", json!({"check": bad_names})),
        (
            "shape dup",
            json!({"check": [{"name": "a", "argv": ["x"]}, {"name": "a", "argv": ["y"]}]}),
        ),
        (
            "shape empty argv",
            json!({"check": [{"name": "a", "argv": []}]}),
        ),
        (
            "shape argv non str",
            json!({"check": [{"name": "a", "argv": ["x", 1]}]}),
        ),
        (
            "shape argv empty str",
            json!({"check": [{"name": "a", "argv": ["x", ""]}]}),
        ),
        ("shape item not dict", json!({"check": [5]})),
        (
            "shape too many",
            json!({"check": (0..201).map(|i| json!({"name": format!("c{i}"), "argv": ["x"]})).collect::<Vec<_>>()}),
        ),
        (
            "shape max ok",
            json!({"check": (0..200).map(|i| json!({"name": format!("c{i}"), "argv": ["x"]})).collect::<Vec<_>>()}),
        ),
        ("shape empty list", json!({"check": []})),
        (
            "shape too big",
            json!({"check": [{"name": "a", "argv": ["x".repeat(270_000)]}]}),
        ),
        (
            "shape name nl",
            json!({"check": [{"name": "a\n", "argv": ["x"]}]}),
        ),
        (
            "body extra keys",
            json!({"check": good(), "junk": 1, "version": 9}),
        ),
    ] {
        v.push(ck(
            &format!("pc {tag}"),
            Some(ok.clone()),
            vec![chk_post(body.clone())],
        ));
        v.push(ck(&format!("pc {tag} nobin"), None, vec![chk_post(body)]));
    }
    let reg3 = r#"{"version": 5, "check": [{"name": "a", "argv": ["x"]}, {"name": "b", "argv": ["y", "çş"]}], "full": {"k": [1, 2.5, null]}}"#;
    for (tag, sc, reqs) in [
        (
            "del ok",
            Some(ok.clone()),
            vec![chk_post(json!({"delete": "a"}))],
        ),
        ("del ok nobin", None, vec![chk_post(json!({"delete": "b"}))]),
        (
            "del missing",
            Some(ok.clone()),
            vec![chk_post(json!({"delete": "zz"}))],
        ),
        (
            "del numeric",
            Some(ok.clone()),
            vec![chk_post(json!({"delete": 123}))],
        ),
        (
            "del true",
            Some(ok.clone()),
            vec![chk_post(json!({"delete": true}))],
        ),
        (
            "del empty falls to replace",
            Some(ok.clone()),
            vec![chk_post(json!({"delete": "", "check": good()}))],
        ),
        (
            "del zero falls to replace",
            Some(ok.clone()),
            vec![chk_post(json!({"delete": 0}))],
        ),
        (
            "del list name",
            Some(ok.clone()),
            vec![chk_post(json!({"delete": ["a"]}))],
        ),
        (
            "del both",
            Some(ok.clone()),
            vec![chk_post(json!({"delete": "a", "check": good()}))],
        ),
        (
            "del probe broken",
            Some(fake_ucli("exit 1", &say("{}", 0))),
            vec![chk_post(json!({"delete": "a"}))],
        ),
        (
            "del old binary",
            Some(fake_ucli("exit 2", &say("{}", 0))),
            vec![chk_post(json!({"delete": "a"}))],
        ),
        (
            "del validate fails",
            Some(fake_ucli(
                "exit 0",
                &say("{\"ok\": false, \"errors\": [\"kötü\"]}", 1),
            )),
            vec![chk_post(json!({"delete": "a"}))],
        ),
        (
            "del twice",
            Some(ok.clone()),
            vec![
                chk_post(json!({"delete": "a"})),
                chk_post(json!({"delete": "a"})),
                chk_post(json!({"delete": "b"})),
            ],
        ),
        (
            "replace then delete",
            Some(ok.clone()),
            vec![
                chk_post(json!({"check": good()})),
                chk_post(json!({"delete": "pods"})),
            ],
        ),
    ] {
        v.push(ck(&format!("pc {tag} reg"), sc.clone(), reqs.clone()).reg(reg3, 0o600));
    }
    // kayıt dosyası durumları
    for (tag, content, mode) in [
        ("reg bad json", "not json", 0o600u32),
        ("reg bad shape", r#"{"check": 5}"#, 0o600),
        ("reg perms 644", reg3, 0o644),
        ("reg not dict", "[1]", 0o600),
        ("reg extra keys", reg3, 0o600),
        (
            "reg dup key",
            r#"{"check": [], "check": [{"name": "z", "argv": ["q"]}]}"#,
            0o600,
        ),
    ] {
        v.push(
            ck(
                &format!("pc {tag} replace"),
                Some(ok.clone()),
                vec![chk_post(json!({"check": good()}))],
            )
            .reg(content, mode),
        );
        v.push(
            ck(
                &format!("pc {tag} delete"),
                Some(ok.clone()),
                vec![chk_post(json!({"delete": "z"}))],
            )
            .reg(content, mode),
        );
    }
    // kimlik
    v.push(ck(
        "pc user principal",
        Some(ok),
        vec![
            json!({"path": "/api/ucli/checks", "body": {"check": good()},
        "principal": {"uid": "ali", "roles": ["admin"], "kind": "human"}}),
        ],
    ));
    v.into_iter().map(Ck::into_v).collect()
}

/// `/api/io/ask` vektörleri (IO4-IO7): sahte `ucli` betiği; çıktısı istemin metnine göre seçilir.
fn io_ask_vectors() -> Vec<V> {
    const SCRIPT: &str = r#"#!/bin/sh
if [ "$1" = "--root" ] && [ "$3 $4" = "chat --help" ]; then echo "--model --endpoint --api-key-env --session --state-dir"; exit 0; fi
if [ "$1 $2" = "chat --help" ]; then echo "--model --endpoint --api-key-env --session --state-dir"; exit 0; fi
for last; do :; done
case "$last" in
  ok) echo '{"answer":"merhaba çş","model_rounds":1,"tool_calls":0}' ;;
  okok) echo '{"ok":false,"answer":"x","extra":[1,2]}' ;;
  args) a="$*"; printf '{"answer":"%s"}' "$(printf '%s' "$a" | sed 's#--root [^ ]* ##; s#--state-dir [^ ]* ##')" ;;
  err) echo "boom $SECRETVAR $UCLI_API_KEY" >&2; exit 3 ;;
  errempty) exit 4 ;;
  notjson) echo hello ;;
  array) echo '[1]' ;;
  errfield) echo "{\"error\":\"bad $UCLI_API_KEY\"}" ;;
  errnum) echo '{"error":5}' ;;
  budget) echo '{"answer":"kısmi","budget_exhausted":"failures"}' ;;
  budget2) echo '{"answer":"[⚠ zaten","budget_exhausted":"failures"}' ;;
  budget3) echo '{"answer":7,"budget_exhausted":"zzz"}' ;;
  dash) echo '{}' ;;
  *) echo '{"answer":"?"}' ;;
esac
"#;
    let mk = |tag: &str, reqs: Value, extra: Value| -> V {
        let mut spec = json!({
            "reqs": reqs,
            "settings": {"provider_bin": {"ucli": "@ROOT@/bin/ucli"}},
            "dirs": ["@ROOT@/work"],
            "files": {"@ROOT@/bin/ucli": SCRIPT},
            "modes": {"@ROOT@/bin/ucli": 0o755},
            "watch": [],
            "env": {"PATH": "/usr/bin:/bin"},
        });
        for (k, v) in extra.as_object().into_iter().flatten() {
            if k == "env" {
                for (ek, ev) in v.as_object().into_iter().flatten() {
                    spec["env"][ek] = ev.clone();
                }
            } else {
                spec[k] = v.clone();
            }
        }
        V {
            tag: format!("io {tag}"),
            spec,
        }
    };
    let ask = |body: Value| json!({"path": "/api/io/ask", "body": body});
    let base = |prompt: &str, fields: Value| json!({"provider": "ucli", "cwd": "@ROOT@/work", "session": "", "prompt": prompt, "fields": fields});
    let v = vec![
        // IO4
        mk(
            "unknown provider",
            json!([ask(
                json!({"provider": "x", "cwd": "@ROOT@/work", "prompt": "ok"})
            )]),
            json!({}),
        ),
        mk(
            "no provider",
            json!([ask(json!({"cwd": "@ROOT@/work", "prompt": "ok"}))]),
            json!({}),
        ),
        mk(
            "provider number",
            json!([ask(
                json!({"provider": 5, "cwd": "@ROOT@/work", "prompt": "ok"})
            )]),
            json!({}),
        ),
        mk(
            "bad cwd",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/nope", "prompt": "ok"})
            )]),
            json!({}),
        ),
        mk(
            "empty cwd",
            json!([ask(
                json!({"provider": "ucli", "cwd": "  ", "prompt": "ok"})
            )]),
            json!({}),
        ),
        mk(
            "cwd is file",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/bin/ucli", "prompt": "ok"})
            )]),
            json!({}),
        ),
        mk("empty prompt", json!([ask(base("", json!({})))]), json!({})),
        mk(
            "blank prompt",
            json!([ask(base(" \n\t ", json!({})))]),
            json!({}),
        ),
        mk(
            "prompt null",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "prompt": null})
            )]),
            json!({}),
        ),
        mk(
            "fields not dict",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "prompt": "ok", "fields": [1, 2]})
            )]),
            json!({}),
        ),
        mk(
            "fields string",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "prompt": "ok", "fields": "model"})
            )]),
            json!({}),
        ),
        mk(
            "fields null",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "prompt": "ok", "fields": null})
            )]),
            json!({}),
        ),
        mk(
            "fields empty",
            json!([ask(base("ok", json!({})))]),
            json!({}),
        ),
        mk(
            "prompt trimmed",
            json!([ask(base("  ok  ", json!({})))]),
            json!({}),
        ),
        // IO5
        mk(
            "live session",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "session": "busy", "prompt": "ok"})
            )]),
            json!({"live": [["ucli", "busy"]]}),
        ),
        mk(
            "live session spaced",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "session": " busy ", "prompt": "ok"})
            )]),
            json!({"live": [["ucli", "busy"]]}),
        ),
        mk(
            "live other cli",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "session": "busy", "prompt": "ok"})
            )]),
            json!({"live": [["claude", "busy"]]}),
        ),
        mk(
            "live other name",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "session": "idle", "prompt": "ok"})
            )]),
            json!({"live": [["ucli", "busy"]]}),
        ),
        mk(
            "live quote name",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "session": "o'k", "prompt": "ok"})
            )]),
            json!({"live": [["ucli", "o'k"]]}),
        ),
        mk(
            "live no session",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "session": "", "prompt": "ok"})
            )]),
            json!({"live": [["ucli", ""]]}),
        ),
        // IO6
        mk(
            "key env refused",
            json!([ask(base("ok", json!({"api_key_env": "PATH"})))]),
            json!({}),
        ),
        mk(
            "key env lower",
            json!([ask(base("ok", json!({"api_key_env": "x; rm"})))]),
            json!({}),
        ),
        mk(
            "key env default",
            json!([ask(base("ok", json!({"api_key_env": "UCLI_API_KEY"})))]),
            json!({}),
        ),
        mk(
            "key env service",
            json!([ask(base("ok", json!({"api_key_env": "SVC_API_KEY"})))]),
            json!({"settings": {"provider_bin": {"ucli": "@ROOT@/bin/ucli"}, "ucli_services": [{"id": "svc", "env": "SVC_API_KEY", "endpoint": "https://x.example/v1"}]}}),
        ),
        mk(
            "key env service bad settings",
            json!([ask(base("ok", json!({"api_key_env": "SVC_API_KEY"})))]),
            json!({"settings": {"provider_bin": {"ucli": "@ROOT@/bin/ucli"}, "ucli_services": {"a": 1}}}),
        ),
        // IO7
        mk(
            "answer",
            json!([ask(base("ok", json!({"model": "m1"})))]),
            json!({}),
        ),
        mk(
            "answer ok key",
            json!([ask(base("okok", json!({})))]),
            json!({}),
        ),
        mk(
            "argv all fields",
            json!([ask(
                json!({"provider": "ucli", "cwd": "@ROOT@/work", "session": "s1", "prompt": "args",
            "fields": {"model": "m 1", "endpoint": "http://h:1/v1", "api_key_env": "UCLI_API_KEY", "api_key": "sk-SECRET-abcdef12"}})
            )]),
            json!({}),
        ),
        mk(
            "argv fields non-str",
            json!([ask(base(
                "args",
                json!({"model": 5, "endpoint": null, "api_key": false})
            ))]),
            json!({}),
        ),
        mk(
            "argv empty fields",
            json!([ask(base(
                "args",
                json!({"model": "", "endpoint": "", "api_key_env": ""})
            ))]),
            json!({}),
        ),
        mk(
            "exit nonzero",
            json!([ask(base("err", json!({})))]),
            json!({"env": {"SECRETVAR": "sv"}}),
        ),
        mk(
            "exit nonzero redacts key",
            json!([ask(base("err", json!({"api_key": "sk-SECRET-abcdef12"})))]),
            json!({"env": {"SECRETVAR": "sv"}}),
        ),
        mk(
            "exit nonzero short key",
            json!([ask(base("err", json!({"api_key": "abc"})))]),
            json!({}),
        ),
        mk(
            "exit nonzero no stderr",
            json!([ask(base("errempty", json!({})))]),
            json!({}),
        ),
        mk(
            "json array",
            json!([ask(base("array", json!({})))]),
            json!({}),
        ),
        mk(
            "error field redacts",
            json!([ask(base(
                "errfield",
                json!({"api_key": "sk-SECRET-abcdef12"})
            ))]),
            json!({}),
        ),
        mk(
            "error field number",
            json!([ask(base("errnum", json!({})))]),
            json!({}),
        ),
        mk(
            "budget exhausted",
            json!([ask(base("budget", json!({})))]),
            json!({}),
        ),
        mk(
            "budget marked once",
            json!([ask(base("budget2", json!({})))]),
            json!({}),
        ),
        mk(
            "budget non-str answer",
            json!([ask(base("budget3", json!({})))]),
            json!({}),
        ),
        mk(
            "prompt dash",
            json!([ask(base("-x", json!({})))]),
            json!({}),
        ),
        mk(
            "prompt single dash",
            json!([ask(base("-", json!({})))]),
            json!({}),
        ),
        mk(
            "principal user",
            json!([{"path": "/api/io/ask", "body": base("ok", json!({})), "principal": {"uid": "ali", "roles": [], "kind": "human"}}]),
            json!({}),
        ),
    ];
    v
}

fn run_post(v: &V) -> Result<(), String> {
    let e = Env::new();
    let spec: Value = serde_json::from_str(&e.fill(&v.spec.to_string())).unwrap();
    e.materialize(&spec);
    // Python ve Rust AYNI başlangıç dosyalarıyla ayrı ortamlarda koşmalı (yazanlar iki tarafı bozmasın)
    let e2 = Env::new();
    let spec2: Value = serde_json::from_str(&e2.fill(&v.spec.to_string())).unwrap();
    e2.materialize(&spec2);
    let want = oracle_post(&e, &spec);
    let got = rust_post(&e2, &spec2);
    // yollar ortama göre farklı: kök/durum yolu ad-hoc normalize
    let norm = |o: &PostOut, e: &Env| -> PostOut {
        o.clone().map(|(s, b, f)| {
            let t = f
                .to_string()
                .replace(&e.root.to_string_lossy().into_owned(), "@ROOT@")
                .replace(&e.state.to_string_lossy().into_owned(), "@STATE@");
            // oturum durum dizini adı yol karmasını içerir (`work-<hex>`): ortama göre değişir
            let mut out = String::new();
            let mut rest = t.as_str();
            while let Some(i) = rest.find("/work-") {
                out.push_str(&rest[..i + 6]);
                let tail = &rest[i + 6..];
                let n = tail.bytes().take_while(u8::is_ascii_hexdigit).count();
                out.push('H');
                rest = &tail[n..];
            }
            out.push_str(rest);
            let b = b
                .replace(&e.root.to_string_lossy().into_owned(), "@ROOT@")
                .replace(&e.state.to_string_lossy().into_owned(), "@STATE@");
            (s, b, serde_json::from_str(&out).unwrap())
        })
    };
    let w: Vec<_> = want.iter().map(|o| norm(o, &e)).collect();
    let g: Vec<_> = got.iter().map(|o| norm(o, &e2)).collect();
    if w == g {
        Ok(())
    } else {
        Err(format!("{}:\n  rust   {g:?}\n  python {w:?}", v.tag))
    }
}

#[test]
fn post_endpoints_match_python() {
    let mut all = post_vectors();
    all.extend(io_ask_vectors());
    let bad: Vec<String> = all.iter().filter_map(|v| run_post(v).err()).collect();
    assert!(
        bad.is_empty(),
        "{} / {} vektör ayrıştı:\n{}",
        bad.len(),
        all.len(),
        bad.join("\n")
    );
    assert!(all.len() >= 185, "{}", all.len());
}
