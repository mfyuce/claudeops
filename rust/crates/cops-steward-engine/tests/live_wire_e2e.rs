//! B1 dilim 70: `live_wire` bağı. Yalıtılmış ortam (geçici HOME/durum dizini, özel tmux soketi; canlı filo/değnekçi/gerçek claude
//! YOK). `RealEffects::session_kind` bağsızken `unbound` döner; `LiveWire::wire` sonrası oturum kapıları bağlıdır: var olmayan
//! oturum için `stop` eylemi `unbound` DEĞİL, hiçbir şey öldürmeden döner.
use cops_providers::real::Env;
use cops_steward_core::types::Action;
use cops_steward_engine::apply::Effects;
use cops_steward_engine::live_wire::{LiveWire, LiveWireIn};
use cops_steward_engine::realfx::RealEffects;
use indexmap::IndexMap;
use serde_json::Value;

fn fx(dir: &std::path::Path) -> RealEffects {
    let cfg = cops_steward_core::types::Config::default();
    let gate = cops_steward_engine::gate::GateOwned {
        sid: "default".into(),
        role: cfg.role.clone(),
        cfg,
        world: Default::default(),
        known_hosts: Default::default(),
        fresh_auto: Default::default(),
        fresh_human: Default::default(),
        blueprints: Default::default(),
    };
    RealEffects::new(
        dir,
        "default",
        "",
        IndexMap::new(),
        Box::new(|| 1000.0),
        Box::new(|_| "ab".into()),
    )
    .with_gate(gate)
}

fn stop(name: &str) -> Action {
    Action {
        kind: "stop".into(),
        name: name.into(),
        reason: "test".into(),
        ..Action::default()
    }
}

fn err_of(v: &Value) -> String {
    v.get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[test]
fn unwired_is_unbound_wired_is_not() {
    let d = tempfile::tempdir().unwrap();
    let (home, state) = (d.path().join("home"), d.path().join("state"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    let sock = format!("lwire{}", std::process::id());
    let tmux = cops_tmux::Tmux::with_socket(sock).tmpdir(d.path().join("tmux"));
    std::fs::create_dir_all(d.path().join("tmux")).unwrap();

    let mut bare = fx(&state);
    assert!(err_of(&bare.session_kind(&stop("yok-oturum"))).starts_with("unbound"));

    let w = LiveWire::build(LiveWireIn {
        state_dir: state.clone(),
        home: home.to_string_lossy().into_owned(),
        repo_dir: d.path().to_string_lossy().into_owned(),
        env: Env::fixed([
            ("HOME", home.to_str().unwrap()),
            ("CLAUDEOPS_DIR", state.to_str().unwrap()),
            ("PATH", "/usr/bin:/bin"),
        ]),
        tmux,
        session_mcp: None,
    })
    .expect("build");
    assert!(w.session_mcp_gap().is_some());
    let mut wired = w.wire(fx(&state), "default", "tr");
    let out = wired.session_kind(&stop("yok-oturum"));
    assert!(!err_of(&out).starts_with("unbound"), "bagli olmali: {out}");
    // tur kapilari kurulur (beyin acilmaz/durdurulmaz; kancalar tembel)
    let _toured = w.tour(fx(&state), "default", "degnekci", "tr");
}

/// R1-01: tick kimliğin kilidini tutarken `tour` eylemi uygulanır; beyin açma AYNI kilidi yeniden almamalı. Kimlik kapalı olduğundan
/// (`default` dışı + enabled=false) beyin açılmaz, yalnız ret döner.
#[test]
fn tour_under_tick_lock_does_not_deadlock() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let d = tempfile::tempdir().unwrap();
        let (home, state) = (d.path().join("home"), d.path().join("state"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(d.path().join("tmux")).unwrap();
        std::fs::write(
            state.join("settings.json"),
            r#"{"stewards": {"lockt": {"enabled": false, "brain_name": "degnekci-lockt"}}}"#,
        )
        .unwrap();
        let w = LiveWire::build(LiveWireIn {
            state_dir: state.clone(),
            home: home.to_string_lossy().into_owned(),
            repo_dir: d.path().to_string_lossy().into_owned(),
            env: Env::fixed([
                ("HOME", home.to_str().unwrap()),
                ("CLAUDEOPS_DIR", state.to_str().unwrap()),
                ("PATH", "/usr/bin:/bin"),
            ]),
            tmux: cops_tmux::Tmux::with_socket(format!("lwlock{}", std::process::id()))
                .tmpdir(d.path().join("tmux")),
            session_mcp: Some(cops_providers::hooks::SessionMcpFactory::new(Vec::new)),
        })
        .expect("build");
        assert!(w.svc().session_mcp.is_some() && w.session_mcp_gap().is_none());
        let local = cops_steward_engine::live::LiveFacts::new(
            cops_procscan::Config::for_dirs(&home, &state),
            &home.to_string_lossy(),
            &state.to_string_lossy(),
            cops_tmux::Tmux::with_socket(format!("lwlock{}", std::process::id()))
                .tmpdir(d.path().join("tmux")),
        );
        let mut f = w
            .tour(fx(&state), "lockt", "degnekci-lockt", "tr")
            .with_local(Box::new(local));
        let out = cops_steward_engine::realports_brain::with_tick_lock("lockt", || {
            f.run_tour(&serde_json::json!([]))
        });
        let _ = tx.send(out);
    });
    let out = rx
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("tick kilidi altında beyin turu kilitlendi");
    assert_eq!(out["ok"], false, "{out}");
    assert!(err_of(&out).contains("disabled"), "{out}");
}

#[test]
fn build_refuses_without_home() {
    let d = tempfile::tempdir().unwrap();
    let r = LiveWire::build(LiveWireIn {
        state_dir: d.path().to_path_buf(),
        home: String::new(),
        repo_dir: String::new(),
        env: Env::fixed([("PATH", "/usr/bin")]),
        tmux: cops_tmux::Tmux::with_socket("x"),
        session_mcp: None,
    });
    assert!(r.is_err());
}
