//! C7 kalanı: `usage_poll` Python'la aynı (`parity/usage_poll_golden.py` -> `fixtures/usage_poll.json`): mod normalleştirme, `due` eşikleri,
//! `tick` (busy kilidi, collect hatası yutulur ve busy temizlenir, `tek` modunda no-op), `last`/`reset`, collect'e giden `only` kümesi.
mod common;
use common::{dec, enc};
use cops_periodic::usage_poll::{due, normalize_mode, Collect, Spawn, UsagePoll};
use cops_state::json::Json;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Default)]
struct Queue(Mutex<VecDeque<Job>>);
impl Spawn for Queue {
    fn spawn(&self, job: Job) -> Result<(), String> {
        self.0.lock().unwrap().push_back(job);
        Ok(())
    }
}

fn fx() -> Value {
    serde_json::from_str(include_str!("../fixtures/usage_poll.json")).unwrap()
}

fn kinds_of(v: &Value) -> Vec<(String, bool)> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, b)| (k.clone(), b.as_bool().unwrap()))
        .collect()
}

#[test]
fn normalize_mode_matches_python() {
    let g = fx();
    for c in g["norm"].as_array().unwrap() {
        let got = normalize_mode(&dec(&c["in"]));
        assert_eq!(got, c["want"].as_str().unwrap(), "{}", c["in"]);
    }
}

#[test]
fn due_matches_python() {
    let g = fx();
    for c in g["due"].as_array().unwrap() {
        let per: BTreeMap<String, f64> = c["per_at"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), dec(v).as_f64().unwrap()))
            .collect();
        let now = dec(&c["now"]).as_f64().unwrap();
        let got: Vec<String> = due(&kinds_of(&c["kinds"]), now, &per).into_iter().collect();
        let want: Vec<String> = c["want"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_string())
            .collect();
        assert_eq!(got, want, "{c}");
    }
}

fn collect_of(spec: &Value, calls: Arc<Mutex<Vec<Vec<String>>>>) -> Arc<Collect> {
    let raise = spec["raise"].as_bool().unwrap_or(false);
    let ret = dec(&spec["ret"]);
    Arc::new(move |only: &BTreeSet<String>| {
        calls.lock().unwrap().push(only.iter().cloned().collect());
        if raise {
            Err("boom".to_string())
        } else {
            Ok(ret.clone())
        }
    })
}

#[test]
fn tick_last_reset_match_python() {
    let g = fx();
    let clock = g["clock"].as_f64().unwrap();
    for c in g["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let q = Arc::new(Queue::default());
        let poll = UsagePoll::with_clock(q.clone(), Box::new(move || clock));
        let calls = Arc::new(Mutex::new(Vec::new()));
        for (i, (op, want)) in c["ops"]
            .as_array()
            .unwrap()
            .iter()
            .zip(c["want"].as_array().unwrap())
            .enumerate()
        {
            let at = format!("{name} #{i} {}", op["op"]);
            let ret: Value = match op["op"].as_str().unwrap() {
                "tick" => {
                    let now = match &op["now"] {
                        Value::Null => None,
                        v => dec(v).as_f64(),
                    };
                    let col = collect_of(&op["collect"], calls.clone());
                    Value::Bool(poll.tick(&dec(&op["mode"]), col, &kinds_of(&op["kinds"]), now))
                }
                "run" => {
                    let job = q.0.lock().unwrap().pop_front();
                    match job {
                        Some(j) => {
                            j();
                            Value::Bool(true)
                        }
                        None => Value::Bool(false),
                    }
                }
                "reset" => {
                    poll.reset();
                    Value::Null
                }
                _ => Value::Null,
            };
            assert_eq!(ret, want["ret"], "{at}: ret");
            let last = enc(&poll.last());
            let wl = &want["last"];
            assert_eq!(last["ok"], wl["ok"], "{at}");
            assert_eq!(last["cached"], wl["cached"], "{at}");
            assert_eq!(last["at"], wl["at"], "{at}: at");
            // sağlayıcı SIRASI da aynı olmalı (per_at Python'da küme sırasıdır: yalnız içerik)
            assert_eq!(
                serde_json::to_string(&last["providers"]).unwrap(),
                serde_json::to_string(&wl["providers"]).unwrap(),
                "{at}: providers"
            );
            assert_eq!(last["per_at"], wl["per_at"], "{at}: per_at");
            assert_eq!(
                q.0.lock().unwrap().len() as u64,
                want["pending"].as_u64().unwrap(),
                "{at}: pending"
            );
            assert_eq!(poll.busy(), want["busy"].as_bool().unwrap(), "{at}: busy");
            let got_calls = serde_json::to_value(&*calls.lock().unwrap()).unwrap();
            assert_eq!(got_calls, want["calls"], "{at}: calls");
        }
    }
}

#[test]
fn spawn_failure_clears_busy() {
    struct Fail;
    impl Spawn for Fail {
        fn spawn(&self, _: Job) -> Result<(), String> {
            Err("no thread".into())
        }
    }
    let poll = UsagePoll::with_clock(Arc::new(Fail), Box::new(|| 1.0));
    let col: Arc<Collect> = Arc::new(|_| Ok(Json::Null));
    let k = vec![("a".to_string(), false)];
    assert!(!poll.tick(&Json::Str("tick".into()), col, &k, Some(1.0)));
    assert!(!poll.busy());
}

#[test]
fn collect_panic_is_swallowed_and_busy_cleared() {
    let q = Arc::new(Queue::default());
    let poll = UsagePoll::with_clock(q.clone(), Box::new(|| 1.0));
    let col: Arc<Collect> = Arc::new(|_| panic!("boom"));
    let k = vec![("a".to_string(), false)];
    assert!(poll.tick(&Json::Str("tick".into()), col, &k, Some(7.0)));
    assert!(poll.busy());
    let j = q.0.lock().unwrap().pop_front().unwrap();
    j();
    assert!(!poll.busy());
    assert_eq!(enc(&poll.last())["at"], 0.0);
}

#[test]
fn real_thread_spawn_runs() {
    use cops_periodic::usage_poll::ThreadSpawn;
    let poll = UsagePoll::new(Arc::new(ThreadSpawn { name: "usage-poll" }));
    let col: Arc<Collect> = Arc::new(|only| {
        assert!(only.contains("a"));
        let mut m = cops_state::json::Map::new();
        let mut p = cops_state::json::Map::new();
        p.insert("a".into(), Json::Int(1));
        m.insert("providers".into(), Json::Object(p));
        Ok(Json::Object(m))
    });
    let k = vec![("a".to_string(), false)];
    assert!(poll.tick(&Json::Str("tick".into()), col, &k, Some(3.0)));
    for _ in 0..200 {
        if !poll.busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!poll.busy());
    assert_eq!(enc(&poll.last())["providers"]["a"], 1);
}
