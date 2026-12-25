//! C8d dilim 27: `remotesess::remote_nudge` (+ `remote_session`, `remote_post`) Python `_remote_nudge` ile aynı sonuç, gönderim ve
//! olayları üretir (`parity/remotesess_golden.py`; uzak host G/Ç sahte, ağ yok).
use cops_steward_engine::reader::Reader;
use cops_steward_engine::remotesess::{remote_nudge, RemoteIo};
use cops_steward_engine::storewrite::StoreWriter;
use serde_json::{Map, Value};

struct Fake {
    rows: Option<Vec<Map<String, Value>>>,
    post: (Value, u16),
    posts: Vec<Value>,
    blocked: bool,
}

impl RemoteIo for Fake {
    fn rows(&mut self, _host: &str) -> Option<Vec<Map<String, Value>>> {
        self.rows.clone()
    }
    fn post_raw(&mut self, host: &str, path: &str, body: &Value, timeout: f64) -> (Value, u16) {
        self.posts
            .push(serde_json::json!([host, path, body, timeout]));
        self.post.clone()
    }
    fn blocked(&mut self, _host: &str) -> bool {
        self.blocked
    }
}

#[test]
fn remote_nudge_matches_python() {
    if !crate::in_own_process() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/remotesess_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let reader = Reader::new(d);
    let store = StoreWriter::new(d, "default");
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        std::fs::write(
            d.join("steward/state.json"),
            c["pre_state"].as_str().unwrap(),
        )
        .unwrap();
        let settings = reader.settings().unwrap();
        let cfg = reader.config(&settings, "default").unwrap();
        let index = reader.ownership_index(&settings).unwrap();
        let world = reader.world(
            "default",
            &cfg,
            &index,
            &reader.state("default").unwrap(),
            None,
        );
        let mut io = Fake {
            rows: c["rows"]
                .as_array()
                .map(|a| a.iter().filter_map(|r| r.as_object().cloned()).collect()),
            post: (c["post"][0].clone(), c["post"][1].as_u64().unwrap() as u16),
            posts: vec![],
            blocked: c["blocked"].as_bool().unwrap(),
        };
        let pl = &c["payload"];
        let (res, events) = remote_nudge(
            &mut io,
            &world,
            "default",
            c["tname"].as_str().unwrap(),
            c["host"].as_str().unwrap(),
            pl.get("text").and_then(Value::as_str),
            pl.get("confirm").is_some_and(|v| v.as_bool() == Some(true)),
            pl.get("n").unwrap_or(&Value::Null),
            c["reason"].as_str().unwrap(),
            now,
        );
        assert_eq!(res, c["res"], "{name}: sonuç");
        assert_eq!(Value::Array(io.posts), c["posts"], "{name}: gönderim");
        for (ev, f) in events {
            let f: Vec<(&str, cops_state::Json)> = f
                .iter()
                .map(|(k, v)| (k.as_str(), cops_state::Json::parse(&v.to_string()).unwrap()))
                .collect();
            store.log(&ev, f, now);
        }
        let log = std::fs::read_to_string(d.join("steward/log.jsonl")).unwrap_or_default();
        assert_eq!(log, c["log"].as_str().unwrap(), "{name}: log");
    }
}
