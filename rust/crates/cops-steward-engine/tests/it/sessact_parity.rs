//! C8d dilim 30: yerel oturum kolları `handover/respawn/start/stop/idle_close` (`apply::apply` -> `RealEffects::session_kind`) Python `_apply`
//! ile aynı sonuç, çağrı sırası (`_act`/`ensure`/`brain_start`/`give`), state/proje/soru kayıtları, olaylar ve bildirimlerle (`parity/sessact_golden.py`;
//! spawn/kill/devir gönderimi sahte kapı, gerçek süreç/tmux yok).
use cops_steward_core::types::Action;
use cops_steward_engine::apply::{apply, ApplyCfg, DirectiveReq};
use cops_steward_engine::gate::GateOwned;
use cops_steward_engine::localsess::LocalSess;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::realfx::{RealEffects, SessOps};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

struct Script {
    running: Vec<String>,
    waiting: HashMap<String, String>,
    act: Value,
    resolved: HashMap<String, String>,
    ensure: Value,
    brain: Value,
    give: Value,
    label: bool,
    calls: Vec<Value>,
}

struct Ops(Rc<RefCell<Script>>);

fn sess(n: &str) -> LocalSess {
    LocalSess {
        name: n.into(),
        cli: "claude".into(),
        cwd: "/w".into(),
        sid: None,
        pid: 100,
    }
}

impl SessOps for Ops {
    fn running(&mut self, name: &str) -> Option<LocalSess> {
        self.0
            .borrow()
            .running
            .iter()
            .any(|n| n == name)
            .then(|| sess(name))
    }
    fn session_waiting(&mut self, s: &LocalSess) -> String {
        self.0
            .borrow()
            .waiting
            .get(&s.name)
            .cloned()
            .unwrap_or_default()
    }
    fn resolved_local_name(&mut self, name: &str) -> String {
        self.0
            .borrow()
            .resolved
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string())
    }
    fn act_handover(&mut self, name: &str, extra: &str) -> Value {
        let mut s = self.0.borrow_mut();
        s.calls.push(json!(["act", "handover", name, extra, false]));
        s.act
            .get("handover")
            .cloned()
            .unwrap_or(json!({"ok": true}))
    }
    fn act_stop(&mut self, name: &str, exact: bool) -> Value {
        let mut s = self.0.borrow_mut();
        s.calls.push(json!(["act", "stop", name, "", exact]));
        s.act.get("stop").cloned().unwrap_or(json!({"ok": true}))
    }
    fn brain_start_fresh(&mut self) -> Value {
        let mut s = self.0.borrow_mut();
        s.calls.push(json!(["brain_start", true]));
        s.brain.clone()
    }
    fn main_model_effort(&mut self, _p: &str, _n: &str) -> (String, String) {
        ("m1".into(), "e1".into())
    }
    fn ensure_running_fresh_exact(&mut self, name: &str, model: &str, effort: &str) -> Value {
        let mut s = self.0.borrow_mut();
        s.calls
            .push(json!(["ensure", name, model, effort, true, true]));
        s.ensure.clone()
    }
    fn mark_card_stale(&mut self, project: &str) {
        self.0
            .borrow_mut()
            .calls
            .push(json!(["card_stale", project]));
    }
    fn has_periodic_label(&mut self, _p: &str) -> bool {
        self.0.borrow().label
    }
    fn give_directive(&mut self, r: &DirectiveReq) -> Option<Value> {
        let mut s = self.0.borrow_mut();
        s.calls.push(json!([
            "give",
            r.project,
            r.text,
            r.answer,
            r.reason,
            r.session_name,
            r.host,
            r.actor
        ]));
        Some(s.give.clone())
    }
}

#[test]
fn session_arms_match_python() {
    if !crate::in_own_process() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/sessact_golden.json")).unwrap();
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
        let now = c["now"].as_f64().unwrap();
        let state = d.join("steward/state.json");
        match c["pre_state"].as_str().unwrap() {
            // altın dosyada "" = belge YOK (boş dosya bozuk belge sayılırdı)
            "" => drop(std::fs::remove_file(&state)),
            t => std::fs::write(&state, t).unwrap(),
        }
        let st = &c["st"];
        let strs = |k: &str| -> Vec<String> {
            st.get(k)
                .and_then(Value::as_object)
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default()
        };
        let map = |k: &str| -> HashMap<String, String> {
            st.get(k)
                .and_then(Value::as_object)
                .map(|o| {
                    o.iter()
                        .map(|(a, b)| (a.clone(), b.as_str().unwrap().to_string()))
                        .collect()
                })
                .unwrap_or_default()
        };
        let script = Rc::new(RefCell::new(Script {
            running: strs("running"),
            waiting: map("waiting"),
            act: st.get("act").cloned().unwrap_or(json!({})),
            resolved: map("resolved"),
            ensure: st.get("ensure").cloned().unwrap_or(json!({"ok": true})),
            brain: st
                .get("brain")
                .cloned()
                .unwrap_or(json!({"ok": true, "started": true})),
            give: st
                .get("give")
                .cloned()
                .unwrap_or(json!({"ok": true, "name": "x"})),
            label: st.get("label").and_then(Value::as_bool).unwrap_or(false),
            calls: vec![],
        }));
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, "default").unwrap();
        cfg.brain_name = "degnekci".into();
        let projects = reader.projects("default").unwrap();
        let index = reader.ownership_index(&settings).unwrap();
        let world = reader.world(
            "default",
            &cfg,
            &index,
            &reader.state("default").unwrap_or_default(),
            None,
        );
        let acfg = ApplyCfg {
            sid: "default".into(),
            lang: "tr".into(),
            brain_name: "degnekci".into(),
        };
        let gate = GateOwned {
            sid: "default".into(),
            cfg,
            role: "steward".into(),
            world,
            known_hosts: Default::default(),
            fresh_auto: Default::default(),
            fresh_human: Default::default(),
            blueprints: Default::default(),
        };
        let mut hn = c["hex_n"].as_u64().unwrap();
        let notes = Arc::new(Mutex::new(Vec::<String>::new()));
        let n2 = notes.clone();
        let mut fx = RealEffects::new(
            d,
            "default",
            "",
            projects,
            Box::new(move || now),
            Box::new(move |k| {
                hn += 1;
                format!("{:0width$x}", hn, width = 2 * k)
            }),
        )
        .with_gate(gate)
        .with_notifier(Box::new(move |t| {
            n2.lock().unwrap().push(t.to_string());
            true
        }))
        .with_sess(Box::new(Ops(script.clone())));
        if let Some(p) = c["mid"]["project"].as_str() {
            // tick başladıktan SONRA sahip not/faz yazdı: `projects` kopyası bayat
            let fields = c["mid"]["fields"].as_object().unwrap().clone();
            cops_steward_engine::storewrite::StoreWriter::new(d, "default")
                .upsert_project_fields(p, fields, now)
                .unwrap();
        }
        let action = Action {
            kind: c["kind"].as_str().unwrap().into(),
            name: c["tname"].as_str().unwrap().into(),
            reason: c["reason"].as_str().unwrap().into(),
            payload: c["payload"].as_object().cloned().unwrap_or_default(),
        };
        let res = apply(&action, &acfg, &mut fx);
        assert_eq!(res, c["res"], "{name}: sonuç");
        assert_eq!(
            Value::Array(script.borrow().calls.clone()),
            c["calls"],
            "{name}: çağrılar"
        );
        let want: Vec<String> = c["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(*notes.lock().unwrap(), want, "{name}: bildirimler");
        for (f, want) in c["files"].as_object().unwrap() {
            let got = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
    }
}
