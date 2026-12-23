//! Uçlar koşu sürerken taraf değiştirince (`force_proxy`) iki taraf birbirinin koşusunu tanır: gerçek `web_orch.py` ile.

use cops_ep_orch::recover::{
    mark_owned, runs_in_python, with_cancel_watch, CANCEL_FILE, OWNER_FILE,
};
use cops_ep_orch::OrchState;
use cops_orch_store::OrchStore;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::{Json, StateDir};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(5);

/// `web_orch` (`w`) üstünde `code` koşar; son satır JSON.
fn python(root: &Path, code: &str) -> serde_json::Value {
    let pyroot = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../py")
        .canonicalize()
        .unwrap();
    let head = "import json, sys\nsys.path.insert(0, sys.argv[1])\nfrom claudeops.commands import web_orch as w\n";
    let o = Command::new("python3")
        .args(["-B", "-c", &format!("{head}{code}")])
        .arg(&pyroot)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env("CLAUDEOPS_DIR", root)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "python: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn save(store: &OrchStore<'_>, id: &str, status: &str) {
    let now = cops_state::now();
    let doc = format!(
        r#"{{"id": "{id}", "status": "{status}", "updated_at": {now:?}, "worker_timeout": 60.0, "results": []}}"#
    );
    store.save_run(&Json::parse(&doc).unwrap()).unwrap();
}

#[test]
fn python_refuses_a_second_start_and_its_cancel_reaches_the_rust_run() {
    let t = tempfile::tempdir().unwrap();
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    save(&store, "rs", "working");
    mark_owned(&store, "rs").unwrap();
    let cancel = AtomicBool::new(false);
    let got = with_cancel_watch(&store, "rs", &cancel, POLL, || {
        let got = python(
            t.path(),
            "w._preflight = lambda p: None\n\
             start = w.start_run([{'role': 'worker', 'name': 'a'}], 'g')\n\
             w.recover_at_boot()\n\
             print(json.dumps([start, w.http_cancel({'run_id': 'rs'}), w.http_cancel({'run_id': 'yok'})['ok']]))",
        );
        let t0 = Instant::now();
        while !cancel.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(POLL);
        }
        got
    });
    let error = "a run is already active (rs) — cancel it or wait for it to finish";
    assert_eq!(got, serde_json::json!([[null, error], {"ok": true}, false]));
    assert!(cancel.load(Ordering::SeqCst), "iptal koşucuya ulaşmadı");
    let run = store.load_run("rs").unwrap();
    assert_eq!(
        run.get("status"),
        Some(&Json::from("working")),
        "canlı copsd'nin koşusunu Python açılışı kapatmaz"
    );
}

/// Ön kapı tümden kapatılmışsa copsd bir daha açılmaz: ölen sürecin koşusunu Python kapatır.
#[test]
fn python_closes_the_run_of_a_dead_copsd() {
    let t = tempfile::tempdir().unwrap();
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    save(&store, "rs", "working");
    mark_owned(&store, "rs").unwrap();
    let marker = store.run_dir("rs").unwrap().join(OWNER_FILE);
    let tag = std::fs::read_to_string(&marker).unwrap();
    let pid = tag.split(' ').next().unwrap();
    assert_eq!(pid, std::process::id().to_string());
    // aynı pid, başka başlangıç: pid yeniden kullanılmış
    std::fs::write(&marker, format!("{pid} 1")).unwrap();
    let got = python(
        t.path(),
        "ok = w.http_cancel({'run_id': 'rs'})['ok']\n\
         w.recover_at_boot()\n\
         print(json.dumps([ok, w.get_run('rs')['status']]))",
    );
    assert_eq!(got, serde_json::json!([false, "failed"]));
}

#[test]
fn the_watcher_stops_with_the_run_and_ignores_other_runs() {
    let t = tempfile::tempdir().unwrap();
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    mark_owned(&store, "other").unwrap();
    std::fs::write(store.run_dir("other").unwrap().join(CANCEL_FILE), "").unwrap();
    let cancel = AtomicBool::new(false);
    let t0 = Instant::now();
    // uzun aralık: bitiş yoklamayı beklemez
    let r = with_cancel_watch(&store, "rs", &cancel, Duration::from_secs(60), || 7);
    assert_eq!(r, 7);
    assert!(t0.elapsed() < Duration::from_secs(30));
    assert!(!cancel.load(Ordering::SeqCst));
}

#[test]
fn only_open_unowned_runs_are_python_runs() {
    let t = tempfile::tempdir().unwrap();
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    for (id, status) in [
        ("py", "working"),
        ("old", "done"),
        ("rs", "working"),
        ("unmarked", "working"),
    ] {
        save(&store, id, status);
    }
    mark_owned(&store, "rs").unwrap();
    let state = OrchState::default();
    let _flag = state.register_cancel("unmarked"); // işaretlenemeyen ama bu süreçte süren koşu
    let ours = |id: &str| !runs_in_python(&store, &state, id);
    assert!(!ours("py"));
    for id in ["old", "rs", "unmarked", "yok", "", "../x"] {
        assert!(ours(id), "{id}");
    }
}
