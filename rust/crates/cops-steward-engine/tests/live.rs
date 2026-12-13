//! `LiveFacts` (dilim 3c): sahte `/proc` + `$HOME` ile oturum bulma ve olgu okuma, gerçek makineye dokunmadan.
use cops_steward_engine::live::LiveFacts;
use serde_json::json;

#[test]
fn no_matching_session_yields_no_facts() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("proc")).unwrap();
    std::fs::create_dir_all(d.path().join(".claude/sessions")).unwrap();
    let mut cfg = cops_procscan::Config::for_dirs(d.path(), d.path());
    cfg.proc_root = d.path().join("proc");
    let lf = LiveFacts::new(
        cfg,
        d.path().to_str().unwrap(),
        d.path().to_str().unwrap(),
        cops_tmux::Tmux::with_socket("cops-test-none"),
    );
    let rows = vec![json!({"name":"alfa","running":true})
        .as_object()
        .cloned()
        .unwrap()];
    assert!(lf.facts(&rows, 100.0).is_empty());
}
