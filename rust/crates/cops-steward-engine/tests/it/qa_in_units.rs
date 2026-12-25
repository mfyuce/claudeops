//! C8d dilim 42 (G4): `qa_in` saf parçalarının birim testleri (Python `_job_red_seen` normalizasyonu/penceresi, `steward_ask.passes`).
use cops_steward_engine::qa_in::{passes, JobRedSeen, JOB_RED_REPEAT_SECONDS};
use serde_json::json;

#[test]
fn job_red_seen_normalizes_and_expires() {
    let mut s = JobRedSeen::default();
    let t = 1_000_000.0;
    assert!(!s.seen("default", "p", "Tür yok: embed_2!", t));
    // rakam, noktalama, büyük/küçük harf, alt çizgi farkı aynı anahtar
    assert!(s.seen("default", "p", "tür  YOK -- embed 77", t + 10.0));
    assert!(s.seen("default", "p", "TÜR YOK embed", t + 20.0));
    // kimlik ve proje anahtarın parçası
    assert!(!s.seen("aux", "p", "tür yok embed", t + 30.0));
    assert!(!s.seen("default", "q", "tür yok embed", t + 30.0));
    // son görülmeden tam 24 sa sonra hâlâ tekrar (<=), 1 sn fazlası değil
    let last = t + 20.0;
    assert!(s.seen(
        "default",
        "p",
        "tür yok embed",
        last + JOB_RED_REPEAT_SECONDS
    ));
    let last = last + JOB_RED_REPEAT_SECONDS;
    assert!(!s.seen(
        "default",
        "p",
        "tür yok embed",
        last + JOB_RED_REPEAT_SECONDS + 1.0
    ));
    // farklı gerekçe
    assert!(!s.seen("default", "p", "dosya belirsiz", last + 2.0));
}

#[test]
fn job_red_key_cuts_at_80_chars_after_strip() {
    let mut s = JobRedSeen::default();
    let long_a = format!("{} A", "harf ".repeat(30));
    let long_b = format!("{} B", "harf ".repeat(30));
    assert!(!s.seen("default", "p", &long_a, 1.0));
    assert!(s.seen("default", "p", &long_b, 2.0)); // ilk 80 karakter aynı
}

#[test]
fn passes_requires_all_conditions() {
    let ok = json!({"allow": true, "agree": true, "confidence": 0.7, "risk": "routine"});
    assert!(passes(&ok, 0.7));
    assert!(!passes(&ok, 0.71));
    assert!(passes(
        &json!({"allow": true, "agree": true, "confidence": 1, "risk": "routine"}),
        0.7
    ));
    for bad in [
        json!({"allow": true, "agree": true, "confidence": true, "risk": "routine"}),
        json!({"allow": true, "agree": true, "confidence": "0.9", "risk": "routine"}),
        json!({"allow": 1, "agree": true, "confidence": 0.9, "risk": "routine"}),
        json!({"allow": true, "agree": 1, "confidence": 0.9, "risk": "routine"}),
        json!({"allow": true, "agree": true, "confidence": 0.9, "risk": "Routine"}),
        json!({"allow": true, "agree": true, "risk": "routine"}),
        json!([1]),
        json!(null),
    ] {
        assert!(!passes(&bad, 0.7), "{bad}");
    }
}
