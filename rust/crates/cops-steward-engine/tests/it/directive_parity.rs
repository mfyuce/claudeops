//! C8d dilim 29: `RealEffects::give_directive` (yerel kol) + uyandırma kapısı Python `_give_directive` ile aynı sonuç, gönderim, state,
//! proje/soru kaydı ve olayları üretir (`parity/directive_golden.py`; oturum çözümü/başlatma/durdurma/tmux sahte kapı, gerçek süreç yok).
use cops_steward_engine::apply::{DirectiveReq, Effects};
use cops_steward_engine::gate::GateOwned;
use cops_steward_engine::localsess::{Local, LocalSess};
use cops_steward_engine::reader::Reader;
use cops_steward_engine::realfx::{DirectivePorts, RealEffects};
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Script {
    live: Vec<(String, u32)>,
    live_after: Option<Vec<(String, u32)>>,
    waiting: bool,
    ho_done: bool,
    refusal: Option<Value>,
    stop: Option<Value>,
    ensure: Value,
    born: f64,
    after: bool,
    calls: Vec<Value>,
}

struct Ports(Rc<RefCell<Script>>);

fn sess(n: &(String, u32)) -> LocalSess {
    LocalSess {
        name: n.0.clone(),
        cli: "claude".into(),
        cwd: "/w".into(),
        sid: None,
        pid: n.1,
    }
}

impl DirectivePorts for Ports {
    fn live_sessions(&mut self, _t: &str) -> Vec<LocalSess> {
        let s = self.0.borrow();
        let l = match (&s.live_after, s.after) {
            (Some(a), true) => a,
            _ => &s.live,
        };
        l.iter().map(sess).collect()
    }
    fn running(&mut self, n: &str) -> Option<LocalSess> {
        self.live_sessions(n).into_iter().next()
    }
    fn session_waiting(&mut self, _s: &LocalSess) -> bool {
        self.0.borrow().waiting
    }
    fn live_ho_done(&mut self, _s: &LocalSess) -> bool {
        self.0.borrow().ho_done
    }
    fn start_refusal(&mut self, _t: &str) -> Option<Value> {
        self.0.borrow().refusal.clone()
    }
    fn stop_exact_and_wait(&mut self, name: &str, _t: &str) -> Option<Value> {
        let mut s = self.0.borrow_mut();
        s.calls.push(serde_json::json!(["stop", name]));
        s.stop.clone()
    }
    fn main_model_effort(&mut self, _p: &str, _t: &str) -> (String, String) {
        ("m1".into(), "e1".into())
    }
    fn ensure_running(&mut self, t: &str, m: &str, e: &str, fresh: bool) -> Value {
        let mut s = self.0.borrow_mut();
        s.calls.push(serde_json::json!(["ensure", t, m, e, fresh]));
        s.after = true;
        s.ensure.clone()
    }
    fn proc_born(&mut self, _pid: u32) -> f64 {
        self.0.borrow().born
    }
}

struct Fake {
    backed: bool,
    reason: String,
    send_ok: bool,
    sent: Arc<Mutex<Vec<Value>>>,
    d: String,
    qa: String,
    echo: bool,
    last: String,
}

impl Local for Fake {
    fn session(&mut self, name: &str) -> Option<LocalSess> {
        Some(LocalSess {
            name: name.into(),
            cli: "claude".into(),
            cwd: "/w".into(),
            sid: None,
            pid: 100,
        })
    }
    fn tmux_backed(&mut self, _: u32) -> bool {
        self.backed
    }
    fn pane_ansi(&mut self, _: &str) -> Option<String> {
        None
    }
    fn open_dialog_reason(&mut self, _: &LocalSess) -> String {
        self.reason.clone()
    }
    fn capture_plain(&mut self, _: &str) -> Option<String> {
        Some("\u{2500}\n\u{276f}\u{a0}\n\u{2500}\n  ? for shortcuts\n".into())
    }
    fn capture_ansi(&mut self, _: &str) -> Option<String> {
        Some(if self.echo {
            self.last.clone()
        } else {
            String::new()
        })
    }
    fn send_text(&mut self, name: &str, text: &str, _s: f64) -> bool {
        self.sent.lock().unwrap().push(serde_json::json!([
            name,
            text.replace(&self.d, "<STEW>").replace(&self.qa, "<QA>")
        ]));
        self.last = text.to_string();
        self.send_ok
    }
}

#[test]
fn give_directive_matches_python() {
    if !crate::in_own_process() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/directive_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(
                d.join("steward").join(f),
                t.as_str()
                    .unwrap()
                    .replace("<QA>", &d.join("qa").to_string_lossy()),
            )
            .unwrap();
        }
    }
    let stew = d.join("steward").to_string_lossy().into_owned();
    let qa = d.join("qa").to_string_lossy().into_owned();
    std::fs::create_dir_all(format!("{qa}/p1-prv")).unwrap();
    std::fs::write(format!("{qa}/p1-prv/SORU-CEVAP.md"), "# QA\n").unwrap();
    let reader = Reader::new(d);
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        let st = &c["st"];
        if let Some(prime) = c["prime"].as_object() {
            cops_steward_engine::storewrite::StoreWriter::new(d, "default")
                .edit_state(|s| {
                    for (k, v) in prime {
                        s.insert(k.clone(), v.clone());
                    }
                })
                .unwrap();
        }
        let script = Rc::new(RefCell::new(Script {
            live: lv(&st["live"]),
            live_after: st.get("live_after").filter(|v| !v.is_null()).map(lv),
            waiting: st.get("waiting").and_then(Value::as_bool).unwrap_or(false),
            ho_done: st.get("ho_done").and_then(Value::as_bool).unwrap_or(false),
            refusal: st.get("refusal").filter(|v| !v.is_null()).cloned(),
            stop: st.get("stop").filter(|v| !v.is_null()).cloned(),
            ensure: st
                .get("ensure")
                .cloned()
                .unwrap_or(serde_json::json!({"ok": true, "started": true})),
            born: st.get("born").and_then(Value::as_f64).unwrap_or(1700.0),
            ..Script::default()
        }));
        let sent = Arc::new(Mutex::new(vec![]));
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, "default").unwrap();
        cfg.brain_name = "degnekci".into();
        cfg.wake_gate = c["gate"].as_str().unwrap().into();
        cfg.wake_repeat_minutes = 240;
        cfg.wake_max_per_day = 2;
        cfg.brain_wake_max_per_day = 6;
        let projects = reader.projects("default").unwrap();
        let index = reader.ownership_index(&settings).unwrap();
        let world = reader.world(
            "default",
            &cfg,
            &index,
            &reader.state("default").unwrap(),
            None,
        );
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
        let mut fx = RealEffects::new(
            d,
            "default",
            "",
            projects,
            Box::new(move || now),
            Box::new(|_| "00".into()),
        )
        .with_gate(gate)
        .with_local(Box::new(Fake {
            backed: st.get("backed").and_then(Value::as_bool).unwrap_or(true),
            reason: c["dlg"].as_str().unwrap().into(),
            send_ok: st.get("send_ok").and_then(Value::as_bool).unwrap_or(true),
            sent: sent.clone(),
            d: stew.clone(),
            qa: qa.clone(),
            echo: st.get("pane").and_then(Value::as_str) == Some("echo"),
            last: String::new(),
        }))
        .with_sleeper(Box::new(|_| {}))
        .with_directive(Box::new(Ports(script.clone())));
        let req = DirectiveReq {
            project: "p1".into(),
            text: c["text"].as_str().unwrap().into(),
            answer: c["answer"].as_str().map(str::to_string),
            more: c["more"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect(),
            start_if_stopped: c["start"].as_bool().unwrap(),
            reason: c["reason"].as_str().unwrap().into(),
            session_name: c["session_name"].as_str().unwrap().into(),
            host: String::new(),
            actor: c["actor"].as_str().unwrap().into(),
            verify: c["verify"].as_bool().unwrap(),
        };
        let res = fx.give_directive(&req);
        assert_eq!(res, c["res"], "{name}: sonuç");
        assert_eq!(
            Value::Array(sent.lock().unwrap().clone()),
            c["sent"],
            "{name}: gönderilen"
        );
        assert_eq!(
            Value::Array(script.borrow().calls.clone()),
            c["calls"],
            "{name}: çağrılar"
        );
        for (f, want) in c["files"].as_object().unwrap() {
            let got = std::fs::read_to_string(d.join("steward").join(f))
                .unwrap_or_default()
                .replace(&stew, "<STEW>")
                .replace(&qa, "<QA>");
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
        let got_qa = std::fs::read_to_string(format!("{qa}/p1-prv/SORU-CEVAP.md"))
            .unwrap()
            .replace(&stew, "<STEW>")
            .replace(&qa, "<QA>");
        assert_eq!(got_qa, c["qa"].as_str().unwrap(), "{name}: SORU-CEVAP");
    }
}

fn lv(v: &Value) -> Vec<(String, u32)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x[0].as_str().unwrap().to_string(),
                x[1].as_u64().unwrap() as u32,
            )
        })
        .collect()
}
