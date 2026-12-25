//! C8d dilim 33: `tododoc::todo_record_directive` (yerel TODO.md + uzak `_remote_edit_doc`) Python `_todo_record_directive` ile aynı sonuç, dosya
//! içeriği ve uzak okuma/yazma çağrılarını üretir (`parity/tododoc_golden.py`; uzak host G/Ç sahte, ağ yok).
use cops_steward_engine::reader::Reader;
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::tododoc::{todo_record_directive, DocEnv, TodoReq};
use serde_json::{json, Map, Value};
use std::collections::{HashSet, VecDeque};

struct Fake {
    status: Option<Map<String, Value>>,
    gets: VecDeque<(Value, u16)>,
    get_log: Vec<Value>,
    post: Value,
    post_log: Vec<Value>,
}

impl RemoteIo for Fake {
    fn rows(&mut self, _host: &str) -> Option<Vec<Map<String, Value>>> {
        None
    }
    fn status_fresh(&mut self, _host: &str) -> Option<Map<String, Value>> {
        self.status.clone()
    }
    fn get_raw(&mut self, host: &str, path: &str, params: &Value, _t: f64) -> (Value, u16) {
        self.get_log.push(json!([host, path, params]));
        self.gets.pop_front().unwrap_or((json!({}), 0))
    }
    fn post_raw(&mut self, host: &str, path: &str, body: &Value, _t: f64) -> (Value, u16) {
        self.post_log.push(json!([host, path, body]));
        (self.post.clone(), 200)
    }
}

#[test]
fn todo_record_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/tododoc_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let ldir = d.join("p1work");
    std::fs::create_dir_all(&ldir).unwrap();
    let reader = Reader::new(d);
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        if let Some(t) = c["todo"].as_str() {
            std::fs::write(ldir.join("TODO.md"), t).unwrap();
        }
        if !c["file_before"].as_bool().unwrap() {
            let _ = std::fs::remove_file(ldir.join("TODO.md"));
        }
        let settings = reader.settings().unwrap();
        let cfg = reader.config(&settings, "default").unwrap();
        let projects = reader.projects("default").unwrap();
        let index = reader.ownership_index(&settings).unwrap();
        let world = reader.world(
            "default",
            &cfg,
            &index,
            &reader.state("default").unwrap_or_default(),
            None,
        );
        let known: HashSet<String> = ["node_a", "node_b"].iter().map(|s| s.to_string()).collect();
        let owned = Map::new();
        let env = DocEnv {
            world: &world,
            remote_actions: c["remote_actions"].as_bool().unwrap(),
            known_hosts: &known,
            owned: &owned,
        };
        let status = match c["status"].as_str().unwrap() {
            "fresh" => Some(
                json!({"ok": true, "last_ok_at": now, "sessions": c["sessions"], "closed": c["closed"]}).as_object().unwrap().clone(),
            ),
            _ => None,
        };
        let mut io = Fake {
            status,
            gets: c["gets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|g| (g[0].clone(), g[1].as_u64().unwrap() as u16))
                .collect(),
            get_log: vec![],
            post: c["post"].clone(),
            post_log: vec![],
        };
        let pname = c["pname"].as_str().unwrap();
        let proj = c["project"]
            .as_bool()
            .unwrap()
            .then(|| projects.get(pname))
            .flatten();
        let cwd = if c["cwd_set"].as_bool().unwrap() && pname == "p1" {
            ldir.to_string_lossy().into_owned()
        } else {
            String::new()
        };
        let date = {
            use chrono::TimeZone;
            chrono::Local
                .timestamp_opt(now as i64, 0)
                .single()
                .unwrap()
                .format("%Y-%m-%d")
                .to_string()
        };
        let res = todo_record_directive(
            &env,
            &mut io,
            &TodoReq {
                project: proj,
                text: c["text"].as_str().unwrap(),
                did: c["did"].as_str().unwrap(),
                actor: c["actor"].as_str().unwrap(),
                reason: c["reason"].as_str().unwrap(),
                date: &date,
                cwd: &cwd,
            },
        );
        assert_eq!(res, c["res"].as_str().unwrap(), "{name}: sonuç");
        assert_eq!(Value::Array(io.get_log), c["gets_log"], "{name}: okumalar");
        assert_eq!(
            Value::Array(io.post_log),
            c["posts_log"],
            "{name}: yazımlar"
        );
        let after = std::fs::read_to_string(ldir.join("TODO.md")).ok();
        assert_eq!(
            after.as_deref(),
            c["todo_after"].as_str(),
            "{name}: TODO.md"
        );
    }
}
