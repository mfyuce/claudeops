//! C8d dilim 10: gerçek tick döngüsü iskeleti. Devir sonrası ilk tick `observe` (bayrak tüketilir), sonra `act` kipinde eylemler `apply` ile
//! uygulanır; kilit tutulmuyorsa / `apply_on` kapalıysa HİÇBİR şey uygulanmaz. Geçici dizin, sahte saat.
use cops_steward_engine::engine::{self, Engine, Owner};
use cops_steward_engine::reader::{Doc, Reader};
use cops_steward_engine::realfx::RealEffects;
use cops_steward_engine::shadow::Sources;
use cops_steward_engine::shadowdb::ShadowDb;
use cops_steward_engine::tickloop::live_tick;
use serde_json::{json, Value};
use std::path::Path;

struct NoRows;
impl Sources for NoRows {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        Ok(vec![])
    }
    fn local_facts(
        &mut self,
        _r: &[Doc],
    ) -> indexmap::IndexMap<String, cops_steward_engine::views::LocalFacts> {
        Default::default()
    }
}

fn write(p: &Path, v: &Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

#[test]
fn first_tick_observe_then_apply_only_when_held_and_act() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    write(
        &d.join("settings.json"),
        &json!({"steward": {"enabled": true, "mode": "act", "tick_seconds": 60}}),
    );
    write(
        &d.join("steward/projects.json"),
        &json!({"alfa": {"phase": "planned", "notes": "sıradaki: test"}}),
    );
    write(
        &d.join("steward/questions.json"),
        &json!([{"id": "q1", "project": "alfa", "text": "bekleyen?", "status": "open",
                                                       "answer": "evet", "answered_at": 1700000000.0, "created_at": 1699999000.0}]),
    );
    write(&d.join("steward/ideas.json"), &json!([]));
    let reader = Reader::new(d);
    let db = ShadowDb::open(&d.join("steward_engine.db")).unwrap();
    let mut owner = Owner::new(600.0);
    let mk_fx = || {
        RealEffects::new(
            d,
            "default",
            "",
            reader.projects("default").unwrap(),
            Box::new(|| 1700000100.0),
            Box::new(|k| "ab".repeat(k)),
        )
        .with_act(true)
        .with_notifier(Box::new(|_| true))
    };
    let mut fx = mk_fx();
    // kilit YOK (bayrak python): gölge
    let (_, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000100.0,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(r.state, "shadow");
    assert!(
        !d.join("steward/state.json").exists(),
        "gölge tick durum yazmaz (ön adımlar koşmaz)"
    );
    // devir: bayrak rust + kilit
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    owner.sync(&reader, &db, &["default".to_string()], 1700000110.0);
    assert!(owner.holds("default"));
    // apply_on KAPALI: ilk tick yine de observe'ü TÜKETİR mi? Hayır: önce kapı, sonra bayrak; kapalıyken ilk tick de observe sayılır
    let (row, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000120.0,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(
        (r.state.as_str(), r.forced_observe),
        ("observe", true),
        "{row:?}"
    );
    assert!(r.results.is_empty());
    let st = std::fs::read_to_string(d.join("steward/state.json")).unwrap_or_default();
    assert!(
        st.contains("\"owned\"") && st.contains("alfa"),
        "kilit + apply: ön adım `_maintain_owned` koştu: {st}"
    );
    assert_eq!(
        db.mem_get("default", "first_tick_observe").unwrap(),
        Some(json!(false))
    );
    // ikinci tick: act + apply_on -> uygulanır
    let (row, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000130.0,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(r.state, "applied", "{row:?}");
    let n: usize = serde_json::from_str::<Vec<Value>>(&row.actions)
        .unwrap()
        .len();
    assert_eq!(r.results.len(), n);
    // apply_on KAPALI: gölge, sonuç yok
    let (_, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000140.0,
        None,
        false,
        Some(&mut fx),
    );
    assert_eq!((r.state.as_str(), r.results.len()), ("shadow", 0));
    // bayrak python + sync: kilit bırakılır, gölge
    engine::set_flag(d, "default", Engine::Python).unwrap();
    owner.sync(&reader, &db, &["default".to_string()], 1700000150.0);
    let (_, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000160.0,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(r.state, "shadow");
    // first_tick_observe log izi
    let log = std::fs::read_to_string(d.join("steward/log.jsonl")).unwrap_or_default();
    assert!(log.contains("engine_first_tick_observe"));
}
