//! C8d dilim 42 (G4): `qa_in` Python `http_ask` / `http_question_page` (`_find_question_any`) / `http_answer` (sahip + beyin + ASK kapısı + RED akışı)
//! / `_known_sids` ile aynı sonucu, aynı ntfy metinlerini (`click` HİÇ yok, `/q/` yok), aynı direktif/kapı/iş türü/review_where çağrılarını ve aynı durum +
//! proje dosyalarını üretir (`parity/qa_in_golden.py` -> `fixtures/qa_in_golden.json`; oracle = main'in `py/`si). Port sahteleri; dosyalar BİREBİR.
use cops_steward_core::store::Reply;
use cops_steward_engine::persist::GitPort;
use cops_steward_engine::qa_in::{
    http_answer, http_ask, known_sids, question_page, JobRedSeen, QaCtx, QaPorts,
};
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tododoc::DocEnv;
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const FILES: [&str; 10] = [
    "state.json",
    "questions.json",
    "log.jsonl",
    "projects.json",
    "jobs.json",
    "PANIC",
    "stewards/aux/state.json",
    "stewards/aux/questions.json",
    "stewards/aux/log.jsonl",
    "stewards/aux/projects.json",
];
const PROJ: [&str; 6] = ["p1", "p2", "ax", "bp", "jp", "pp"];

struct NoRemote;
impl RemoteIo for NoRemote {
    fn rows(&mut self, _h: &str) -> Option<Vec<Map<String, Value>>> {
        None
    }
    fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
        (json!({}), 0)
    }
}

struct FakeGit {
    root: String,
    log: Vec<Value>,
}
impl GitPort for FakeGit {
    fn add(&mut self, cwd: &str, path: &str) -> Result<bool, String> {
        self.log.push(json!([
            "add",
            cwd.replace(&self.root, "<R>"),
            "--",
            path.replace(&self.root, "<R>")
        ]));
        Ok(true)
    }
    fn commit(&mut self, cwd: &str, message: &str, path: &str) -> Result<bool, String> {
        self.log.push(json!([
            "commit",
            cwd.replace(&self.root, "<R>"),
            "-q",
            "-m",
            message,
            "--",
            path.replace(&self.root, "<R>")
        ]));
        Ok(true)
    }
}

fn read(d: &Path, f: &str) -> Option<String> {
    std::fs::read_to_string(d.join("steward").join(f)).ok()
}

fn docs_snap(root: &Path) -> Value {
    let mut m = Map::new();
    for p in PROJ {
        for f in ["TODO.md", "TOBEDECIDED.md"] {
            let rel = format!("{p}/{f}");
            let v = match std::fs::read(root.join(&rel)) {
                Ok(b) => Value::String(String::from_utf8_lossy(&b).into_owned()),
                Err(_) => Value::Null,
            };
            m.insert(rel, v);
        }
    }
    Value::Object(m)
}

fn put(d: &Path, f: &str, v: &Value) {
    let p = d.join("steward").join(f);
    match v {
        Value::Null => {
            let _ = std::fs::remove_file(&p);
        }
        Value::String(t) => {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, t).unwrap();
        }
        _ => panic!("dosya degeri"),
    }
}

#[test]
fn qa_in_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../../fixtures/qa_in_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    std::fs::write(d.join("settings.json"), g["settings"].to_string()).unwrap();
    let mut expect: HashMap<String, Value> = HashMap::new();
    for (f, t) in g["seed"].as_object().unwrap() {
        put(d, f, t);
        expect.insert(f.clone(), t.clone());
    }
    let rdir = tempfile::tempdir().unwrap();
    let root: PathBuf = std::fs::canonicalize(rdir.path()).unwrap();
    for p in PROJ {
        std::fs::create_dir_all(root.join(p)).unwrap();
    }
    for (f, t) in g["seed_docs"].as_object().unwrap() {
        if let Some(t) = t.as_str() {
            std::fs::write(root.join(f), t).unwrap();
        }
    }
    let root_s = root.to_string_lossy().into_owned();
    let cwds: HashMap<String, String> = PROJ
        .iter()
        .map(|p| (p.to_string(), root.join(p).to_string_lossy().into_owned()))
        .collect();
    let hosts: HashMap<&str, &str> = HashMap::from([("ph", "node_a")]);
    let known_hosts: HashSet<String> = HashSet::new();
    let owned = Map::new();
    let mut n = 0u64;
    let mut hex = move |k: usize| {
        n += 1;
        format!("{:0width$x}", n, width = 2 * k)
    };
    let mut job_red = JobRedSeen::default();

    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        for (f, t) in c["pre"].as_object().unwrap() {
            put(d, f, t);
            expect.insert(f.clone(), t.clone());
        }
        let store = StoreWriter::new(d, "default");
        let reader = store.reader();
        let settings = reader.settings().unwrap();
        let base = reader.config(&settings, "default").unwrap();
        let ccfg = c["cfg"].as_object().unwrap();
        let cfg_of = |sid: &str| {
            let mut cfg = base.clone();
            cfg.sid = sid.into();
            cfg.lang = ccfg
                .get(&format!("lang_{sid}"))
                .and_then(Value::as_str)
                .unwrap_or(if sid == "aux" { "en" } else { "tr" })
                .into();
            cfg.mode = "act".into();
            cfg.brain_name = "degnekci".into();
            cfg.ask_gate = ccfg
                .get("ask_gate")
                .and_then(Value::as_str)
                .unwrap_or("off")
                .into();
            cfg.ask_gate_threshold = ccfg.get("thr").and_then(Value::as_f64).unwrap_or(0.7);
            cfg.ask_gate_owner_projects = ccfg
                .get("owner_projects")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into();
            cfg
        };
        let index = reader.ownership_index(&settings).unwrap();
        let worlds: HashMap<String, _> = ["default", "aux"]
            .iter()
            .map(|sid| {
                let st = reader.state(sid).unwrap_or_default();
                (
                    sid.to_string(),
                    reader.world(sid, &cfg_of(sid), &index, &st, None),
                )
            })
            .collect();
        let env_of = |sid: &str| DocEnv {
            world: worlds.get(sid).unwrap_or(&worlds["default"]),
            remote_actions: false,
            known_hosts: &known_hosts,
            owned: &owned,
        };
        let cwd_of = |p: &str| cwds.get(p).cloned().unwrap_or_default();
        let index_host = |p: &str| index.hosts.get(p).cloned().unwrap_or_default();
        let host_of = |p: &str| hosts.get(p).map(|s| s.to_string()).unwrap_or_default();
        let known = known_sids(reader);
        let args = &c["args"];
        let sid = args["sid"].as_str().unwrap_or("default").to_string();
        let pb = c["pb"].as_str().unwrap().to_string();
        let ctx = QaCtx {
            dir: d,
            sid: &sid,
            now,
            cfg_of: &cfg_of,
            env_of: &env_of,
            cwd_of: &cwd_of,
            index_host: &index_host,
            host_of: &host_of,
            public_base: &pb,
            known_sids: &known,
        };
        let notify_ok = c["notify_ok"].as_bool().unwrap();
        let mut io = NoRemote;
        let mut git = FakeGit {
            root: root_s.clone(),
            log: vec![],
        };
        let notes = RefCell::new(Vec::<Value>::new());
        let diag = RefCell::new(Vec::<Value>::new());
        let dirs = RefCell::new(Vec::<Value>::new());
        let gate_calls = RefCell::new(Vec::<Value>::new());
        let kinds_calls = RefCell::new(Vec::<Value>::new());
        let detail = RefCell::new(Vec::<Value>::new());
        let rw = RefCell::new(Vec::<Value>::new());
        let after = RefCell::new(Vec::<Value>::new());
        let access_calls = RefCell::new(Vec::<Value>::new());
        let mut notify = |s: &str, t: &str| {
            notes.borrow_mut().push(json!([s, t, ""]));
            assert!(!t.contains("/q/"), "{name}: ntfy govdesinde /q/ baglantisi");
            notify_ok
        };
        let mut diagf = |ev: &str, v: Value| {
            let row = if ev == "job_red_feedback_failed" {
                json!([ev, v])
            } else {
                json!([ev, v["id"].as_str().unwrap_or("")])
            };
            diag.borrow_mut().push(row);
        };
        let mut auto_detail = |q: &cops_steward_core::types::Question, s: &str| {
            detail.borrow_mut().push(json!([q.id, s]));
        };
        let gate_spec = c["gate"].clone();
        let mut gate = |payload: &Value| -> Result<Value, String> {
            gate_calls.borrow_mut().push(payload.clone());
            if let Some(id) = gate_spec.get("race").and_then(Value::as_str) {
                let mut dummy = |_: usize| String::new();
                StoreWriter::new(d, "default")
                    .answer_question(
                        Reply {
                            question_id: id,
                            answer: "evet owner",
                            by: "owner_panel",
                            only_open: false,
                            prefix: "",
                        },
                        now,
                        &mut dummy,
                    )
                    .unwrap();
            }
            if let Some(e) = gate_spec.get("raise").and_then(Value::as_str) {
                return Err(e.to_string());
            }
            Ok(gate_spec["reply"].clone())
        };
        let dir_raise = c["dir_raise"].as_str().map(String::from);
        let mut directive = |r: &cops_steward_engine::apply::DirectiveReq| {
            dirs.borrow_mut().push(json!([
                r.project,
                r.text,
                r.start_if_stopped,
                r.reason,
                sid,
                r.actor,
                ["actor", "cfg", "reason", "start_if_stopped"]
            ]));
            match &dir_raise {
                Some(m) => Err(format!("RuntimeError('{m}')")),
                None => Ok(json!({"ok": true})),
            }
        };
        let kinds: Vec<String> = c["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k.as_str().unwrap().to_string())
            .collect();
        let mut job_kinds = |s: &str| {
            kinds_calls.borrow_mut().push(json!(s));
            kinds.clone()
        };
        let mut review_where = |q: &cops_steward_core::types::Question, s: &str| {
            rw.borrow_mut().push(json!([q.id, q.status, s]));
        };
        let mut after_answer = || {
            after.borrow_mut().push(json!("invalidate_summary"));
            after.borrow_mut().push(json!("notify_status_changed"));
        };
        let mut ports = QaPorts {
            io: &mut io,
            git: &mut git,
            notify: &mut notify,
            diag: &mut diagf,
            hex: &mut hex,
            auto_detail: &mut auto_detail,
            answer_gate: if c["gate"].is_null() {
                None
            } else {
                Some(&mut gate)
            },
            directive: &mut directive,
            job_kinds: &mut job_kinds,
            review_where: &mut review_where,
            after_answer: &mut after_answer,
            job_red: &mut job_red,
        };
        let got: Value = match c["kind"].as_str().unwrap() {
            "ask" => {
                http_ask(&ctx, &mut ports, &args["data"]).unwrap_or_else(|e| panic!("{name}: {e}"))
            }
            "answer" => http_answer(&ctx, &mut ports, &args["data"])
                .unwrap_or_else(|e| panic!("{name}: {e}")),
            "page" => {
                let access = c["access"].as_str().map(String::from);
                let check = |p: &str, s: &str| {
                    access_calls.borrow_mut().push(json!([p, s]));
                    access.as_deref() == Some("true")
                };
                let form = (!args["form"].is_null()).then(|| args["form"].clone());
                let (st, html) = question_page(
                    &ctx,
                    &mut ports,
                    args["qid"].as_str().unwrap(),
                    args["key"].as_str().unwrap(),
                    args["token_ok"].as_bool().unwrap(),
                    form.as_ref(),
                    args["sid"].as_str().unwrap(),
                    access
                        .as_ref()
                        .map(|_| &check as &dyn Fn(&str, &str) -> bool),
                )
                .unwrap_or_else(|e| panic!("{name}: {e}"));
                json!([st, html])
            }
            "known_sids" => json!(known),
            k => panic!("{k}"),
        };
        assert_eq!(got, c["res"], "{name}: sonuc");
        assert_eq!(
            Value::Array(notes.borrow().clone()),
            c["notes"],
            "{name}: ntfy"
        );
        assert_eq!(
            Value::Array(diag.borrow().clone()),
            c["diag"],
            "{name}: diag"
        );
        assert_eq!(Value::Array(git.log.clone()), c["git_log"], "{name}: git");
        assert_eq!(
            Value::Array(dirs.borrow().clone()),
            c["dirs"],
            "{name}: direktif"
        );
        assert_eq!(
            Value::Array(gate_calls.borrow().clone()),
            c["gate_calls"],
            "{name}: kapi"
        );
        assert_eq!(
            Value::Array(kinds_calls.borrow().clone()),
            c["kinds_calls"],
            "{name}: turler"
        );
        assert_eq!(
            Value::Array(detail.borrow().clone()),
            c["detail"],
            "{name}: detay"
        );
        assert_eq!(
            Value::Array(rw.borrow().clone()),
            c["rw"],
            "{name}: review_where"
        );
        assert_eq!(
            Value::Array(after.borrow().clone()),
            c["after"],
            "{name}: sonrasi"
        );
        assert_eq!(
            Value::Array(access_calls.borrow().clone()),
            c["access_calls"],
            "{name}: erisim"
        );
        for (f, t) in c["files"].as_object().unwrap() {
            expect.insert(f.clone(), t.clone());
        }
        for f in FILES {
            let want = expect.get(f).cloned().unwrap_or(Value::Null);
            let have = read(d, f).map_or(Value::Null, Value::String);
            assert_eq!(have, want, "{name}: {f}");
        }
        assert_eq!(docs_snap(&root), c["docs_after"], "{name}: proje dosyalari");
    }
}
