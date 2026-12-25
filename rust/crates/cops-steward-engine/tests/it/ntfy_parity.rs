//! C8d dilim 4b: `ntfy::plan` Python `_notify`in gönderdiği istekle aynı (`parity/ntfy_golden.py` -> `fixtures/ntfy_golden.json`).
use cops_steward_engine::ntfy;
use serde_json::Value;

#[test]
fn ntfy_plan_matches_python() {
    let g: Value = serde_json::from_str(include_str!("../../fixtures/ntfy_golden.json")).unwrap();
    for c in g.as_array().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        if let Some(f) = c["file"].as_str() {
            std::fs::write(dir.path().join("ntfy_topic.txt"), f).unwrap();
        }
        let got = ntfy::plan(
            dir.path(),
            c["sid"].as_str().unwrap(),
            c["cfg_topic"].as_str().unwrap(),
            c["text"].as_str().unwrap(),
            c["click"].as_str().unwrap(),
        );
        let name = c["name"].as_str().unwrap();
        assert_eq!(got.is_some(), c["ret"].as_bool().unwrap(), "{name}: ret");
        if let (Some(p), Some(w)) = (got, c["posted"].as_object()) {
            assert_eq!(p.url, w["url"].as_str().unwrap(), "{name}: url");
            assert_eq!(p.title, w["title"].as_str().unwrap(), "{name}: title");
            assert_eq!(p.click.as_deref(), w["click"].as_str(), "{name}: click");
            assert_eq!(p.body, w["body"].as_str().unwrap(), "{name}: body");
        }
    }
}
