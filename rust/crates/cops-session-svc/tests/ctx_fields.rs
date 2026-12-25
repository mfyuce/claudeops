//! `SessionSvc::with_ctx`: devir/sıkıştırma alanları artık GERÇEK (eskiden sahteydi: hep false/None/"").
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_session_svc::{Kind, SessionSvc};
use cops_state::roster::{Roster, Tsv};
use cops_state::{Backend, StateDir, StateDocs, Store};
use std::sync::{Arc, Mutex};

#[test]
fn handover_fields_are_real() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    std::fs::create_dir_all(&state).unwrap();
    let docs = Arc::new(StateDocs::new(StateDir::at(&state)));
    let paths = cops_providers::Paths {
        claudeops_dir: state.to_string_lossy().into(),
        home: d.path().to_string_lossy().into(),
        repo_dir: d.path().to_string_lossy().into(),
    };
    let parts = RuntimeParts::new(
        paths,
        cops_providers::real::Env::process(),
        "python3",
        Arc::new(StateDocStore::new(docs.clone())),
    );
    let svc = SessionSvc {
        rt: SpawnRuntime::build(parts),
        docs,
        tmux: cops_tmux::Tmux::with_socket("cops-test-none"),
        state_dir: state,
        new_chat: Mutex::new(()),
        session_mcp: None,
    };
    let mut seen = 0;
    svc.with_ctx("tr", &mut |ctx, _| {
        seen += 1;
        let _ = (ctx.tmux_backed)(1); // tmux sunucusu yok: yalnız çağrılabilirlik
        assert!((ctx.has_conversation)("claude"));
        assert!(!(ctx.has_conversation)("shell"));
        assert_eq!((ctx.compact_command)("claude").as_deref(), Some("/compact"));
        let ghost = cops_ep_session::Proc {
            name: "x".into(),
            base: "x".into(),
            pid: 4_000_000,
            cwd: "/w".into(),
            cli: "claude".into(),
            sid: String::new(),
            model: String::new(),
        };
        assert_eq!((ctx.open_dialog)(&ghost), ""); // süreç yok: diyalog yok
        assert!(!(ctx.has_jsonl)("/w", "yok"));
        let tr = (ctx.handover_message)("tr");
        let en = (ctx.handover_message)("en");
        assert!(tr.contains("READY FOR HANDOVER") && en.contains("READY FOR HANDOVER"));
        assert_ne!(tr, en);
        assert!(!(ctx.prepare_input)("claude", "x").is_empty());
    });
    assert_eq!(seen, 1);
}

/// `/api/live-model|effort` hiçbir şey yazmaz: aynası bayat `roster.tsv` okunurken DB'deki kopya olduğu gibi kalır.
#[test]
fn live_model_does_not_refresh_tsv_mirror() {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    std::fs::create_dir_all(&state).unwrap();
    let db = StateDir::at(&state).db();
    // boş DB'yi Python kurar (Rust var olan DB'yi açar, şema kurmaz)
    let made = std::process::Command::new("python3")
        .args([
            "-I",
            "-c",
            "import sys; sys.path.insert(0, sys.argv[1]); from claudeops.store import Store; Store(sys.argv[2])",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../../py"),
        ])
        .arg(&db)
        .env("CLAUDEOPS_DIR", &state)
        .status()
        .unwrap();
    assert!(made.success());
    std::fs::write(state.join("roster.tsv"), "a\t/w\n").unwrap();
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(&state),
        Some(Backend::Db),
        "",
    ));
    let mirror = || Store::open(&db).unwrap().tsv_text("roster.tsv").unwrap();
    Roster::new(&docs).raw_rows(Tsv::Roster).unwrap(); // ayna kurulur
    let before = mirror();
    assert_eq!(before.as_deref(), Some("a\t/w\n"));
    std::fs::write(state.join("roster.tsv"), "a\t/w\nb\t/x\n").unwrap(); // dışarıdan değişti

    let paths = cops_providers::Paths {
        claudeops_dir: state.to_string_lossy().into(),
        home: d.path().to_string_lossy().into(),
        repo_dir: d.path().to_string_lossy().into(),
    };
    let parts = RuntimeParts::new(
        paths,
        cops_providers::real::Env::process(),
        "python3",
        Arc::new(StateDocStore::new(docs.clone())),
    );
    let svc = SessionSvc {
        rt: SpawnRuntime::build(parts),
        docs: docs.clone(),
        tmux: cops_tmux::Tmux::with_socket("cops-test-none"),
        state_dir: state.clone(),
        new_chat: Mutex::new(()),
        session_mcp: None,
    };
    for kind in [Kind::LiveModel, Kind::LiveEffort] {
        let view = svc.read_only_docs(kind).expect("canlı tür salt okur");
        assert!(view.is_read_only());
        let rows = Roster::new(&view).raw_rows(Tsv::Roster).unwrap();
        assert_eq!(rows.len(), 2); // bayat aynaya rağmen güncel dosya
        assert_eq!(mirror(), before);
    }
    assert!(svc.read_only_docs(Kind::Handover).is_none());
    // karşı kanıt: yazabilen okuma aynayı tazeler
    Roster::new(&docs).raw_rows(Tsv::Roster).unwrap();
    assert_ne!(mirror(), before);
}
