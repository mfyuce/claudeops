//! Açılış kurtarması: Python `web_orch.recover_at_boot` kehaneti + copsd'nin sahiplik işareti.

use cops_ep_orch::recover::{any_owned, is_owned, mark_owned, recover_at_boot, OWNER_FILE};
use cops_ep_orch::OrchState;
use cops_orch_store::OrchStore;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::{Json, StateDir};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

const PROBE: &str = r#"
import json, sys
from unittest import mock
from claudeops.commands import web_orch as w
log = []
w._ACTIVE_RUN_ID = "e-active"
with mock.patch.object(w, "diag_log", lambda ev, **f: log.append([ev, f])), \
     mock.patch.object(w.time, "time", lambda: 1700000000.5):
    w.recover_at_boot()
print(json.dumps(log))
"#;

/// Dosya adı -> ham içerik (alan sırası ve bilinmeyen alanlar korunmalı).
const DOCS: [(&str, &str); 7] = [
    (
        "a",
        r#"{"id": "a", "created_at": 1.0, "updated_at": 2.0, "status": "working", "task": "ğ", "results": [{"seq": 1}], "outcome": null, "error": null, "brief": "", "ek": 3}"#,
    ),
    ("b", r#"{"id": "b", "status": "briefing"}"#),
    ("c", r#"{"id": "c", "status": "deciding", "outcome": null}"#),
    ("d", r#"{"id": "d", "status": "done"}"#),
    ("e", r#"{"id": "e-active", "status": "working"}"#),
    ("f", r#"{"id": "f", "status": "needs_human"}"#),
    ("g", "[1]"),
];

fn seed(root: &Path) {
    let runs = root.join("orchestration/runs");
    std::fs::create_dir_all(&runs).unwrap();
    for (n, body) in DOCS {
        std::fs::write(runs.join(format!("{n}.json")), body).unwrap();
    }
}

fn files(root: &Path) -> BTreeMap<String, String> {
    std::fs::read_dir(root.join("orchestration/runs"))
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().is_file())
        .map(|e| {
            (
                e.file_name().into_string().unwrap(),
                std::fs::read_to_string(e.path()).unwrap(),
            )
        })
        .collect()
}

#[test]
fn recover_matches_python() {
    let t = tempfile::tempdir().unwrap();
    let (dpy, drs) = (t.path().join("py"), t.path().join("rs"));
    seed(&dpy);
    seed(&drs);
    let pyroot = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let o = Command::new("python3")
        .args([
            "-B",
            "-c",
            &format!("import sys\nsys.path.insert(0, sys.argv[1])\n{PROBE}"),
        ])
        .arg(&pyroot)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("CLAUDEOPS_DIR", &dpy)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let want: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();

    let dir = StateDir::at(&drs);
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    let state = OrchState::default();
    state.set_active(Some("e-active".into()));
    let log = RefCell::new(Vec::new());
    recover_at_boot(&store, &state, 1_700_000_000.5, &|_| true, &|id| {
        log.borrow_mut()
            .push(serde_json::json!(["orch_run_interrupted", {"run_id": id}]));
    })
    .unwrap();
    assert_eq!(serde_json::Value::Array(log.into_inner()), want);
    assert_eq!(files(&drs), files(&dpy));
    let a = store.load_run("a").unwrap();
    assert_eq!(a.get("status"), Some(&Json::from("failed")));
}

#[test]
fn runs_not_started_by_copsd_are_left_alone() {
    let t = tempfile::tempdir().unwrap();
    seed(t.path());
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    assert!(!any_owned(&store));
    mark_owned(&store, "a").unwrap();
    assert!(any_owned(&store));
    mark_owned(&store, "d").unwrap();
    assert!(mark_owned(&store, "../x").is_err());
    let marker = store.run_dir("a").unwrap().join(OWNER_FILE);
    let mode = std::fs::metadata(&marker).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert!(is_owned(&store, "a") && !is_owned(&store, "b") && !is_owned(&store, "../x"));

    let hit = RefCell::new(Vec::new());
    recover_at_boot(
        &store,
        &OrchState::default(),
        1.0,
        &|id| is_owned(&store, id),
        &|id| hit.borrow_mut().push(id.to_string()),
    )
    .unwrap();
    assert_eq!(hit.into_inner(), vec!["a".to_string()]);
    let status = |id: &str| store.load_run(id).unwrap().get("status").cloned();
    assert_eq!(status("a"), Some(Json::from("failed")));
    assert_eq!(
        status("b"),
        Some(Json::from("briefing")),
        "Python'un koşusu"
    );
    assert_eq!(status("d"), Some(Json::from("done")), "biten koşu");
}
