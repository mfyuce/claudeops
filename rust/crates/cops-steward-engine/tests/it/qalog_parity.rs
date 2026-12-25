//! C8d dilim 38: `qalog::append_qa` Python ile aynı sonuç ve dosya içeriği (`parity/qalog_golden.py`; TZ=UTC).
use cops_steward_engine::qalog::append_qa;
use serde_json::Value;

#[test]
fn append_qa_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../../fixtures/qalog_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let proj = c["proj"].as_str().unwrap();
        let base = if proj.is_empty() {
            String::new()
        } else {
            dir.path().join(proj).to_string_lossy().into_owned()
        };
        let prv = format!("{base}-prv");
        let _ = std::fs::remove_dir_all(&prv);
        match c["prv"].as_str().unwrap() {
            "file" => {
                std::fs::create_dir_all(&prv).unwrap();
                std::fs::write(format!("{prv}/SORU-CEVAP.md"), "# QA\n- eski\n").unwrap();
            }
            "nofile" => std::fs::create_dir_all(&prv).unwrap(),
            "isdir" => std::fs::create_dir_all(format!("{prv}/SORU-CEVAP.md")).unwrap(),
            _ => {}
        }
        let lp = format!(
            "{}{}{}",
            c["pre"].as_str().unwrap(),
            base,
            c["post"].as_str().unwrap()
        );
        let got = append_qa(
            &lp,
            c["kind"].as_str().unwrap(),
            c["actor"].as_str().unwrap(),
            c["text"].as_str().unwrap(),
            c["ref"].as_str().unwrap(),
            c["now"].as_f64().unwrap(),
        );
        assert_eq!(Value::Bool(got), c["res"], "{name}: sonuc");
        let after = std::fs::read_to_string(format!("{prv}/SORU-CEVAP.md")).ok();
        assert_eq!(after.as_deref(), c["after"].as_str(), "{name}: dosya");
    }
}
