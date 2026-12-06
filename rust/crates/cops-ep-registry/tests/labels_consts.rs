//! `labels.py` sabitleri (sistem etiket adları ve sınırlar) Rust ile aynı: sürüklenme = kırmızı.
mod common;
use common::Env;
use cops_ep_registry::labels::{DEFAULT_COLOR, MAX_DEFS, MAX_LABELS_PER_PROJECT, SYSTEM};
use cops_state::Json;

#[test]
fn constants_match_python() {
    let e = Env::new();
    let py = Json::parse(
        e.py(
            "files",
            "from claudeops import labels as L\nprint(json.dumps({'system': list(L.SYSTEM), 'color': L.DEFAULT_COLOR, 'per': L.MAX_LABELS_PER_PROJECT, 'defs': L.MAX_DEFS}))",
        )
        .trim_end(),
    )
    .unwrap();
    let sys: Vec<&str> = py
        .get("system")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .filter_map(Json::as_str)
        .collect();
    assert_eq!(sys, SYSTEM);
    assert_eq!(py.get("color").and_then(Json::as_str), Some(DEFAULT_COLOR));
    assert_eq!(
        py.get("per").and_then(Json::as_i64),
        Some(MAX_LABELS_PER_PROJECT as i64)
    );
    assert_eq!(py.get("defs").and_then(Json::as_i64), Some(MAX_DEFS as i64));
}
