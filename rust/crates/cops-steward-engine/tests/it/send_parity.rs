//! C8d dilim 25: `sendfx` + `RealEffects::send/send_fail_result` Python `_send` / `_send_fail_result` / `trust_dialog.classify` ile aynı
//! kararları, olayları ve bildirimleri üretir (`parity/send_golden.py`; tmux sahte: pane metni + gönderim sonucu betikli).
use cops_steward_engine::apply::Effects;
use cops_steward_engine::localsess::{Local, LocalSess};
use cops_steward_engine::realfx::RealEffects;
use cops_steward_engine::sendfx::classify;
use serde_json::Value;
use std::sync::{Arc, Mutex};

struct Fake {
    cli: String,
    pane: Option<String>,
    oks: Arc<Mutex<Vec<bool>>>,
    sent: Arc<Mutex<Vec<(String, String, f64)>>>,
}

impl Local for Fake {
    fn session(&mut self, name: &str) -> Option<LocalSess> {
        Some(LocalSess {
            name: name.into(),
            cli: self.cli.clone(),
            cwd: "/w".into(),
            sid: None,
            pid: 1,
        })
    }
    fn tmux_backed(&mut self, _: u32) -> bool {
        true
    }
    fn pane_ansi(&mut self, _: &str) -> Option<String> {
        None
    }
    fn open_dialog_reason(&mut self, _: &LocalSess) -> String {
        String::new()
    }
    fn capture_plain(&mut self, _: &str) -> Option<String> {
        self.pane.clone()
    }
    fn send_text(&mut self, name: &str, text: &str, settle: f64) -> bool {
        self.sent
            .lock()
            .unwrap()
            .push((name.into(), text.into(), settle));
        let mut o = self.oks.lock().unwrap();
        if o.is_empty() {
            true
        } else {
            o.remove(0)
        }
    }
}

#[test]
fn classify_matches_python() {
    let g: Value = serde_json::from_str(include_str!("../../fixtures/send_golden.json")).unwrap();
    for c in g["classify"].as_array().unwrap() {
        let got = classify(c["text"].as_str().unwrap()).map(|(a, b)| serde_json::json!([a, b]));
        assert_eq!(got.unwrap_or(Value::Null), c["want"], "{}", c["name"]);
    }
}

#[test]
fn send_flow_matches_python() {
    if !crate::in_own_process() {
        return;
    }
    std::env::set_var("TZ", "UTC");
    let g: Value = serde_json::from_str(include_str!("../../fixtures/send_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("steward")).unwrap();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let now = c["now"].as_f64().unwrap();
        let oks = Arc::new(Mutex::new(
            c["oks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_bool().unwrap())
                .collect::<Vec<_>>(),
        ));
        let sent = Arc::new(Mutex::new(vec![]));
        let notes = Arc::new(Mutex::new(Vec::<String>::new()));
        let n2 = notes.clone();
        let mut fx = RealEffects::new(
            dir.path(),
            "default",
            "",
            Default::default(),
            Box::new(move || now),
            Box::new(|_| "00".into()),
        )
        .with_notifier(Box::new(move |t| {
            n2.lock().unwrap().push(t.to_string());
            true
        }))
        .with_local(Box::new(Fake {
            cli: c["cli"].as_str().unwrap().into(),
            pane: c["pane"].as_str().map(str::to_string),
            oks: oks.clone(),
            sent: sent.clone(),
        }));
        let ret = fx.send("s", c["text"].as_str().unwrap());
        assert_eq!(ret, c["ret"].as_bool().unwrap(), "{name}: ret");
        assert_eq!(
            fx.send_fail_result("s"),
            c["fail_result"],
            "{name}: fail_result"
        );
        let want_sent: Vec<(String, String, f64)> = c["sent"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r[0].as_str().unwrap().into(),
                    r[1].as_str().unwrap().into(),
                    r[2].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(*sent.lock().unwrap(), want_sent, "{name}: gönderilen");
        let want_notes: Vec<String> = c["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(*notes.lock().unwrap(), want_notes, "{name}: bildirimler");
        let log = std::fs::read_to_string(dir.path().join("steward/log.jsonl")).unwrap_or_default();
        assert_eq!(log, c["log"].as_str().unwrap(), "{name}: log");
    }
}
