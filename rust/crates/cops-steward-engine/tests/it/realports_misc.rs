//! B3: `audit::set_usage_provider` bağlayıcısı (`ModelUsage::summary` kapanışı) ve tam `orphan_summary` yardımcıları. Süreç başına tek bağlama
//! (`OnceLock`) olduğundan test kendi sürecinde koşar.
use cops_state::Json;
use cops_steward_engine::audit::usage_summary;
use cops_steward_engine::realports_misc::{bind_usage_provider, usage_provider};

const SUMMARY: &str = r#"{"window_minutes": 60, "fable_agents": 2, "fable_top": [{"label": "a/b", "n": 3}, {"label": "c"}], "ratio": 0.1, "big": 1796572203.3721395, "nested": {"z": 1, "a": [true, null]}}"#;

fn summary(now: f64) -> Json {
    if now < 0.0 {
        Json::Null
    } else {
        Json::parse(SUMMARY).unwrap()
    }
}

#[test]
fn model_usage_json_becomes_value_and_binds_once() {
    if !crate::in_own_process() {
        return;
    }
    let p = usage_provider(summary);
    // ModelUsage ilk çağrıda `null` verir: sessiz geç (py: boş önbellek)
    assert_eq!(p(-1.0), None);
    let v = p(5.0).expect("özet");
    assert_eq!(v["fable_agents"], 2);
    assert_eq!(v["fable_top"][1]["label"], "c");
    assert_eq!(v["big"].as_f64(), Some(1796572203.3721395));
    // anahtar SIRASI korunur (preserve_order): py `json.dumps` ile aynı bayt dizisi
    assert_eq!(
        serde_json::to_string(&v).unwrap(),
        SUMMARY.replace(": ", ":").replace(", ", ",")
    );
    assert!(usage_summary(5.0).is_none(), "bağlanmadan önce yok");
    assert!(bind_usage_provider(summary));
    assert!(!bind_usage_provider(summary), "ikinci bağlama reddedilir");
    assert_eq!(usage_summary(5.0), Some(v));
    assert_eq!(usage_summary(-1.0), None);
}
