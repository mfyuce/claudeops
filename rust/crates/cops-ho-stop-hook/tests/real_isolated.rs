//! `RealLocalFacts` GERÇEK tmux + GERÇEK süreç taramasıyla, yalıtılmış ortamda (kalıp: cops-steward-engine `handover_isolated_e2e.rs`):
//! özel tmux soketi, geçici HOME/durum, oturumda koşan `claude` SAHTE bir Python betiği. Canlıya dokunulmaz; yalnız KENDİ soketi kapatılır.
use cops_ep_session::ho_stop::Kind;
use cops_ho_stop_hook::compose::LocalFacts;
use cops_ho_stop_hook::real::RealLocalFacts;
use std::process::Command;
use std::time::{Duration, Instant};

struct Sb {
    dir: tempfile::TempDir,
    socket: String,
}

impl Sb {
    fn tmux_cmd(&self) -> Command {
        let mut c = Command::new("tmux");
        c.args(["-L", &self.socket])
            .env("TMUX_TMPDIR", self.dir.path().join("tmux"))
            .env_remove("TMUX");
        c
    }
}
impl Drop for Sb {
    fn drop(&mut self) {
        let _ = self.tmux_cmd().arg("kill-server").output();
    }
}

fn open_session(name: &str) -> (Sb, cops_procscan::Config, cops_tmux::Tmux) {
    let dir = tempfile::tempdir().unwrap();
    for d in ["home/.claude", "state", "tmux", "ws"] {
        std::fs::create_dir_all(dir.path().join(d)).unwrap();
    }
    let socket = format!(
        "hoiso{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
    );
    let sb = Sb { dir, socket };
    let p = |r: &str| sb.dir.path().join(r);
    std::fs::write(p("ws/run.sh"), format!("#!/bin/bash\nexec -a claude python3 -c 'import time; time.sleep(120)' --remote-control {name} --model claude-opus-5-5\n")).unwrap();
    let st = sb
        .tmux_cmd()
        .args([
            "new-session",
            "-d",
            "-s",
            name,
            "-x",
            "200",
            "-y",
            "50",
            "-c",
        ])
        .arg(p("ws"))
        .arg(format!("/bin/bash {}", p("ws/run.sh").display()))
        .status()
        .unwrap();
    assert!(st.success());
    let cfg = cops_procscan::Config::for_dirs(&p("home"), &p("state"));
    let tmux = cops_tmux::Tmux::with_socket(sb.socket.clone()).tmpdir(p("tmux"));
    (sb, cfg, tmux)
}

#[test]
fn local_facts_see_a_real_isolated_session() {
    let (sb, cfg, tmux) = open_session("hofactsa");
    let p = |r: &str| sb.dir.path().join(r);
    let f = RealLocalFacts::new(
        cfg,
        p("home").to_str().unwrap(),
        p("state").to_str().unwrap(),
        tmux,
    );
    let until = Instant::now() + Duration::from_secs(20);
    let (kind, procs) = loop {
        let r = f.find_running("hofactsa").unwrap();
        if r.0 != Kind::None || Instant::now() > until {
            break r;
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    assert_eq!(kind, Kind::Exact, "{procs:?}");
    assert_eq!(procs.len(), 1);
    assert_eq!(procs[0].name, "hofactsa");
    assert_eq!(procs[0].cli, "claude");
    assert!(!procs[0].cwd.is_empty());
    assert!(f.is_tmux_backed(procs[0].pid).unwrap());
    assert!(f.has_conversation("claude").unwrap());
    assert!(f.busy_pattern("claude").unwrap().is_some());
    // transkript yok: son alışveriş boş ama okunabilir (Some), cli `snapshot_for_live_sid`e doğrudan verilir (claude = None)
    assert!(f
        .last_exchange(&procs[0], procs[0].sid.as_deref())
        .unwrap()
        .is_some());
    assert_eq!(
        f.snapshot_for_live_sid(&procs[0].cwd, &procs[0].cli)
            .unwrap(),
        None
    );
    // codex: aynı cwd'de codex oturumu yok (taranan `claude` sayılmaz), depo boş
    let snap = f
        .snapshot_for_live_sid(&procs[0].cwd, "codex")
        .unwrap()
        .unwrap();
    assert_eq!(
        snap,
        cops_providers::LiveSnapshot::Codex {
            pids: Some(Default::default()),
            sizes: Default::default()
        }
    );
    assert_eq!(f.discover_live_sid(&procs[0], &snap).unwrap(), None);
    // yok adı: Kind::None
    assert_eq!(f.find_running("hofactsyok").unwrap().0, Kind::None);
    // boş ekran/yanıt: meşgul değil
    assert!(!f.busy_now("hofactsa", "esc to interrupt").unwrap());
}

#[test]
fn real_runtime_writes_diag_and_notifies() {
    use cops_ho_stop_hook::compose::HoRuntime;
    use cops_ho_stop_hook::real::RealHoRuntime;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("diag.log");
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let rt = RealHoRuntime::new(
        cops_providers::real::diaglog::DiagLog::new(log.to_string_lossy().to_string()),
        Arc::new(move || {
            n2.fetch_add(1, Ordering::SeqCst);
        }),
    );
    rt.diag("ho_stop_test", vec![("name", "x".into())]);
    rt.notify_status_changed();
    rt.bind_principal(Some("p"));
    rt.emit_event("/api/stop", "", "x", None);
    assert_eq!(n.load(Ordering::SeqCst), 1);
    let t = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(t.contains("ho_stop_test") && t.contains("\"name\""), "{t}");
    assert!(rt.wall() > 1.0e9 && rt.monotonic() >= 0.0);
}

#[test]
fn session_binder_gives_a_fresh_scan_and_real_ctx() {
    use cops_ho_stop_hook::compose::SessionBinder;
    use cops_ho_stop_hook::real::RealSessionBinder;
    use cops_providers::real::docs::StateDocStore;
    use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
    use cops_state::{StateDir, StateDocs};
    use std::sync::{Arc, Mutex};
    let (sb, cfg, tmux) = open_session("hobinda");
    let p = |r: &str| sb.dir.path().join(r);
    let docs = Arc::new(StateDocs::new(StateDir::at(p("state"))));
    let paths = cops_providers::Paths {
        claudeops_dir: p("state").to_string_lossy().into(),
        home: p("home").to_string_lossy().into(),
        repo_dir: sb.dir.path().to_string_lossy().into(),
    };
    let parts = RuntimeParts::new(
        paths,
        cops_providers::real::Env::process(),
        "python3",
        Arc::new(StateDocStore::new(docs.clone())),
    );
    let svc = Arc::new(cops_session_svc::SessionSvc {
        rt: SpawnRuntime::build(parts),
        docs,
        tmux,
        state_dir: p("state"),
        new_chat: Mutex::new(()),
        session_mcp: None,
    });
    let binder = RealSessionBinder::new(
        svc,
        cfg,
        p("home").to_str().unwrap(),
        p("state").to_str().unwrap(),
    );
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let mut names = vec![];
        let mut calls = 0;
        binder.with_session("en", &mut |w| {
            calls += 1;
            names = w.ctx.running.iter().map(|r| r.name.clone()).collect();
            assert_eq!(w.ctx.lang, "en");
            assert!((w.ctx.has_conversation)("claude"));
        });
        assert_eq!(calls, 1, "f tam bir kez çağrılmalı");
        if names.iter().any(|n| n == "hobinda") {
            break;
        }
        assert!(
            Instant::now() < until,
            "oturum taramada görünmedi: {names:?}"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[test]
fn real_gate_defers_agent_related_and_fails_closed() {
    use cops_ho_stop_hook::real::RealHoStopGate;
    use cops_ho_stop_hook::HoStopGate;
    let d = tempfile::tempdir().unwrap();
    let g = RealHoStopGate {
        state_dir: d.path().to_path_buf(),
    };
    assert!(!g.defer_to_python("", "proj", false));
    assert!(g.defer_to_python("", "proj_aj1", false)); // çocuk ajan adı
    assert!(g.defer_to_python("local", "proj_aj1", true));
    assert!(!g.defer_to_python("node_b", "proj_aj1", false)); // uzak: yerel kayıt karar vermez
    std::fs::write(
        d.path().join("ucli_agents.json"),
        r#"{"parents":{"ust":{}},"children":{}}"#,
    )
    .unwrap();
    assert!(g.defer_to_python("", "ust", false)); // kayıtlı üst
    assert!(!g.defer_to_python("", "baska", false));
    std::fs::write(d.path().join("ucli_agents.json"), "{bozuk").unwrap();
    assert!(g.defer_to_python("", "baska", false)); // kapalı yön: bozuk belge = Python'a bırak
}
