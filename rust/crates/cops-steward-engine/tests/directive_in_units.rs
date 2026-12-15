//! C8d dilim 44 (G5): `directive_in` küçük saf parçaları (`directive_trace`, `waiting_error`) ve `DirState` başlangıcı.
use cops_steward_engine::directive_in::{directive_trace, waiting_error, DirState};
use serde_json::json;

#[test]
fn directive_trace_empty_text_has_only_delivered() {
    assert_eq!(
        directive_trace("", false),
        vec![("delivered", json!(false))]
    );
}

#[test]
fn directive_trace_sha1_prefix_is_16_hex() {
    // sha1("abc") = a9993e364706816aba3e25717850c26c9cd0d89d
    let t = directive_trace("abc", true);
    assert_eq!(t[0], ("text_sha1", json!("a9993e364706816a")));
    assert_eq!(t[1], ("delivered", json!(true)));
}

#[test]
fn waiting_error_host_is_optional_extra() {
    let a = waiting_error("p1", "permission", "");
    assert!(a.get("host").is_none());
    assert_eq!(a["code"], "waiting_for");
    assert!(a["error"].as_str().unwrap().starts_with(
        "waiting_for: p1 is waiting on a dialog (permission); not closed or restarted. "
    ));
    assert_eq!(
        waiting_error("p1", "permission", "ulak_31")["host"],
        "ulak_31"
    );
}

#[test]
fn new_state_is_empty() {
    let s = DirState::new();
    assert!(s.deliveries().is_empty());
    assert!(s.did_done_keys().is_empty());
}
