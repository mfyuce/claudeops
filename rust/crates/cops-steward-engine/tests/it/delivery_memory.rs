//! R1-03: `RealEffects` canlı döngüde her tick'te yeniden kurulur; iletim hafızası (yinelenen iletim koruması, cevap hatası sayacı)
//! Python'daki gibi süreç geneli olmalı (`with_process_memory`).
use cops_steward_engine::apply::{Effects, SentMark};
use cops_steward_engine::realfx::RealEffects;
use indexmap::IndexMap;
use serde_json::json;
use std::path::Path;

/// `cops-stewardd` `effects_for` gibi: her "tick" için yeni nesne.
fn tick_fx(dir: &Path, now: f64) -> RealEffects {
    RealEffects::new(
        dir,
        "default",
        "",
        IndexMap::new(),
        Box::new(move || now),
        Box::new(|k| "ab".repeat(k)),
    )
    .with_process_memory()
    .with_notifier(Box::new(|_| true))
}

#[test]
fn sent_but_unmarked_item_is_not_resent_on_the_next_tick() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let state = d.join("steward/state.json");
    std::fs::create_dir_all(d.join("steward")).unwrap();
    std::fs::write(&state, "{yarim").unwrap(); // işaret yazılamaz
    let mark = SentMark::Advance {
        ids: vec!["f1".into()],
    };
    tick_fx(d, 1.0).mark_after_send(&mark, "advance", "f1");
    assert!(
        tick_fx(d, 2.0).already_sent(&mark, "advance", "f1"),
        "sonraki tick aynı öğeyi yeniden gönderirdi"
    );
    assert!(!tick_fx(d, 2.0).already_sent(&mark, "advance", "f2"));
    // depo düzeldi: işaret yazılır, hafıza temizlenir
    std::fs::write(&state, "{}").unwrap();
    assert!(tick_fx(d, 3.0).already_sent(&mark, "advance", "f1"));
    assert!(std::fs::read_to_string(&state).unwrap().contains("f1"));
    assert!(!tick_fx(d, 4.0).already_sent(&mark, "advance", "f1"));
    // başka durum dizini etkilenmez
    let other = tempfile::tempdir().unwrap();
    assert!(!tick_fx(other.path(), 2.0).already_sent(&mark, "advance", "f1"));
}

#[test]
fn answer_failures_accumulate_across_ticks() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let bad = json!({"ok": false, "error": "not running"});
    let got: Vec<(i64, bool)> = (0..4)
        .map(|i| tick_fx(d, f64::from(i)).answer_fail_note("q1", &bad))
        .collect();
    assert_eq!(got, [(1, false), (2, false), (3, true), (4, false)]);
    tick_fx(d, 5.0).answer_fail_clear("q1");
    assert_eq!(tick_fx(d, 6.0).answer_fail_note("q1", &bad), (1, false));
    // geçici host hatası: ilk hatadan 30 dk sonra bir kez
    let down = json!({"ok": false, "code": "host_down", "error": "host_down"});
    assert_eq!(tick_fx(d, 100.0).answer_fail_note("q2", &down), (1, false));
    assert_eq!(tick_fx(d, 1899.0).answer_fail_note("q2", &down), (2, false));
    assert_eq!(tick_fx(d, 1901.0).answer_fail_note("q2", &down), (3, true));
    assert_eq!(tick_fx(d, 1961.0).answer_fail_note("q2", &down), (4, false));
}
