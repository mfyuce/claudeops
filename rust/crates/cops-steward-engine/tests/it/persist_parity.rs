//! C8d dilim 41 (G3): `persist` Python `_persist_if_due` / `_persist_owner_answer` / `_persist_retry_step_inner` / `http_answer(persist_only)` ile
//! aynı sonucu, aynı ntfy metinlerini, aynı git ve uzak okuma/yazma çağrılarını ve aynı durum + proje dosyalarını üretir
//! (`parity/persist_golden.py` -> `fixtures/persist_golden.json`). Git ve uzak host SAHTE; dosyalar BİREBİR.
use cops_steward_core::types::Question;
use cops_steward_engine::persist::{
    http_answer_persist_only, persist_if_due, persist_retry_step, persisted_json, GitPort,
    PersistCtx, PersistPorts,
};
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tododoc::DocEnv;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const FILES: [&str; 4] = ["state.json", "questions.json", "log.jsonl", "projects.json"];
const DOCS: [&str; 6] = [
    "p1/TODO.md",
    "p1/TOBEDECIDED.md",
    "p2/TODO.md",
    "p2/TOBEDECIDED.md",
    "p4/TODO.md",
    "p4/TOBEDECIDED.md",
];

struct Fake {
    status: Option<Map<String, Value>>,
    gets: HashMap<String, Vec<(Value, u16)>>,
    get_log: Vec<Value>,
    posts: Vec<Value>,
    post_log: Vec<Value>,
}

impl RemoteIo for Fake {
    fn rows(&mut self, _h: &str) -> Option<Vec<Map<String, Value>>> {
        None
    }
    fn status_fresh(&mut self, _h: &str) -> Option<Map<String, Value>> {
        self.status.clone()
    }
    fn get_raw(&mut self, host: &str, path: &str, params: &Value, t: f64) -> (Value, u16) {
        self.get_log.push(json!([host, path, params, t]));
        let q = self
            .gets
            .entry(params["path"].as_str().unwrap_or("").to_string())
            .or_default();
        if q.len() > 1 {
            return q.remove(0);
        }
        q.first().cloned().unwrap_or((json!({}), 0))
    }
    fn post_raw(&mut self, host: &str, path: &str, body: &Value, _t: f64) -> (Value, u16) {
        self.post_log.push(json!([host, path, body]));
        let r = if self.posts.len() > 1 {
            self.posts.remove(0)
        } else {
            self.posts[0].clone()
        };
        (r, 200)
    }
}

struct FakeGit {
    root: String,
    add: String,
    commit: String,
    log: Vec<Value>,
}

impl FakeGit {
    fn norm(&self, s: &str) -> String {
        s.replace(&self.root, "<R>")
    }
}

impl GitPort for FakeGit {
    fn add(&mut self, cwd: &str, path: &str) -> Result<bool, String> {
        self.log
            .push(json!(["add", self.norm(cwd), "--", self.norm(path)]));
        match self.add.as_str() {
            "raise" => Err("timeout".into()),
            "rc1" => Ok(false),
            _ => Ok(true),
        }
    }
    fn commit(&mut self, cwd: &str, message: &str, path: &str) -> Result<bool, String> {
        self.log.push(json!([
            "commit",
            self.norm(cwd),
            "-q",
            "-m",
            message,
            "--",
            self.norm(path)
        ]));
        match self.commit.as_str() {
            "raise" => Err("timeout".into()),
            _ => Ok(true),
        }
    }
}

fn read(d: &Path, f: &str) -> String {
    std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default()
}

fn docs_snap(root: &Path) -> Value {
    let mut m = Map::new();
    for d in DOCS {
        let p = root.join(d);
        let v = if p.is_dir() {
            json!({"dir": true})
        } else {
            match std::fs::read(&p) {
                Ok(b) => Value::String(String::from_utf8_lossy(&b).into_owned()),
                Err(_) => Value::Null,
            }
        };
        m.insert(d.to_string(), v);
    }
    Value::Object(m)
}

fn apply_docs(root: &Path, ops: &Value) {
    for (d, v) in ops.as_object().unwrap() {
        let p = root.join(d);
        if p.is_dir() {
            std::fs::remove_dir_all(&p).unwrap();
        } else if p.exists() {
            std::fs::remove_file(&p).unwrap();
        }
        match v {
            Value::Null => {}
            Value::Object(_) => std::fs::create_dir_all(&p).unwrap(),
            Value::String(t) => std::fs::write(&p, t).unwrap(),
            _ => panic!("docs op"),
        }
    }
}

#[test]
fn persist_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/persist_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    let mut expect: HashMap<String, String> = HashMap::new();
    for (f, t) in g["seed"].as_object().unwrap() {
        expect.insert(f.clone(), t.as_str().unwrap().to_string());
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    // başka kimliğin projeleri (`_ownership_index().hosts` için): `steward/<göreli yol>`
    for (f, t) in g["seed_extra"].as_object().unwrap() {
        let p = d.join("steward").join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t.as_str().unwrap()).unwrap();
    }
    let rdir = tempfile::tempdir().unwrap();
    let root: PathBuf = std::fs::canonicalize(rdir.path()).unwrap();
    for p in ["p1", "p2", "p4"] {
        std::fs::create_dir_all(root.join(p)).unwrap();
    }
    for (f, t) in g["seed_docs"].as_object().unwrap() {
        if let Some(t) = t.as_str() {
            std::fs::write(root.join(f), t).unwrap();
        }
    }
    let root_s = root.to_string_lossy().into_owned();
    let cwds: HashMap<String, String> = ["p1", "p2", "p4"]
        .iter()
        .map(|p| (p.to_string(), root.join(p).to_string_lossy().into_owned()))
        .collect();
    let known: HashSet<String> = ["node_a", "node_b"].iter().map(|s| s.to_string()).collect();

    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        for (f, t) in c["pre"].as_object().unwrap() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
            expect.insert(f.clone(), t.as_str().unwrap().to_string());
        }
        apply_docs(&root, &c["docs"]);
        let store = StoreWriter::new(d, "default");
        let reader = store.reader();
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, "default").unwrap();
        cfg.sid = "default".into();
        cfg.lang = c["lang"].as_str().unwrap().into();
        cfg.mode = "act".into();
        cfg.brain_name = "degnekci".into();
        let index = reader.ownership_index(&settings).unwrap();
        let state = reader.state("default").unwrap_or_default();
        let world = reader.world("default", &cfg, &index, &state, None);
        let owned = Map::new();
        let env = DocEnv {
            world: &world,
            remote_actions: c["actions"].as_bool().unwrap(),
            known_hosts: &known,
            owned: &owned,
        };
        let status = (c["status"] == "fresh").then(|| {
            json!({"ok": true, "last_ok_at": now, "sessions": c["sessions"], "closed": []})
                .as_object()
                .unwrap()
                .clone()
        });
        let mut io = Fake {
            status,
            gets: c["gets"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_array()
                            .unwrap()
                            .iter()
                            .map(|x| (x[0].clone(), x[1].as_u64().unwrap() as u16))
                            .collect(),
                    )
                })
                .collect(),
            get_log: vec![],
            posts: c["posts"].as_array().unwrap().clone(),
            post_log: vec![],
        };
        let gm = c["git"].as_object().unwrap();
        let mut git = FakeGit {
            root: root_s.clone(),
            add: gm.get("add").and_then(Value::as_str).unwrap_or("ok").into(),
            commit: gm
                .get("commit")
                .and_then(Value::as_str)
                .unwrap_or("ok")
                .into(),
            log: vec![],
        };
        let mut notes: Vec<String> = vec![];
        let mut diag: Vec<Value> = vec![];
        let cwd_of = |p: &str| cwds.get(p).cloned().unwrap_or_default();
        let index_host = |p: &str| index.hosts.get(p).cloned().unwrap_or_default();
        let ctx = PersistCtx {
            store: &store,
            cfg: &cfg,
            env: &env,
            cwd_of: &cwd_of,
            index_host: &index_host,
            now,
        };
        let mut notify = |t: &str| {
            notes.push(t.to_string());
            true
        };
        let mut diagf = |ev: &str, v: Value| {
            diag.push(json!([ev, v["id"].as_str().unwrap_or("")]));
        };
        let got: Value = {
            let mut ports = PersistPorts {
                io: &mut io,
                git: &mut git,
                notify: &mut notify,
                diag: &mut diagf,
            };
            match c["kind"].as_str().unwrap() {
                "gate" => {
                    let qid = c["qid"].as_str().unwrap();
                    let q: Question = store
                        .reader()
                        .questions("default")
                        .unwrap()
                        .into_iter()
                        .find(|q| q.id == qid)
                        .unwrap();
                    persisted_json(&persist_if_due(&ctx, &mut ports, &q))
                }
                "persist_only" => http_answer_persist_only(&ctx, &mut ports, &c["data"])
                    .unwrap_or_else(|e| panic!("{name}: {e}"))
                    .expect("persist_only"),
                _ => {
                    persist_retry_step(&ctx, &mut ports).unwrap_or_else(|e| panic!("{name}: {e}"));
                    Value::Null
                }
            }
        };
        assert_eq!(got, c["res"], "{name}: sonuc");
        assert_eq!(Value::from(notes.clone()), c["notes"], "{name}: ntfy");
        assert_eq!(Value::Array(diag.clone()), c["diag"], "{name}: diag");
        assert_eq!(Value::Array(git.log.clone()), c["git_log"], "{name}: git");
        assert_eq!(
            Value::Array(io.get_log.clone()),
            c["gets_log"],
            "{name}: okumalar"
        );
        assert_eq!(
            Value::Array(io.post_log.clone()),
            c["posts_log"],
            "{name}: yazimlar"
        );
        for (f, t) in c["files"].as_object().unwrap() {
            expect.insert(f.clone(), t.as_str().unwrap().to_string());
        }
        for f in FILES {
            assert_eq!(
                read(d, f),
                expect.get(f).cloned().unwrap_or_default(),
                "{name}: {f}"
            );
        }
        assert_eq!(docs_snap(&root), c["docs_after"], "{name}: proje dosyalari");
    }
}

#[test]
fn persist_only_absent_and_falsy_defer_to_full_path() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("steward")).unwrap();
    let store = StoreWriter::new(dir.path(), "default");
    let reader = store.reader();
    let settings = reader.settings().unwrap();
    let cfg = reader.config(&settings, "default").unwrap();
    let index = reader.ownership_index(&settings).unwrap();
    let world = reader.world("default", &cfg, &index, &Map::new(), None);
    let known = HashSet::new();
    let owned = Map::new();
    let env = DocEnv {
        world: &world,
        remote_actions: false,
        known_hosts: &known,
        owned: &owned,
    };
    let cwd_of = |_: &str| String::new();
    let index_host = |_: &str| String::new();
    let ctx = PersistCtx {
        store: &store,
        cfg: &cfg,
        env: &env,
        cwd_of: &cwd_of,
        index_host: &index_host,
        now: 0.0,
    };
    let mut io = Fake {
        status: None,
        gets: HashMap::new(),
        get_log: vec![],
        posts: vec![json!({})],
        post_log: vec![],
    };
    let mut git = FakeGit {
        root: String::new(),
        add: "ok".into(),
        commit: "ok".into(),
        log: vec![],
    };
    let mut notify = |_: &str| true;
    let mut diagf = |_: &str, _: Value| {};
    let mut ports = PersistPorts {
        io: &mut io,
        git: &mut git,
        notify: &mut notify,
        diag: &mut diagf,
    };
    for data in [
        json!({"id": "x"}),
        json!({"persist_only": false, "id": "x"}),
        json!({"persist_only": 0}),
        json!({"persist_only": ""}),
        json!({"persist_only": null}),
    ] {
        assert!(
            http_answer_persist_only(&ctx, &mut ports, &data)
                .unwrap()
                .is_none(),
            "{data}"
        );
    }
    // kuyruk boşken adım hiçbir şey yazmaz
    persist_retry_step(&ctx, &mut ports).unwrap();
    assert!(!dir.path().join("steward/state.json").exists());
}
