//! C8d dilim 23: `jobpoll::kick_delivery` KARARI Python `_kick_delivery` ile aynı (`parity/kick_golden.py`; ara tick'in kendisi çağıranda).
use cops_steward_engine::jobpoll::{kick_delivery, Kicks};
use cops_steward_engine::storewrite::StoreWriter;
use serde_json::Value;

#[test]
fn kick_decisions_match_python() {
    let g: Value = serde_json::from_str(include_str!("../../fixtures/kick_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("steward")).unwrap();
    let store = StoreWriter::new(dir.path(), "default");
    let mut kicks = Kicks::default();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        std::fs::write(dir.path().join("steward/jobs.json"), c["jobs"].to_string()).unwrap();
        let got = kick_delivery(
            &store,
            "default",
            c["mode"].as_str().unwrap(),
            c["enabled"].as_bool().unwrap(),
            &mut kicks,
            c["now"].as_f64().unwrap(),
        );
        assert_eq!(got, c["ret"].as_bool().unwrap(), "{name}");
    }
}
