//! C8d dilim 9: `apply()` + `RealEffects` + SAHTE varaka, `STEWARD-JOB` kapısı ve hızlı yolda Python `_apply` ile aynı sonucu, aynı submit
//! çağrılarını ve aynı dosyaları üretir (`parity/job_gate_golden.py`). Gerçek servise istek YOK.
use cops_steward_core::types::Action;
use cops_steward_engine::apply::{apply, ApplyCfg};
use cops_steward_engine::jobport::{JobSubmit, Varaka};
use cops_steward_engine::reader::Reader;
use cops_steward_engine::realfx::RealEffects;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct Sim {
    services: Vec<String>,
    kinds: Option<Vec<String>>,
    down: Vec<String>,
    submit: Value,
    submits: Vec<JobSubmit>,
}

struct Fake(Rc<RefCell<Sim>>);

impl Varaka for Fake {
    fn services(&mut self) -> Vec<String> {
        self.0.borrow().services.clone()
    }
    fn kinds(&mut self, svc: &str) -> Option<Vec<String>> {
        let s = self.0.borrow();
        if s.down.iter().any(|d| d == svc) {
            return None;
        }
        s.kinds.clone()
    }
    fn submit(&mut self, req: &JobSubmit) -> Value {
        let mut s = self.0.borrow_mut();
        s.submits.push(req.clone());
        s.submit.clone()
    }
}

#[test]
fn job_gate_and_fast_path_match_python() {
    std::env::set_var("TZ", "UTC"); // üretici de UTC (kapanmış eski işin tarihi yerel saatle yazılır)
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/job_gate_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let cwd = tempfile::tempdir().unwrap();
    for (rel, txt) in g["files"].as_object().unwrap() {
        let p = cwd.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, txt.as_str().unwrap()).unwrap();
    }
    let cwd_s = cwd.path().to_string_lossy().into_owned();
    let cfgd = &g["cfg"];
    let cfg = ApplyCfg {
        sid: cfgd["sid"].as_str().unwrap().into(),
        lang: cfgd["lang"].as_str().unwrap().into(),
        brain_name: cfgd["brain_name"].as_str().unwrap().into(),
    };
    let now = Rc::new(RefCell::new(0.0f64));
    let n = Rc::new(RefCell::new(g["seed_n"].as_u64().unwrap()));
    let sim = Rc::new(RefCell::new(Sim::default()));
    let projects = Reader::new(d).projects("default").unwrap();
    let (n1, now1) = (n.clone(), now.clone());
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
    .with_act(true)
    .with_cwd_resolver(Box::new(move |_| cwd_s.clone()))
    .with_notifier(Box::new(|_| true))
    .with_varaka(Box::new(Fake(sim.clone())));
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        *now.borrow_mut() = c["now"].as_f64().unwrap();
        {
            let mut s = sim.borrow_mut();
            s.services = c["services"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            s.kinds = c["kinds"]
                .as_array()
                .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect());
            s.down = c["down"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            s.submit = c["submit_res"].clone();
            s.submits.clear();
        }
        let a = &c["action"];
        let action = Action {
            kind: a["kind"].as_str().unwrap().into(),
            name: a["name"].as_str().unwrap().into(),
            reason: a["reason"].as_str().unwrap().into(),
            payload: a["payload"].as_object().cloned().unwrap_or_default(),
        };
        let res = apply(&action, &cfg, &mut fx);
        assert_eq!(res, c["result"], "{name}: sonuç");
        let got: Vec<Value> = sim
            .borrow()
            .submits
            .iter()
            .map(|s| json!({"kind": s.kind, "params": s.params, "spec_text": s.spec_text, "files": s.files, "project": s.project, "actor": s.actor}))
            .collect();
        let want: Vec<Value> = c["submits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                let mut o = s.clone();
                o.as_object_mut().unwrap().remove("priority");
                o
            })
            .collect();
        assert_eq!(got, want, "{name}: submit");
        for (f, want) in c["files"].as_object().unwrap() {
            let got = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
    }
}
