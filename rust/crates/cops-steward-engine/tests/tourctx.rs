//! Dilim 73: `realports_tourctx::notools_why` (py `_brain_notools_recover` karar + durum): sayaç, gerekçe, soğuma. Yalıtılmış geçici dizin.
use cops_steward_core::types::Config;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::realports_tourctx::notools_why;
use cops_steward_engine::storewrite::StoreWriter;
use indexmap::IndexMap;
use serde_json::json;

fn mcp(call_at: f64) -> IndexMap<String, f64> {
    [
        ("connected_at".to_string(), 1.0),
        ("call_at".to_string(), call_at),
    ]
    .into_iter()
    .collect()
}

#[test]
fn counts_tours_without_calls_then_restarts_once_with_cooldown() {
    let d = tempfile::tempdir().unwrap();
    let w = StoreWriter::new(d.path(), "default");
    w.edit_state(|s| {
        s.insert("last_tour_sent".into(), json!(1000.0));
    })
    .unwrap();
    let cfg = Config {
        brain_nocall_tours: 2,
        ..Config::default()
    };
    let t = 1000.0 + 100000.0;
    // 1. tur: araç çağrısı yok -> sayaç 1, yeniden açma yok
    assert_eq!(
        notools_why(d.path(), "default", &cfg, false, "", &mcp(0.0), t),
        None
    );
    let st = Reader::new(d.path()).state("default").unwrap();
    assert_eq!(st.get("tour_nocall").and_then(|v| v.as_i64()), Some(1));
    // 2. tur: eşik -> gerekçe, sayaç silinir, restart_at yazılır
    let why = notools_why(d.path(), "default", &cfg, false, "", &mcp(0.0), t).expect("restart");
    assert!(why.contains("art arda 2 turda"), "{why}");
    let st = Reader::new(d.path()).state("default").unwrap();
    assert!(st.get("tour_nocall").is_none());
    assert_eq!(
        st.get("brain_mcp_restart_at").and_then(|v| v.as_f64()),
        Some(t)
    );
    // soğuma: hemen sonra yine eşik -> gerekçe bastırılır (yeniden açma yok)
    assert_eq!(
        notools_why(d.path(), "default", &cfg, false, "", &mcp(0.0), t + 10.0),
        None
    );
    assert_eq!(
        notools_why(d.path(), "default", &cfg, false, "", &mcp(0.0), t + 20.0),
        None
    );
}

#[test]
fn waiting_brain_and_recent_call_do_nothing() {
    let d = tempfile::tempdir().unwrap();
    StoreWriter::new(d.path(), "default")
        .edit_state(|s| {
            s.insert("last_tour_sent".into(), json!(1000.0));
        })
        .unwrap();
    let cfg = Config {
        brain_nocall_tours: 1,
        ..Config::default()
    };
    let t = 200000.0;
    assert_eq!(
        notools_why(d.path(), "default", &cfg, true, "araçlar yok", &mcp(0.0), t),
        None
    );
    assert_eq!(
        notools_why(d.path(), "default", &cfg, false, "", &mcp(5000.0), t),
        None
    );
    // "araçlar yok" metni hemen gerekçe
    assert!(
        notools_why(
            d.path(),
            "default",
            &cfg,
            false,
            "No tools available",
            &mcp(0.0),
            t
        )
        .is_some()
            || notools_why(
                d.path(),
                "default",
                &cfg,
                false,
                "araçlar yok",
                &mcp(0.0),
                t
            )
            .is_some()
    );
}
