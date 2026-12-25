//! C8d dilim 35: `tododoc::{remote_append_idea, remote_raw_card, remote_file_head}` Python ile aynı sonuç, uzak okuma (zaman aşımı dahil) ve yazımları
//! üretir (`parity/remotedoc_golden.py`; uzak host G/Ç ve saat sahte, ağ yok).
use cops_steward_engine::reader::Reader;
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::tododoc::{remote_append_idea, remote_file_head, remote_raw_card, DocEnv};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};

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
fn remote_docs_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/remotedoc_golden.json")).unwrap();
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
        let known: HashSet<String> = ["node_a", "node_b"].iter().map(|s| s.to_string()).collect();
        let owned = Map::new();
        let env = DocEnv {
            world: &world,
            remote_actions: c["remote_actions"].as_bool().unwrap(),
            known_hosts: &known,
            owned: &owned,
        };
        // `status_fresh`: bayat/yok host = None (tazelik kararı gerçek bağda; burada sahte)
        let status = (c["status"] == "fresh").then(|| {
            json!({"ok": true, "last_ok_at": now, "sessions": c["sessions"], "closed": c["closed"]})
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
        let a = &c["args"];
        let tname = c["tname"].as_str().unwrap();
        let got: Value = match c["kind"].as_str().unwrap() {
            "append" => json!(remote_append_idea(
                &env,
                &mut io,
                "node_a",
                tname,
                a["fname"].as_str().unwrap(),
                a["id"].as_str().unwrap(),
                a["text"].as_str().unwrap(),
                a["stamp"].as_str().unwrap(),
                a["dry"].as_bool().unwrap(),
            )),
            "head" => {
                let (t, cut, ok) = remote_file_head(
                    &mut io,
                    "node_a",
                    tname,
                    a["path"].as_str().unwrap(),
                    a["max"].as_u64().unwrap() as usize,
                    a["budget"].as_f64().unwrap(),
                );
                json!([t, cut, ok])
            }
            _ => {
                let mut mono: VecDeque<f64> = c["mono"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_f64().unwrap())
                    .collect();
                let r = remote_raw_card(
                    &env,
                    &mut io,
                    "node_a",
                    tname,
                    a["budget"].as_f64().unwrap(),
                    &mut || mono.pop_front().unwrap_or(f64::MAX),
                );
                r.map_or(Value::Null, |card| serde_json::to_value(card).unwrap())
            }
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
