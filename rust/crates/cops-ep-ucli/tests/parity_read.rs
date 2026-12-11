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

fn rust_env(e: &Env, net: &Arc<FakeNet>) -> RealUcliEnv {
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
    RealUcliEnv::new(paths, Arc::new(probe), models, docs)
        .with_clock(move || f64::from_bits(now.load(Ordering::SeqCst)))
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
    let env = rust_env(e, &net);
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
            if reply.status == 500 {
                return Err("raised".into());
            }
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
            if r.get("raised").is_some() {
                return Err("raised".into());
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
    assert!(n >= 180, "vektör sayısı {n}");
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
    let env = rust_env(&e, &net);
    for p in [
        "/api/ucli/metrics",
        "/api/ucli/metrics/sessions",
        "/api/ucli/compare",
        "/api/ucli/freshness",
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
