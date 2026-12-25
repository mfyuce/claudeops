//! C8d dilim 26: `gate::{target, remote_denied, locate}` Python `_target` / `_remote_denied` / `_locate` ile aynı karar, sonuç ve
//! (saatte bir tekrarsız) `target_denied` olaylarını üretir (`parity/gate_golden.py`; host kaydı/tazelik anlık görüntüsü sahte).
use cops_steward_engine::gate::{locate, target_live, GateEnv};
use cops_steward_engine::reader::Reader;
use cops_steward_engine::storewrite::StoreWriter;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

fn set(v: &Value) -> HashSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn gates_match_python() {
    if !crate::in_own_process() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../../fixtures/gate_golden.json")).unwrap();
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
        let sid = c["sid"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, sid).unwrap();
        cfg.remote_actions = c["remote_actions"].as_bool().unwrap();
        cfg.brain_name = "degnekci".into();
        let projects = reader.projects("default").unwrap();
        let index = reader.ownership_index(&settings).unwrap();
        let mut world = reader.world(sid, &cfg, &index, &reader.state("default").unwrap(), None);
        for (k, v) in c["owned"].as_object().unwrap() {
            world.owned.insert(k.clone(), v.as_str().unwrap().into());
        }
        let inst: HashMap<String, String> = c["inst"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v["blueprint"].as_str().unwrap().to_string()))
            .collect();
        let (known, fresh, human) = (set(&c["known"]), set(&c["fresh"]), set(&c["human_fresh"]));
        let bp = |n: &str| inst.get(n).cloned();
        let env = GateEnv {
            sid,
            cfg: &cfg,
            role: c["role"].as_str().unwrap(),
            world: &world,
            projects: &projects,
            known_hosts: &known,
            fresh_auto: &fresh,
            fresh_human: &human,
            blueprint_of: &bp,
            now,
        };
        let tname = c["tname"].as_str().unwrap();
        let running = set(&c["running"]);
        let denied = target_live(
            &env,
            tname,
            c["actor"].as_str().unwrap(),
            c["kind"].as_str().unwrap(),
            c["host"].as_str(),
            c["owned_now"].as_object().map(|m| {
                m.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                    .collect()
            }),
            &mut |n| running.contains(n),
        );
        assert_eq!(
            denied
                .as_ref()
                .map(|d| d.result.clone())
                .unwrap_or(Value::Null),
            c["res"],
            "{name}: sonuç"
        );
        assert_eq!(
            if cops_steward_core::identity::valid_name(tname) {
                locate(tname, &projects, &world)
            } else {
                String::new()
            },
            c["locate"].as_str().unwrap(),
            "{name}: locate"
        );
        if let Some(ev) = denied.and_then(|d| d.event) {
            let f: Vec<(&str, cops_state::Json)> =
                ev.1.iter()
                    .map(|(k, v)| (k.as_str(), cops_state::Json::parse(&v.to_string()).unwrap()))
                    .collect();
            StoreWriter::new(d, sid).log(&ev.0, f, now); // py: `paths=sid` (kimliğin KENDİ günlüğü)
        }
        let log = std::fs::read_to_string(d.join("steward/log.jsonl")).unwrap_or_default();
        assert_eq!(log, c["log"].as_str().unwrap(), "{name}: log");
    }
}
