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

/// F11-1: konuşma yalnız sürecin KENDİ kaydından ve kayıt `idle` iken; arka plan işi alt ajan transkriptinden de görülür.
#[test]
fn own_conversation_only_from_an_idle_process_record() {
    let d = tempfile::tempdir().unwrap();
    let sessions = d.path().join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::create_dir_all(d.path().join("proc/42")).unwrap();
    let mut cfg = cops_procscan::Config::for_dirs(d.path(), d.path());
    cfg.proc_root = d.path().join("proc");
    let zeros = vec!["0"; 18].join(" ");
    std::fs::write(
        d.path().join("proc/42/stat"),
        format!("42 (claude) S {zeros} 550 0 0\n"),
    )
    .unwrap();
    std::fs::write(
        d.path().join("proc/42/status"),
        format!("Name:\tclaude\nUid:\t{0}\t{0}\t{0}\t{0}\n", cfg.uid),
    )
    .unwrap();
    let root = d.path().to_str().unwrap();
    let lf = LiveFacts::new(
        cfg,
        root,
        root,
        cops_tmux::Tmux::with_socket("cops-test-none"),
    );
    assert_eq!(lf.idle_own_sid(42, 100.0), None, "kayıt yok");
    let sid = "22222222-2222-4222-8222-222222222222";
    let record = |status: &str, start: &str| {
        let r = json!({"pid": 42, "sessionId": sid, "procStart": start, "status": status});
        std::fs::write(sessions.join("42.json"), r.to_string()).unwrap();
    };
    for status in ["busy", "shell", "waiting", ""] {
        record(status, "550");
        assert_eq!(lf.idle_own_sid(42, 100.0), None, "{status}");
    }
    record("idle", "551");
    assert_eq!(lf.idle_own_sid(42, 100.0), None, "pid yeniden kullanılmış");
    record("idle", "550");
    assert_eq!(lf.idle_own_sid(42, 100.0).as_deref(), Some(sid));

    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
    };
    let conv = d.path().join(".claude/projects/-w");
    std::fs::create_dir_all(conv.join(sid).join("subagents")).unwrap();
    std::fs::write(conv.join(format!("{sid}.jsonl")), "{}\n").unwrap();
    assert!(!lf.background_active("yok-oturum", "claude", "/w", Some(sid), now()));
    std::fs::write(conv.join(sid).join("subagents/agent-1.jsonl"), "{}\n").unwrap();
    assert!(lf.background_active("yok-oturum", "claude", "/w", Some(sid), now()));
    assert!(!lf.background_active("yok-oturum", "codex", "/w", Some(sid), now()));
}
