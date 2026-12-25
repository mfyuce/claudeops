//! C8d dilim 6: `apply()` + `RealEffects` Python `_apply` ile aynı sonucu, aynı ntfy metinlerini ve aynı dosyaları üretir
//! (`parity/real_apply_golden.py` -> `fixtures/real_apply_golden.json`).
use cops_steward_core::types::Action;
use cops_steward_engine::apply::{apply, ApplyCfg};
use cops_steward_engine::reader::Reader;
use cops_steward_engine::realfx::RealEffects;
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn real_effects_match_python_apply() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/real_apply_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let cfgd = &g["cfg"];
    let cfg = ApplyCfg {
        sid: cfgd["sid"].as_str().unwrap().into(),
        lang: cfgd["lang"].as_str().unwrap().into(),
        brain_name: cfgd["brain_name"].as_str().unwrap().into(),
    };
    let now = Rc::new(RefCell::new(0.0f64));
    let n = Rc::new(RefCell::new(g["seed_n"].as_u64().unwrap()));
    let notes: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
    let projects = Reader::new(d).projects("default").unwrap();
    let (n1, now1, notes1) = (n.clone(), now.clone(), notes.clone());
    let mut fx = RealEffects::new(
        d,
        "default",
        "",
        projects,
        Box::new(move || *now1.borrow()),
        Box::new(move |k| {
            *n1.borrow_mut() += 1;
            format!("{:0width$x}", *n1.borrow(), width = 2 * k)
        }),
    )
    .with_notifier(Box::new(move |t| {
        notes1.borrow_mut().push(t.to_string());
        true
    }));
    let _ = n;
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        *now.borrow_mut() = c["now"].as_f64().unwrap();
        notes.borrow_mut().clear();
        let a = &c["action"];
        let action = Action {
            kind: a["kind"].as_str().unwrap().into(),
            name: a["name"].as_str().unwrap().into(),
            reason: a["reason"].as_str().unwrap().into(),
            payload: a["payload"].as_object().cloned().unwrap_or_default(),
        };
        let res = apply(&action, &cfg, &mut fx);
        assert_eq!(res, c["result"], "{name}: sonuç");
        assert_eq!(
            Value::from(notes.borrow().clone()),
            c["notes"],
            "{name}: ntfy"
        );
        for (f, want) in c["files"].as_object().unwrap() {
            let got = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
    }
}
