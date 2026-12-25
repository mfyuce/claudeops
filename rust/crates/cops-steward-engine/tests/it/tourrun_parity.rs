//! C8d dilim 28: `tourrun::{run_tour, brain_restart_for_stuck_input}` Python ile aynı sonuç, gönderim, tur dosyası + budama, state ve
//! olayları üretir (`parity/tourrun_golden.py`; beyin açma/durdurma/zenginleştirme/araçsız kurtarma sahte kapı, tmux/ağ yok).
use cops_steward_engine::localsess::{Local, LocalSess};
use cops_steward_engine::reader::Reader;
use cops_steward_engine::storewrite::StoreWriter;
use cops_steward_engine::tourrun::{brain_restart_for_stuck_input, run_tour, TourPorts};
use serde_json::{json, Map, Value};

struct Ports {
    start: Value,
    recover: Option<Value>,
    waiting: Option<Value>,
    stop: Value,
    calls: Vec<Value>,
}

impl TourPorts for Ports {
    fn brain_start(&mut self) -> Value {
        self.calls.push(json!("brain_start"));
        self.start.clone()
    }
    fn notools_recover(&mut self) -> Option<Value> {
        self.calls.push(json!("recover"));
        self.recover.clone()
    }
    fn enrich(&mut self, item: &Map<String, Value>) -> Map<String, Value> {
        let mut o = item.clone();
        if item.get("kind").and_then(Value::as_str) != Some("idea") {
            o.insert("phase".into(), json!("planned"));
        }
        o
    }
    fn waiting_refusal(&mut self) -> Option<Value> {
        self.waiting.clone()
    }
    fn stop_brain(&mut self) -> Value {
        self.calls.push(json!("stop"));
        self.stop.clone()
    }
}

struct Fake {
    session: bool,
    backed: bool,
    reason: String,
}

impl Local for Fake {
    fn session(&mut self, name: &str) -> Option<LocalSess> {
        (self.session && name == "degnekci").then(|| LocalSess {
            name: name.into(),
            cli: "claude".into(),
            cwd: "/w".into(),
            sid: None,
            pid: 900,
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
}

fn norm(d: &std::path::Path, s: &str) -> String {
    s.replace(&d.join("steward").to_string_lossy().into_owned(), "<STEW>")
}

#[test]
fn run_tour_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/tourrun_golden.json")).unwrap();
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
        let tours = d.join("steward/workspace/tours");
        for n in c["tours_pre"].as_array().unwrap() {
            std::fs::create_dir_all(&tours).unwrap();
            std::fs::write(tours.join(n.as_str().unwrap()), "old").unwrap();
        }
        let settings = reader.settings().unwrap();
        let mut cfg = reader.config(&settings, "default").unwrap();
        cfg.brain_name = "degnekci".into();
        let items: Vec<Map<String, Value>> = c["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_object().cloned())
            .collect();
        let mut ports = Ports {
            start: c["start"].clone(),
            recover: c["recover"].as_object().map(|_| c["recover"].clone()),
            waiting: None,
            stop: json!({"ok": true}),
            calls: vec![],
        };
        let mut local = Fake {
            session: c["session"].as_bool().unwrap(),
            backed: c["backed"].as_bool().unwrap(),
            reason: c["reason"].as_str().unwrap().into(),
        };
        let mut sent: Vec<Value> = vec![];
        let send_ok = c["send_ok"].as_bool().unwrap();
        let ret = run_tour(
            &mut ports,
            &mut local,
            &store,
            &cfg,
            &items,
            &mut |_l, n, t| {
                sent.push(json!([n, norm(d, t)]));
                send_ok
            },
            now,
        );
        assert_eq!(ret, c["ret"], "{name}: sonuç");
        assert_eq!(Value::Array(sent), c["sent"], "{name}: gönderilen");
        let have: Value = if tours.is_dir() {
            let mut m = Map::new();
            let mut names: Vec<_> = std::fs::read_dir(&tours)
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            for n in names {
                m.insert(
                    n.clone(),
                    json!(norm(d, &std::fs::read_to_string(tours.join(&n)).unwrap())),
                );
            }
            Value::Object(m)
        } else {
            json!({})
        };
        assert_eq!(have, c["tours"], "{name}: tur dosyaları");
        for (f, want) in c["files"].as_object().unwrap() {
            let got = norm(
                d,
                &std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default(),
            );
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
    }
}

#[test]
fn brain_restart_matches_python() {
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/tourrun_golden.json")).unwrap();
    for r in g["restarts"].as_array().unwrap() {
        let mut p = Ports {
            start: json!({"ok": true, "started": true}),
            recover: None,
            waiting: r["waiting"].as_object().map(|_| r["waiting"].clone()),
            stop: r["stop"].clone(),
            calls: vec![],
        };
        let mut slept = vec![];
        let ret = brain_restart_for_stuck_input(&mut p, &mut |s| slept.push(s));
        assert_eq!(ret, r["ret"], "{}", r["name"]);
        let want: Vec<Value> = r["calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c.is_string())
            .cloned()
            .collect();
        assert_eq!(p.calls, want, "{}", r["name"]);
    }
}
