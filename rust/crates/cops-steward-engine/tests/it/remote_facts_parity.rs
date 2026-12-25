//! C8d dilim 51: `remote_facts` Python'un GERÇEK `_probe_facts` / `host_capabilities` / `_remote_born` / `_apply_facts` / `_remote_waiting` /
//! `_remote_last_assistant` / `_remote_views` işlevleriyle aynı sonucu, aynı uzak istekleri ve aynı `failed` kümesini üretir
//! (`parity/remote_facts_golden.py`, oracle = main `py/`; uzak host G/Ç sahte, ağ yok).
use cops_steward_core::types::SessionView;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::remote_facts::{
    apply_facts, host_capabilities, probe_facts, remote_born, remote_last_assistant,
    remote_views_enriched, remote_waiting, Caps, CapsCache,
};
use cops_steward_engine::remotesess::RemoteIo;
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

type Doc = Map<String, Value>;

fn golden() -> Value {
    serde_json::from_str(include_str!("../../fixtures/remote_facts_golden.json")).unwrap()
}

/// JSON eşitliği: sayılar değerce (Python `1` / `1.0`), gerisi yapısal.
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

fn sorted_texts(v: &[Value]) -> Vec<String> {
    let mut o: Vec<String> = v.iter().map(|x| x.to_string()).collect();
    o.sort();
    o
}

/// Sahte uzak host: senaryo anahtarı `host|path|ad` (facts: `names` dizgesi), yoksa `host|path`, yoksa `({}, 0)`.
struct Fake {
    script: Doc,
    gets: Vec<Value>,
    clock: Rc<Cell<f64>>,
    blocked: bool,
}

impl Fake {
    fn new(script: &Value, clock: Rc<Cell<f64>>) -> Fake {
        Fake {
            script: script.as_object().cloned().unwrap_or_default(),
            gets: vec![],
            clock,
            blocked: false,
        }
    }
}

impl RemoteIo for Fake {
    fn rows(&mut self, _host: &str) -> Option<Vec<Doc>> {
        None
    }
    fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
        (json!({}), 0)
    }
    fn blocked(&mut self, _host: &str) -> bool {
        self.blocked
    }
    fn get_raw(&mut self, host: &str, path: &str, params: &Value, timeout: f64) -> (Value, u16) {
        self.gets.push(json!([host, path, params, timeout]));
        let k = if path == "/api/term/chat" {
            params.get("name")
        } else {
            params.get("names")
        };
        let key = format!(
            "{host}|{path}|{}",
            k.and_then(Value::as_str).unwrap_or("None")
        );
        let ent = self
            .script
            .get(&key)
            .or_else(|| self.script.get(&format!("{host}|{path}")))
            .cloned()
            .unwrap_or_else(|| json!({"r": {}, "s": 0}));
        if let Some(s) = ent.get("sleep").and_then(Value::as_f64) {
            self.clock.set(self.clock.get() + s);
        }
        if ent.get("raise").and_then(Value::as_bool) == Some(true) {
            return (
                json!({"ok": false, "error": format!("{host} unreachable: boom")}),
                0,
            );
        }
        (ent["r"].clone(), ent["s"].as_u64().unwrap() as u16)
    }
}

fn caps_json(c: &Caps) -> Value {
    json!({"api": c.api as i64, "capabilities": c.capabilities})
}

#[test]
fn probe_caps_born_sequences_match_python() {
    let g = golden();
    let mut total = 0;
    for case in g["seq"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let clock = Rc::new(Cell::new(0.0));
        let mut cache = CapsCache::new();
        // `ops` + tek senaryo ya da adım başına `steps` (aynı önbellek)
        let steps: Vec<(Value, Value)> = match case.get("steps") {
            Some(s) => s
                .as_array()
                .unwrap()
                .iter()
                .map(|x| (x["script"].clone(), x["op"].clone()))
                .collect(),
            None => case["ops"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| (case["script"].clone(), o.clone()))
                .collect(),
        };
        for (i, (script, op)) in steps.iter().enumerate() {
            total += 1;
            let want = &case["res"][i];
            let mut io = Fake::new(script, clock.clone());
            let now = op["now"].as_f64().unwrap();
            let host = op["host"].as_str().unwrap();
            let mut failed: BTreeSet<String> = BTreeSet::new();
            let track = op.get("failed").and_then(Value::as_bool) == Some(true);
            let ctx = format!("{name}[{i}]");
            match op["op"].as_str().unwrap() {
                "probe" => {
                    let names: Vec<String> = op["names"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|n| n.as_str().unwrap().to_string())
                        .collect();
                    let budget = op.get("budget").and_then(Value::as_f64).unwrap_or(5.0);
                    let (caps, facts) = probe_facts(
                        &mut io,
                        &mut cache,
                        host,
                        &names,
                        budget,
                        now,
                        track.then_some(&mut failed),
                    );
                    assert!(
                        same(&caps_json(&caps), &want["caps"]),
                        "{ctx}: yetenek {:?} != {}",
                        caps,
                        want["caps"]
                    );
                    assert!(
                        same(&Value::Object(facts), &want["facts"]),
                        "{ctx}: olgular"
                    );
                }
                "caps" => {
                    let budget = op.get("budget").and_then(Value::as_f64).unwrap_or(5.0);
                    let caps = host_capabilities(&mut io, &mut cache, host, now, budget);
                    assert!(same(&caps_json(&caps), &want["caps"]), "{ctx}: yetenek");
                }
                "born" => {
                    io.blocked = op.get("blocked").and_then(Value::as_bool) == Some(true);
                    let b =
                        remote_born(&mut io, &mut cache, host, op["name"].as_str().unwrap(), now);
                    assert_eq!(b, want["born"].as_f64().unwrap(), "{ctx}: born");
                }
                other => panic!("{other}"),
            }
            let want_failed = want["failed"].as_array().map(|a| {
                a.iter()
                    .map(|x| x.as_str().unwrap().to_string())
                    .collect::<Vec<_>>()
            });
            if track {
                assert_eq!(
                    Some(failed.into_iter().collect::<Vec<_>>()),
                    want_failed,
                    "{ctx}: failed"
                );
            } else {
                assert!(want_failed.is_none(), "{ctx}");
            }
            let gets: Vec<Value> = want["gets"].as_array().unwrap().clone();
            assert!(
                same(&Value::Array(io.gets.clone()), &Value::Array(gets)),
                "{ctx}: istekler {:?} != {}",
                io.gets,
                want["gets"]
            );
        }
    }
    assert!(total > 70, "az adım: {total}");
}

#[test]
fn apply_facts_matches_python() {
    let g = golden();
    for c in g["apply"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let mut v: SessionView = serde_json::from_value(c["before"].clone()).unwrap();
        let f = c["f"].as_object().unwrap();
        apply_facts(&mut v, f, c["now"].as_f64().unwrap(), c["hist"].as_i64());
        let got = serde_json::to_value(&v).unwrap();
        assert!(same(&got, &c["after"]), "{name}: {got} != {}", c["after"]);
    }
}

#[test]
fn remote_waiting_matches_python() {
    let g = golden();
    for c in g["wait"].as_array().unwrap() {
        let row = c["row"].as_object().unwrap();
        let facts = Some(&c["facts"]).filter(|f| !f.is_null());
        assert_eq!(
            remote_waiting(row, facts),
            c["out"].as_str().unwrap(),
            "{} / {}",
            c["row"],
            c["facts"]
        );
    }
}

#[test]
fn last_assistant_matches_python() {
    let g = golden();
    for c in g["last"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let clock = Rc::new(Cell::new(100.0));
        let mut io = Fake::new(&c["script"], clock.clone());
        let targets: Vec<(String, String)> = c["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                (
                    t[0].as_str().unwrap().to_string(),
                    t[1].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let mut failed: BTreeSet<String> = c["failed_in"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        let cl = clock.clone();
        let mut mono = move || cl.get();
        let mut ok = BTreeSet::new();
        let out = remote_last_assistant(
            &mut io,
            &targets,
            c["budget"].as_f64().unwrap(),
            &mut failed,
            &mut ok,
            &mut mono,
        );
        assert_eq!(json!(ok), c["ok"], "{name}: temiz okuma");
        let got_out: Vec<Value> = out.iter().map(|((h, n), t)| json!([h, n, t])).collect();
        assert_eq!(Value::Array(got_out), c["out"], "{name}: metinler");
        assert_eq!(
            failed.into_iter().collect::<Vec<_>>(),
            c["failed"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            "{name}: failed"
        );
        let want_gets: Vec<Value> = c["gets"].as_array().unwrap().clone();
        assert_eq!(
            sorted_texts(&io.gets),
            sorted_texts(&want_gets),
            "{name}: istekler"
        );
    }
}

#[test]
fn enriched_views_match_python() {
    let g = golden();
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in g["seed"].as_object().unwrap() {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text.as_str().unwrap()).unwrap();
    }
    let reader = Reader::new(dir.path());
    let settings = reader.settings().unwrap();
    let cfg = reader.config(&settings, "default").unwrap();
    let index = reader.ownership_index(&settings).unwrap();
    let state = reader.state("default").unwrap();
    for c in g["views"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let mut world = reader.world("default", &cfg, &index, &state, None);
        if !c["with_hosts"].as_bool().unwrap() {
            world.hosts.clear();
        }
        assert!(
            !world.hosts.is_empty() || !c["with_hosts"].as_bool().unwrap(),
            "{name}: tohum dünyası uzak proje taşımalı"
        );
        let clock = Rc::new(Cell::new(100.0));
        let mut io = Fake::new(&c["script"], clock.clone());
        let mut cache = CapsCache::new();
        let rows: Vec<Doc> = c["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_object().unwrap().clone())
            .collect();
        let fresh: BTreeSet<String> = c["fresh"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h.as_str().unwrap().to_string())
            .collect();
        let cl = clock.clone();
        let mut mono = move || cl.get();
        let out = remote_views_enriched(
            &mut io,
            &mut cache,
            &rows,
            &world,
            &fresh,
            c["now"].as_f64().unwrap(),
            c["budget"].as_f64().unwrap(),
            1, // sıralı yol = Python kehaneti ile bayt bayt parite; paralel yol `remote_facts` birim testlerinde
            &mut mono,
        );
        let got: Vec<Value> = out
            .views
            .iter()
            .map(|v| serde_json::to_value(v).unwrap())
            .collect();
        let want = c["views"].as_array().unwrap();
        assert_eq!(
            got.len(),
            want.len(),
            "{name}: görünüm sayısı {:?}",
            out.views.iter().map(|v| &v.name).collect::<Vec<_>>()
        );
        for (i, (a, b)) in got.iter().zip(want).enumerate() {
            assert!(same(a, b), "{name}[{i}]: {a} != {b}");
        }
        assert_eq!(
            out.read_failed.into_iter().collect::<Vec<_>>(),
            c["read_failed"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            "{name}: read_failed"
        );
        assert_eq!(json!(out.read_ok), c["read_ok"], "{name}: read_ok");
        // zaman aşımı gerçek saate bağlı (Python): yalnız host/yol/parametre
        let strip = |gets: &[Value]| -> Vec<String> {
            sorted_texts(
                &gets
                    .iter()
                    .map(|g| json!([g[0], g[1], g[2]]))
                    .collect::<Vec<_>>(),
            )
        };
        let want_gets: Vec<Value> = c["gets"].as_array().unwrap().clone();
        assert_eq!(
            strip(&io.gets),
            sorted_texts(&want_gets),
            "{name}: istekler"
        );
    }
}
