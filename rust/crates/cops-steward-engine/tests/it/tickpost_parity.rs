//! C8d dilim 15: `tickpost::finish` (planlama-sonrası: state kaydı, günlükler, `would:`, `_journal_done`, `_remember`, doğrulama kuyruğu,
//! `tick` olayı) Python ile aynı dosyaları üretir (`parity/tickpost_golden.py`). Her durumdan sonra state/questions/log/projects BİREBİR eşit.
use cops_steward_core::types::{Action, SessionView};
use cops_steward_engine::reader::Reader;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tickpost::{finish, PostPlan};
use serde_json::{Map, Value};

fn actions(v: &Value) -> Vec<Action> {
    serde_json::from_value(v.clone()).unwrap()
}

#[test]
fn post_steps_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/tickpost_golden.json")).unwrap();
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
        if let Some(pre) = c["pre_state"].as_str() {
            std::fs::write(d.join("steward/state.json"), pre).unwrap();
        }
        let now = c["now"].as_f64().unwrap();
        let acts = actions(&c["actions"]);
        let results = c["results"].as_array().unwrap().clone();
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
        let plan = PostPlan {
            state_before: reader.state("default").unwrap(),
            state_after: c["state_after"].as_object().unwrap().clone(),
            logs: c["logs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| {
                    (
                        l[0].as_str().unwrap().to_string(),
                        l[1].as_object().cloned().unwrap_or_else(Map::new),
                    )
                })
                .collect(),
            dry: actions(&c["dry"]),
            views: serde_json::from_value::<Vec<SessionView>>(c["views"].clone()).unwrap(),
            world: Some(world.clone()),
            projects: Default::default(),
            cfg: None, // denetim ayrı parite (audit_parity)
            main_default: String::new(),
        };
        let mut i = 0;
        let fin = finish(
            &store,
            &plan,
            &acts,
            c["mode"].as_str().unwrap(),
            "engine",
            now,
            &mut |_| {
                i += 1;
                results[i - 1].clone()
            },
        );
        assert_eq!(fin.error, "", "{name}");
        assert_eq!(fin.applied.len(), acts.len(), "{name}");
        let have_recent = Value::Array(cops_steward_engine::tickpost::recent_of(&store));
        assert_eq!(have_recent, c["recent"], "{name}: recent");
        for (f, want) in c["files"].as_object().unwrap() {
            let got = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
    }
}

#[test]
fn state_conflict_blocks_everything() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("steward")).unwrap();
    let store = StoreWriter::new(dir.path(), "default");
    let mut changed = Map::new();
    changed.insert("x".into(), Value::from(1));
    let plan = PostPlan {
        state_before: changed.clone(),
        state_after: changed,
        ..PostPlan::default()
    };
    let a: Vec<Action> = actions(
        &serde_json::json!([{"kind": "directive", "name": "p", "reason": "", "payload": {}}]),
    );
    let mut called = false;
    let fin = finish(&store, &plan, &a, "act", "engine", 1.0, &mut |_| {
        called = true;
        Value::Null
    });
    assert!(!fin.error.is_empty());
    assert!(!called, "çakışmada eylem uygulanmamalı");
}
