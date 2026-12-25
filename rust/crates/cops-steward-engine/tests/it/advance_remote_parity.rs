//! C8d dilim 34: uzak projeli ilerletme adayları (`extras::advance_candidates` + `tododoc::RemoteTodo`) Python `_advance_candidates` ile aynı satırları ve
//! uzak TODO okumalarını üretir (`parity/advance_remote_golden.py`; uzak host G/Ç sahte, ağ yok).
use cops_steward_engine::extras::advance_candidates;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::remotesess::RemoteIo;
use cops_steward_engine::tododoc::{DocEnv, RemoteTodo};
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

struct Fake {
    status: HashMap<String, Map<String, Value>>,
    gets: HashMap<String, (Value, u16)>,
    log: Vec<Value>,
}

impl RemoteIo for Fake {
    fn rows(&mut self, _h: &str) -> Option<Vec<Map<String, Value>>> {
        None
    }
    fn status_fresh(&mut self, host: &str) -> Option<Map<String, Value>> {
        self.status.get(host).cloned()
    }
    fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
        (json!({"ok": false}), 0)
    }
    fn get_raw(&mut self, host: &str, path: &str, params: &Value, _t: f64) -> (Value, u16) {
        self.log.push(json!([host, path, params]));
        let name = params["name"].as_str().unwrap_or("");
        self.gets.get(name).cloned().unwrap_or((json!({}), 0))
    }
}

#[test]
fn remote_advance_candidates_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/advance_remote_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let root = d.to_string_lossy().into_owned();
    std::fs::create_dir_all(d.join("p1")).unwrap();
    std::fs::write(
        d.join("p1/TODO.md"),
        "# TODO\n- [ ] (review f1) [P1] yer: baslik\n",
    )
    .unwrap();
    let reader = Reader::new(d);
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        let findings =
            serde_json::from_str::<Value>(&c["findings"].to_string().replace("<ROOT>", &root))
                .unwrap();
        std::fs::create_dir_all(reader.root("rv")).unwrap();
        std::fs::write(
            reader.root("rv").join("findings.json"),
            findings.to_string(),
        )
        .unwrap();
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, "default").unwrap();
        cfg.advance_findings = true;
        cfg.remote_actions = c["remote_actions"].as_bool().unwrap();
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
            remote_actions: cfg.remote_actions,
            known_hosts: &known,
            owned: &owned,
        };
        let mut io = Fake {
            status: c["sessions_by_host"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(h, rows)| {
                    (
                        h.clone(),
                        json!({"ok": true, "last_ok_at": now, "sessions": rows, "closed": []})
                            .as_object()
                            .unwrap()
                            .clone(),
                    )
                })
                .collect(),
            gets: c["gets"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), (v[0].clone(), v[1].as_u64().unwrap() as u16)))
                .collect(),
            log: vec![],
        };
        let host_of = |n: &str| world.hosts.get(n).cloned().unwrap_or_default();
        let cwd_of = |n: &str| {
            if n == "p1" {
                d.join("p1").to_string_lossy().into_owned()
            } else {
                String::new()
            }
        };
        let rt = RemoteTodo {
            env: &env,
            io: RefCell::new(&mut io),
            host_of: &host_of,
            cache: RefCell::new(HashMap::new()),
        };
        let remote = |p: &str, f: &str| rt.status(p, f);
        let rows = advance_candidates(
            &reader,
            &cfg,
            &["rv".to_string()],
            &world,
            &cwd_of,
            Some(&remote),
        )
        .unwrap();
        let got = Value::Array(rows.into_iter().map(Value::Object).collect());
        let want: Value =
            serde_json::from_str(&c["res"].to_string().replace("<ROOT>", &root)).unwrap();
        assert_eq!(got, want, "{name}: adaylar");
        drop(rt);
        assert_eq!(Value::Array(io.log), c["gets_log"], "{name}: uzak okumalar");
    }
}
