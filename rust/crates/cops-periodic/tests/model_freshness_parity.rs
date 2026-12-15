//! C7 kalanı: `model_freshness` Python'la aynı (`parity/model_freshness_golden.py` -> `fixtures/model_freshness.json`): `_is_due` (24 sa eşiği,
//! bozuk/aware/str olmayan tarih), `_fetch_live_models` (argv, yanıt ayrıştırma), `_run_check_once` + `_loop` turu (önek denetimi, enabled/disabled,
//! `checked_at` yalnız başarıda, yazılan `claude_models.json` BAYTLARI, durum belgesi, `diag.log`).
mod common;
use common::{dec, enc};
use cops_periodic::model_freshness::{
    check_tick, fetch_live_models, from_isoformat, is_due, isoformat_seconds, run_check_once,
    Clock, Fetch, RunOut, Runner, CHECK_PROMPT,
};
use cops_state::json::{Json, Map};
use cops_state::statedocs::Backend;
use cops_state::{StateDir, StateDocs};
use serde_json::Value;
use std::cell::{Cell, RefCell};

struct Fixed(i64);
impl Clock for Fixed {
    fn now_local_micros(&self) -> i64 {
        self.0
    }
}

fn fx() -> Value {
    serde_json::from_str(include_str!("../fixtures/model_freshness.json")).unwrap()
}

#[test]
fn prompt_is_python_prompt() {
    assert_eq!(fx()["prompt"].as_str().unwrap(), CHECK_PROMPT);
}

#[test]
fn is_due_matches_python() {
    let g = fx();
    for c in g["is_due"].as_array().unwrap() {
        let Json::Object(state) = dec(&c["state"]) else {
            panic!("durum nesne")
        };
        let clock = Fixed(c["now_micros"].as_i64().unwrap());
        let got = is_due(&state, &clock);
        let want = &c["want"];
        match (&got, want.get("ret"), want.get("exc")) {
            (Ok(b), Some(r), None) => assert_eq!(Value::Bool(*b), *r, "{c}"),
            (Err(e), None, Some(x)) => assert_eq!(e, x.as_str().unwrap(), "{c}"),
            _ => panic!("{c}: got {got:?}"),
        }
    }
}

struct FakeRun {
    spec: Value,
    calls: RefCell<Vec<(Vec<String>, String, u64)>>,
}
impl Runner for FakeRun {
    fn run(&self, argv: &[String], cwd: &str, timeout_secs: u64) -> Option<RunOut> {
        self.calls
            .borrow_mut()
            .push((argv.to_vec(), cwd.to_string(), timeout_secs));
        if self.spec["kind"] == "exc" {
            return None;
        }
        Some(RunOut {
            returncode: self.spec["code"].as_i64().unwrap() as i32,
            stdout: self.spec["stdout"].as_str().unwrap().to_string(),
        })
    }
}

#[test]
fn fetch_live_models_matches_python() {
    let g = fx();
    for c in g["fetch"].as_array().unwrap() {
        let r = FakeRun {
            spec: c["runner"].clone(),
            calls: RefCell::default(),
        };
        let got = fetch_live_models(&r, "/opt/bin/claude", "/srv/repo");
        let want = &c["want"];
        let got_v = got.map_or(Value::Null, |m| enc(&Json::Object(m)));
        assert_eq!(got_v, want["ret"], "{c}");
        let calls = r.calls.borrow();
        let wc = want["calls"].as_array().unwrap();
        assert_eq!(calls.len(), wc.len(), "{c}");
        for ((argv, cwd, to), w) in calls.iter().zip(wc) {
            assert_eq!(serde_json::to_value(argv).unwrap(), w["argv"], "{c}");
            assert_eq!(cwd, w["cwd"].as_str().unwrap());
            assert_eq!(*to, w["timeout"].as_u64().unwrap());
            assert_eq!(w["capture_output"], true);
            assert_eq!(w["text"], true);
        }
    }
}

struct FakeFetch {
    live: Option<Map>,
    n: Cell<u32>,
}
impl Fetch for FakeFetch {
    fn live_models(&self) -> Option<Map> {
        self.n.set(self.n.get() + 1);
        self.live.clone()
    }
}

fn observe(dir: &std::path::Path, docs: &StateDocs, exc: Option<String>, fetches: u32) -> Value {
    let file = std::fs::read_to_string(dir.join("claude_models.json")).ok();
    let doc = docs
        .read("claude_models", &dir.join("claude_models.json"))
        .into_option();
    let mut diag = Vec::new();
    if let Ok(t) = std::fs::read_to_string(dir.join("diag.log")) {
        for ln in t.lines() {
            let Json::Object(mut m) = Json::parse(ln).unwrap() else {
                panic!("diag satırı nesne değil")
            };
            m.shift_remove("ts");
            diag.push(enc(&Json::Object(m)));
        }
    }
    serde_json::json!({
        "exc": exc, "fetches": fetches, "file": file,
        "doc": doc.map_or(Value::Null, |d| enc(&d)), "diag": diag,
    })
}

fn run(c: &Value, via_loop: bool) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let backend = match c.get("backend").and_then(Value::as_str) {
        Some("db") => Backend::Db,
        Some("dual") => Backend::Dual,
        _ => Backend::Files,
    };
    if backend != Backend::Files {
        // `Store::open` DB'yi oluşturmaz: şemayı Python kurar (fixture'da boş Python deposunun dökümü)
        let c = rusqlite::Connection::open(dir.join("claudeops.db")).unwrap();
        c.execute_batch(fx()["db_schema"].as_str().unwrap())
            .unwrap();
    }
    let docs = StateDocs::isolated(StateDir::at(&dir), Some(backend), "");
    let path = dir.join("claude_models.json");
    if let Some(raw) = c.get("raw").and_then(Value::as_str) {
        std::fs::write(&path, raw).unwrap();
    } else if let Some(st) = c.get("state").filter(|v| !v.is_null()) {
        docs.write("claude_models", &path, &dec(st), None).unwrap();
    }
    let _ = std::fs::remove_file(dir.join("diag.log"));
    let live = match dec(&c["live"]) {
        Json::Object(m) => Some(m),
        _ => None,
    };
    let fetch = FakeFetch {
        live,
        n: Cell::new(0),
    };
    let clock = Fixed(c["now_micros"].as_i64().unwrap());
    let mut exc = None;
    if via_loop {
        check_tick(&docs, &fetch, &clock);
    } else if let Err(e) = run_check_once(&docs, &fetch, &clock) {
        exc = Some(e);
    }
    observe(&dir, &docs, exc, fetch.n.get())
}

#[test]
fn run_check_once_matches_python() {
    let g = fx();
    for c in g["check"].as_array().unwrap() {
        let got = run(c, false);
        assert_eq!(got, c["want_check"], "{} (run_check_once)", c["name"]);
    }
}

#[test]
fn loop_turn_matches_python() {
    let g = fx();
    for c in g["check"].as_array().unwrap() {
        let got = run(c, true);
        assert_eq!(got, c["want_loop"], "{} (loop)", c["name"]);
    }
}

#[test]
fn isoformat_and_parse_round_trip() {
    for s in [
        "1970-01-01T00:00:00",
        "2026-03-05T10:00:00",
        "2024-02-29T23:59:59",
        "0001-01-01T00:00:00",
        "9999-12-31T23:59:59",
        "1969-12-31T23:59:59",
    ] {
        let dt = from_isoformat(s).unwrap();
        assert!(!dt.aware);
        assert_eq!(isoformat_seconds(dt.micros), s);
    }
    assert_eq!(
        isoformat_seconds(from_isoformat("2026-03-05T10:00:00.999999").unwrap().micros),
        "2026-03-05T10:00:00"
    );
}

#[test]
fn system_clock_is_sane() {
    use cops_periodic::model_freshness::SystemClock;
    let a = SystemClock.now_local_micros();
    let b = SystemClock.now_local_micros();
    assert!(b >= a);
    // 2020-01-01 .. 2100-01-01 (yerel saat UTC'den en çok bir gün sapar)
    assert!(a > 1_577_000_000_000_000 && a < 4_102_500_000_000_000);
}
