//! C8d dilim 36: `tododoc::{remote_last_exchange, remote_read_context}` Python ile aynı sonuç, uzak okuma (zaman aşımı dahil) ve yazımları
//! üretir (`parity/remotectx_golden.py`; uzak host G/Ç ve saat sahte, ağ yok).
use cops_steward_engine::reader::Reader;
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::tododoc::{
    remote_last_exchange, remote_read_context, DocEnv, CONTEXT_DOCS, DOC_HEAD_CHARS,
};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};

struct Fake {
    status: Option<Map<String, Value>>,
    raw: Option<Map<String, Value>>,
    gets: HashMap<String, Vec<(Value, u16)>>,
    get_log: Vec<Value>,
    post: Value,
    post_log: Vec<Value>,
}

impl RemoteIo for Fake {
    fn rows(&mut self, _h: &str) -> Option<Vec<Map<String, Value>>> {
        let st = self.status.as_ref()?;
        Some(
            st["sessions"]
                .as_array()?
                .iter()
                .filter_map(|r| r.as_object().cloned())
                .collect(),
        )
    }
    fn status_any(&mut self, _h: &str) -> Option<Map<String, Value>> {
        self.raw.clone()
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
fn remote_context_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../fixtures/remotectx_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let reader = Reader::new(d);
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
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
        let known: HashSet<String> = ["ulak_31", "yuhem"].iter().map(|s| s.to_string()).collect();
        let owned = Map::new();
        let env = DocEnv {
            world: &world,
            remote_actions: c["remote_actions"].as_bool().unwrap(),
            known_hosts: &known,
            owned: &owned,
        };
        let raw = (c["status"] != "none").then(|| {
            let t = if c["status"] == "fresh" {
                now
            } else {
                now - 600.0
            };
            json!({"ok": true, "last_ok_at": t, "sessions": c["sessions"], "closed": c["closed"]})
                .as_object()
                .unwrap()
                .clone()
        });
        let status = if c["status"] == "fresh" {
            raw.clone()
        } else {
            None
        };
        let mut io = Fake {
            status,
            raw,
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
        let a = &c["args"];
        let tname = c["tname"].as_str().unwrap();
        let mut mono: VecDeque<f64> = c["mono"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let got: Value = match c["kind"].as_str().unwrap() {
            "last" => {
                remote_last_exchange(&mut io, "ulak_31", tname, a["budget"].as_f64().unwrap())
            }
            _ => remote_read_context(
                &env,
                &mut io,
                "ulak_31",
                tname,
                a["want_docs"].as_bool().unwrap(),
                CONTEXT_DOCS,
                DOC_HEAD_CHARS,
                &mut || mono.pop_front().unwrap_or(f64::MAX),
            ),
        };
        assert_eq!(got, c["res"], "{name}: sonuç");
        assert_eq!(Value::Array(io.get_log), c["gets_log"], "{name}: okumalar");
        assert_eq!(
            Value::Array(io.post_log),
            c["posts_log"],
            "{name}: yazımlar"
        );
    }
}
