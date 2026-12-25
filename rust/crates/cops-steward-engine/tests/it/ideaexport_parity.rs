//! C8d dilim 37: `ideaexport::idea_export` Python ile aynı sonuç, uzak okuma (zaman aşımı dahil) ve yazımları
//! üretir (`parity/ideaexport_golden.py`; uzak host G/Ç ve saat sahte, ağ yok).
use cops_steward_engine::ideaexport::{idea_export, ExportCtx};
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tododoc::DocEnv;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

struct Fake {
    status: Option<Map<String, Value>>,
    gets: HashMap<String, Vec<(Value, u16)>>,
    get_log: Vec<Value>,
    post: Value,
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
        (self.post.clone(), 200)
    }
}

#[test]
fn idea_export_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/ideaexport_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let p1 = d.join("proj").join("p1");
    std::fs::create_dir_all(&p1).unwrap();
    let p1s = p1.to_string_lossy().into_owned();
    let p2s = d
        .join("proj")
        .join("p2_missing")
        .to_string_lossy()
        .into_owned();
    let cwd_of = move |n: &str| match n {
        "p1" => p1s.clone(),
        "p2" => p2s.clone(),
        _ => String::new(),
    };
    let writer = StoreWriter::new(d, "default");
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        if let Some(pj) = c["projects_json"].as_str() {
            std::fs::write(d.join("steward").join("projects.json"), pj).unwrap();
        }
        for f in ["TODO.md", "TOBEDECIDED.md"] {
            let _ = std::fs::remove_file(p1.join(f));
            if let Some(t) = c["local"][f].as_str() {
                std::fs::write(p1.join(f), t).unwrap();
            }
        }
        let reader = writer.reader();
        let settings = reader.settings().unwrap();
        let cfg = reader.config(&settings, "default").unwrap();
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
        let status = (c["status"] == "fresh").then(|| {
            json!({"ok": true, "last_ok_at": now, "sessions": [{"name": "p320261214", "running": true, "cwd": "/srv/p3", "tmux": true, "cli": "claude"}], "closed": []})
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
            post: c["post"].clone(),
            post_log: vec![],
        };
        let ctx = ExportCtx {
            env: &env,
            writer: &writer,
            sid: "default",
            observe: c["mode"] == "observe",
            stamp: "2023-11-14",
            now,
            cwd_of: &cwd_of,
        };
        let got = idea_export(&ctx, &mut io, &c["data"]);
        assert_eq!(got, c["res"], "{name}: sonuc");
        for f in ["TODO.md", "TOBEDECIDED.md"] {
            let after = std::fs::read_to_string(p1.join(f)).ok();
            assert_eq!(after.as_deref(), c["after"][f].as_str(), "{name}: {f}");
        }
        for (f, t) in c["state"].as_object().unwrap() {
            let have = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
            assert_eq!(have, t.as_str().unwrap(), "{name}: {f}");
        }
        assert_eq!(Value::Array(io.get_log), c["gets_log"], "{name}: okumalar");
        assert_eq!(
            Value::Array(io.post_log),
            c["posts_log"],
            "{name}: yazimlar"
        );
    }
}
