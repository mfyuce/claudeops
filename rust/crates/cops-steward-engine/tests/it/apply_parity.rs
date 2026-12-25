//! C8d: Python `_apply` (sahte yan etkilerle, `parity/apply_golden.py`) ile Rust `apply::apply` (`Recorder`) çağrı günlüğü
//! ve dönüş değeri BİREBİR eşit olmalı.
use cops_steward_core::types::Action;
use cops_steward_engine::apply::{apply, ApplyCfg, Recorder};
use serde_json::Value;

#[test]
fn apply_matches_python_call_log() {
    let raw = include_str!("../../fixtures/apply_golden.json");
    let cases: Vec<Value> = serde_json::from_str(raw).unwrap();
    assert!(cases.len() > 40);
    let mut bad = Vec::new();
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let a = &c["action"];
        let action = Action {
            kind: a["kind"].as_str().unwrap().into(),
            name: a["name"].as_str().unwrap().into(),
            reason: a["reason"].as_str().unwrap().into(),
            payload: a["payload"].as_object().cloned().unwrap_or_default(),
        };
        let cfg = ApplyCfg {
            sid: c["cfg"]["sid"].as_str().unwrap().into(),
            lang: c["cfg"]["lang"].as_str().unwrap().into(),
            brain_name: c["cfg"]["brain_name"].as_str().unwrap().into(),
        };
        let mut r = Recorder::from_setup(&c["setup"]);
        let res = apply(&action, &cfg, &mut r);
        let want_calls = &c["calls"];
        let got_calls = Value::Array(r.j.clone());
        if &got_calls != want_calls || res != c["result"] {
            bad.push(format!(
                "{name}:\n  py  calls={want_calls} result={}\n  rs  calls={got_calls} result={res}",
                c["result"]
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} vaka ayrıştı:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
