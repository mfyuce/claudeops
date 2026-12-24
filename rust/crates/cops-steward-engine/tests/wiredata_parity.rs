//! `RealWireData` okumaları GERÇEK Python okuyucularına karşı (`tests/py/wiredata_oracle.py`: `_project_for_session`,
//! `get_instance(..)["blueprint"]`, `_cwd_resolver`, `_project_cli`, `_last_launch`), AYNI geçici durum dizininde.
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_session_svc::SessionSvc;
use cops_state::{StateDir, StateDocs};
use cops_steward_engine::realports_wire::WireData;
use cops_steward_engine::realports_wiredata::RealWireData;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

fn repo() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

#[test]
fn wire_data_matches_python_readers() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("state");
    std::fs::create_dir_all(d.join("steward")).unwrap();
    let inst = json!({"instances": {
        "alfa20261215": {"cli": "claude", "cwd": "/w/a", "blueprint": "alfa", "created_at": 5.0, "last_started_at": 9.0},
        "alfa20261216": {"cli": "ucli", "cwd": "/w/a2", "blueprint": "alfa", "created_at": 6.0, "last_started_at": 12.0,
                         "cli_opts": {"service": "evren"}, "permission_mode": "allow-edit", "model": "m1", "effort": "hi"},
        "beta1": {"cli": "agy", "cwd": "/w/b", "blueprint": "beta", "created_at": 7.0, "forgotten": true},
        "gama": {"cli": "weird", "cwd": "/w/g"},
        "delta": {"cli": "codex", "cwd": ""},
        "eps20261001": {"cli": "claude", "cwd": "/w/e", "blueprint": "eps", "created_at": 3.0}
    }});
    std::fs::write(d.join("instances.json"), inst.to_string()).unwrap();
    let proj = |n: &str| json!({"name": n, "phase": "planned", "goal": "g", "priority": 3, "cadence_minutes": 240});
    std::fs::write(
        d.join("steward/projects.json"),
        json!({"alfa": proj("alfa"), "beta": proj("beta"), "delta": proj("delta")}).to_string(),
    )
    .unwrap();
    let names = [
        "alfa",
        "alfa20261215",
        "alfa20261216",
        "beta",
        "beta1",
        "gama",
        "delta",
        "eps",
        "eps20261001",
        "zeta",
        "",
    ];

    let mut c = Command::new("python3")
        .arg(repo().join("rust/crates/cops-steward-engine/tests/py/wiredata_oracle.py"))
        .current_dir(repo().join("py"))
        .env_clear()
        .env("HOME", t.path())
        .env("CLAUDEOPS_DIR", &d)
        .env("TZ", "UTC")
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONPATH", repo().join("py"))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env(
            "PYTHONUSERBASE",
            String::from_utf8(
                Command::new("/usr/bin/python3")
                    .args(["-c", "import site; print(site.getuserbase())"])
                    .output()
                    .unwrap()
                    .stdout,
            )
            .unwrap()
            .trim(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(json!({"names": names}).to_string().as_bytes())
        .unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let py: Value = serde_json::from_slice(&o.stdout).unwrap();

    // kehanet gerçekten bir şey okudu (boş==boş karşılaştırması olmasın)
    assert_eq!(py[1]["cwd"], "/w/a");
    assert_eq!(
        py[0]["last_launch"]["cli"], "ucli",
        "alfa: blueprint'i alfa olan en son başlatılan kayıt"
    );
    assert_eq!(py[0]["project_of"], "alfa");
    assert_eq!(py[1]["project_of"], "alfa");
    assert!(
        py[4]["last_launch"].is_null() || py[4]["last_launch"]["cli"] != "agy",
        "unutulmuş kayıt dışlanır"
    );
    assert_eq!(py[5]["cli"], "claude", "tanınmayan cli = varsayılan");

    let docs = Arc::new(StateDocs::new(StateDir::at(&d)));
    let paths = cops_providers::Paths {
        claudeops_dir: d.to_string_lossy().into(),
        home: t.path().to_string_lossy().into(),
        repo_dir: t.path().to_string_lossy().into(),
    };
    let parts = RuntimeParts::new(
        paths,
        cops_providers::real::Env::process(),
        "python3",
        Arc::new(StateDocStore::new(docs.clone())),
    );
    let svc = Arc::new(SessionSvc {
        rt: SpawnRuntime::build(parts),
        docs,
        tmux: cops_tmux::Tmux::with_socket("cops-test-none"),
        state_dir: d.clone(),
        new_chat: Mutex::new(()),
        session_mcp: None,
    });
    let cfg = cops_procscan::Config::for_dirs(t.path(), &d);
    let w = RealWireData::new(svc, cfg, t.path().to_str().unwrap(), d.clone(), "default");
    for (i, n) in names.iter().enumerate() {
        let want = &py[i];
        assert_eq!(
            json!(w.project_of(n)),
            want["project_of"],
            "project_of {n:?}"
        );
        assert_eq!(
            json!(w.blueprint_of(n)),
            want["blueprint"],
            "blueprint {n:?}"
        );
        assert_eq!(json!(w.cwd_of(n)), want["cwd"], "cwd {n:?}");
        assert_eq!(json!(w.project_cli(n)), want["cli"], "cli {n:?}");
        assert_eq!(
            json!(w.last_launch(n)),
            want["last_launch"],
            "last_launch {n:?}"
        );
    }
}
