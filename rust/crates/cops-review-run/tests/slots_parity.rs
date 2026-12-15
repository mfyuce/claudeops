//! D2 paritesi: `parity/slots_golden.py` (Python yuva tablosu + `evren_scale` kehaneti) -> `fixtures/slots.json`.
//! Olay dizileri Rust'ta yeniden oynatılır; `deliberate_diff` taşıyan vektör Rust beklentisiyle denetlenir (claude yuvası kuralı).
use cops_review_run::evren_scale::{capacity_match, model_cap, EvrenScale, Quota, QuotaFetch};
use cops_review_run::slots::{evren_model_slug, key_mode, slots_for, SlotConfig, SlotTable};
use serde_json::{json, Value};
use std::sync::Mutex;

fn fixture() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/slots.json");
    serde_json::from_str(&std::fs::read_to_string(p).expect("fixtures/slots.json")).unwrap()
}

fn quota(v: &Value) -> Option<Quota> {
    let o = v.as_object()?;
    let f = |k: &str| o.get(k).and_then(Value::as_f64);
    Some(Quota {
        concurrency_limit: f("concurrency_limit"),
        concurrent_requests: f("concurrent_requests"),
        daily_remaining_tokens: f("daily_remaining_tokens"),
        daily_limit_tokens: f("daily_limit_tokens"),
    })
}

fn num(x: Option<f64>) -> Value {
    x.map_or(Value::Null, |n| json!(n))
}

/// Sayı eşitliği: 8 ile 8.0 aynı sayılır.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

struct Fetch {
    resp: Option<Quota>,
    called: Mutex<u32>,
}
impl QuotaFetch for Fetch {
    fn fetch(&self) -> Option<Quota> {
        *self.called.lock().unwrap() += 1;
        self.resp.clone()
    }
}
fn fetch_of(v: &Value) -> Fetch {
    Fetch {
        resp: quota(v),
        called: Mutex::new(0),
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

#[test]
fn direct_functions_match_python() {
    let fx = fixture();
    let mut n = 0;
    for d in fx["direct"].as_array().unwrap() {
        let inp = s(&d["in"]);
        let got = match s(&d["fn"]) {
            "evren_model_slug" => json!(evren_model_slug(inp)),
            "key_mode" => json!(key_mode(inp)),
            "model_cap" => json!(model_cap(inp)),
            "capacity_re" => json!(capacity_match(inp)),
            f => panic!("bilinmeyen {f}"),
        };
        assert!(
            same(&got, &d["out"]),
            "{} {inp:?}: {got} != {}",
            d["fn"],
            d["out"]
        );
        n += 1;
    }
    assert!(n >= 50);
}

#[test]
fn sequences_match_python() {
    let fx = fixture();
    let (mut ops, mut deliberate, mut claude) = (0, 0, 0);
    for seq in fx["seqs"].as_array().unwrap() {
        let name = s(&seq["name"]);
        let table = SlotTable::new();
        let scale = EvrenScale::new();
        let list = seq["ops"].as_array().unwrap();
        for (i, o) in list.iter().enumerate() {
            let ctx = format!("{name}#{i} {o}");
            let now = o["now"].as_f64().unwrap_or(0.0);
            ops += 1;
            match s(&o["op"]) {
                "take" => {
                    let cfg = SlotConfig::from_spec(s(&o["spec"]));
                    if s(&o["mode"]) == "claude" {
                        claude += 1;
                    }
                    let got = match table.take(s(&o["key"]), s(&o["project"]), s(&o["mode"]), &cfg)
                    {
                        Ok(i) => json!([i, ""]),
                        Err(e) => json!([-1, e]),
                    };
                    if let Some(d) = o.get("deliberate_diff") {
                        deliberate += 1;
                        assert_eq!(i, list.len() - 1, "{ctx}: bilinçli fark dizinin sonunda");
                        assert!(same(&got, &d["rust"]), "{ctx}: {got}");
                        assert!(!same(&got, &o["out"]), "{ctx}: fark yok");
                    } else {
                        assert!(same(&got, &o["out"]), "{ctx}: {got}");
                    }
                }
                "release" => table.release(s(&o["key"])),
                "adopt" => {
                    let idx = table.adopt(s(&o["key"]), s(&o["mode"]));
                    assert!(same(&json!(idx), &o["out"]), "{ctx}: {idx}");
                }
                "active" => {
                    assert!(same(&json!(table.active_slots()), &o["out"]), "{ctx}");
                }
                "busy" => {
                    let r: Vec<String> = o["running"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|x| s(x).to_string())
                        .collect();
                    assert!(same(&json!(table.busy_keys(&r)), &o["out"]), "{ctx}");
                }
                "sweep_begin" => table.begin_sweep(s(&o["project"])),
                "sweep_end" => table.end_sweep(s(&o["project"])),
                "slots_for" => {
                    let f = fetch_of(&o["fetch"]);
                    let cfg = slots_for(&table, &scale, s(&o["spec"]), s(&o["autoscale"]), now, &f);
                    assert!(
                        same(&json!(cfg.as_map()), &o["out"]),
                        "{ctx}: {:?}",
                        cfg.slots
                    );
                    assert_eq!(
                        *f.called.lock().unwrap() as u64,
                        o["called"].as_u64().unwrap(),
                        "{ctx}"
                    );
                }
                "snapshot" => {
                    let f = fetch_of(&o["fetch"]);
                    let got = scale.snapshot(now, &f);
                    let want = quota(&o["out"]);
                    assert_eq!(got, want, "{ctx}");
                    assert_eq!(
                        *f.called.lock().unwrap() as u64,
                        o["called"].as_u64().unwrap(),
                        "{ctx}"
                    );
                }
                "note_error" => scale.note_capacity_error(now),
                "note_cap" => {
                    let b = scale.note_if_capacity(s(&o["text"]), now);
                    assert_eq!(json!(b), o["out"], "{ctx}");
                }
                "compute" => {
                    let snap = quota(&o["snap"]);
                    let cfg_max = o.get("cfg_max").and_then(Value::as_i64).unwrap_or(8);
                    let (n, why) = scale.compute_slots(
                        snap.as_ref(),
                        o["manual"].as_i64().unwrap(),
                        o["running"].as_i64().unwrap(),
                        cfg_max,
                        now,
                    );
                    assert!(same(&json!([n, why]), &o["out"]), "{ctx}: {n} {why}");
                }
                "view" => {
                    let v = scale.view(now);
                    let q = v.quota.clone();
                    let got = json!({
                        "daily_remaining_tokens": num(q.as_ref().and_then(|x| x.daily_remaining_tokens)),
                        "daily_limit_tokens": num(q.as_ref().and_then(|x| x.daily_limit_tokens)),
                        "concurrent_requests": num(q.as_ref().and_then(|x| x.concurrent_requests)),
                        "concurrency_limit": num(q.as_ref().and_then(|x| x.concurrency_limit)),
                        "age_secs": v.age_secs,
                        "backoff_level": v.backoff_level,
                        "capacity_errors": v.capacity_errors,
                    });
                    assert!(same(&got, &o["out"]), "{ctx}: {got}");
                }
                "reset" => scale.reset(),
                x => panic!("bilinmeyen op {x}"),
            }
        }
    }
    assert!(ops >= 200, "vektör sayısı {ops}");
    assert!(
        claude >= 6 && deliberate >= 6,
        "claude {claude}, bilinçli fark {deliberate}"
    );
}

#[test]
fn claude_rule_is_in_code_not_only_in_setting() {
    let t = SlotTable::new();
    for spec in ["", "off", "agy=5", "evren=2", "claude=0", "agy=2,claude=0"] {
        let cfg = SlotConfig::from_spec(spec);
        assert!(!cfg.claude_open, "{spec}");
        assert!(t.take("p|claude/f", "p", "claude", &cfg).is_err(), "{spec}");
        assert!(t.active_slots().is_empty());
    }
    let cfg = SlotConfig::from_spec("claude=1");
    assert_eq!(t.take("p|claude/f", "p", "claude", &cfg), Ok(0));
    // öteki modlar tek iş kipinde de çalışır
    let t2 = SlotTable::new();
    assert_eq!(
        t2.take("p|agy/m", "p", "agy", &SlotConfig::from_spec("")),
        Ok(0)
    );
}

#[test]
fn types_are_sync() {
    fn assert_sync<T: Sync>() {}
    assert_sync::<SlotTable>();
    assert_sync::<EvrenScale>();
    assert_sync::<SlotConfig>();
    assert_sync::<Quota>();
    assert_sync::<&dyn QuotaFetch>();
    // eşzamanlı kullanım
    let t = std::sync::Arc::new(SlotTable::new());
    let cfg = SlotConfig::from_spec("agy=8");
    let hs: Vec<_> = (0..8)
        .map(|i| {
            let (t, cfg) = (t.clone(), cfg.clone());
            std::thread::spawn(move || {
                t.take(&format!("p{i}|agy/m"), &format!("p{i}"), "agy", &cfg)
                    .unwrap()
            })
        })
        .collect();
    let mut got: Vec<usize> = hs.into_iter().map(|h| h.join().unwrap()).collect();
    got.sort();
    assert_eq!(got, (0..8).collect::<Vec<_>>());
}
