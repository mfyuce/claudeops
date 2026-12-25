//! C8d dilim 22: `audit::{audit_fable_rule, audit_upper_main}` Python denetimleriyle aynı günlük/state'i üretir (`parity/audit_golden.py`).
use cops_steward_core::types::SessionView;
use cops_steward_engine::audit::{audit_fable_rule, audit_upper_main, UpperIn};
use cops_steward_engine::reader::Reader;
use cops_steward_engine::storewrite::StoreWriter;
use serde_json::Value;

#[test]
fn audits_match_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../../fixtures/audit_golden.json")).unwrap();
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
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, "default").unwrap();
        cfg.upper_main_warn = c["warn"].as_bool().unwrap();
        let projects = reader.projects("default").unwrap();
        let index = reader.ownership_index(&settings).unwrap();
        let world = reader.world(
            "default",
            &cfg,
            &index,
            &reader.state("default").unwrap(),
            None,
        );
        let views: Vec<SessionView> = serde_json::from_value(c["views"].clone()).unwrap();
        let usage = (!c["usage"].is_null()).then(|| c["usage"].clone());
        audit_fable_rule(&store, usage.as_ref(), now);
        audit_upper_main(
            &store,
            &UpperIn {
                cfg: &cfg,
                views: &views,
                projects: &projects,
                world: &world,
                main_default: "claude-sonnet-5-5",
            },
            now,
        );
        for (f, want) in c["files"].as_object().unwrap() {
            let got = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
    }
}
