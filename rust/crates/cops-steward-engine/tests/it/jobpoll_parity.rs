//! C8d dilim 19: `jobpoll::jobs_tick` (poll + onay bildirimi) Python `jobs_tick` ile aynı `jobs.json`/log/bildirimleri üretir
//! (`parity/jobpoll_golden.py`; ağ yok: yol -> yanıt tablosu). Geri çekilme durumu durumlar arasında süreç içi kalır.
use cops_steward_engine::jobpoll::{jobs_tick, Backoff, Fetch, SvcErr};
use cops_steward_engine::storewrite::StoreWriter;
use serde_json::Value;

struct Scripted<'a> {
    script: &'a serde_json::Map<String, Value>,
    calls: Vec<String>,
}

impl Fetch for Scripted<'_> {
    fn get(&mut self, _service: &str, path: &str) -> Result<(u16, Value), SvcErr> {
        self.calls.push(path.to_string());
        let leaked = |s: &str| -> &'static str { Box::leak(s.to_string().into_boxed_str()) };
        match self.script.get(path).and_then(Value::as_array) {
            None => Err(("unreachable", "erisilemiyor (yok)".to_string())),
            Some(r) if r[0] == "err" => Err((
                leaked(r[1].as_str().unwrap()),
                r[2].as_str().unwrap().to_string(),
            )),
            Some(r) => Ok((r[1].as_u64().unwrap() as u16, r[2].clone())),
        }
    }
}

#[test]
fn jobs_tick_matches_python() {
    std::env::set_var("TZ", "UTC");
    let g: Value =
        serde_json::from_str(include_str!("../../fixtures/jobpoll_golden.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("steward")).unwrap();
    for (f, t) in g["seed"].as_object().unwrap() {
        if !t.as_str().unwrap().is_empty() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
    }
    let store = StoreWriter::new(d, "default");
    let mut backoff = Backoff::default();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        for (f, t) in c["pre"].as_object().unwrap() {
            std::fs::write(d.join("steward").join(f), t.as_str().unwrap()).unwrap();
        }
        let services = c["services"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let mut fetch = Scripted {
            script: c["script"].as_object().unwrap(),
            calls: vec![],
        };
        let mut notes: Vec<String> = vec![];
        let ran = jobs_tick(
            &store,
            "default",
            &services,
            &mut fetch,
            &mut backoff,
            c["now"].as_f64().unwrap(),
            c["force"].as_bool().unwrap(),
            &|_| String::new(),
            &mut |t| {
                notes.push(t.to_string());
                true
            },
        );
        assert_eq!(ran, c["ran"].as_bool().unwrap(), "{name}: ran");
        let want_calls: Vec<String> = c["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(fetch.calls, want_calls, "{name}: çağrılar");
        let want_notes: Vec<String> = c["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(notes, want_notes, "{name}: bildirimler");
        for (f, want) in c["files"].as_object().unwrap() {
            let got = std::fs::read_to_string(d.join("steward").join(f)).unwrap_or_default();
            assert_eq!(&got, want.as_str().unwrap(), "{name}: {f}");
        }
    }
}
