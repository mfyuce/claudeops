//! `guards::{open_runs, open_resumes}` birim testleri (copsdev'in geri dönüş/etkinleştirme betiği için).

use cops_ep_orch::guards::{live_run, open_resumes, open_runs};
use cops_ep_orch::OrchState;
use cops_orch_store::OrchStore;
use cops_providers::approval::NewRun;
use cops_providers::real::approval::ApprovalStore;
use cops_providers::Paths;
use cops_state::statedocs::{Backend, StateDocs};
use cops_state::{Json, StateDir};

fn run(id: &str, status: &str) -> Json {
    Json::parse(&format!(
        r#"{{"id": "{id}", "status": "{status}", "results": []}}"#
    ))
    .unwrap()
}

#[test]
fn open_runs_lists_only_active_statuses() {
    let t = tempfile::tempdir().unwrap();
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    assert!(open_runs(&store).is_empty(), "runs/ yok = boş");
    for (id, st) in [
        ("r1", "done"),
        ("r2", "working"),
        ("r3", "failed"),
        ("r4", "briefing"),
        ("r5", "deciding"),
        ("r6", "cancelled"),
        ("r7", "weird"),
    ] {
        store.save_run(&run(id, st)).unwrap();
    }
    // bozuk dosya ve nesne olmayan kayıt atlanır
    std::fs::write(store.runs_dir().join("r8.json"), "{bozuk").unwrap();
    std::fs::write(store.runs_dir().join("r9.json"), "[1]").unwrap();
    assert_eq!(open_runs(&store), vec!["r5", "r4", "r2"]);
}

#[test]
fn open_runs_sees_more_than_the_runs_endpoint_limit() {
    let t = tempfile::tempdir().unwrap();
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    store.save_run(&run("a-old-open", "working")).unwrap();
    for i in 0..30 {
        store.save_run(&run(&format!("z{i:02}"), "done")).unwrap();
    }
    // `/api/orch/runs` yalnız en yeni 20'yi gösterir; bekçi eski açık koşuyu da bulmalı
    assert_eq!(open_runs(&store), vec!["a-old-open"]);
}

/// Python'un başlattığı (bu süreçte etkin olmayan) koşu diskte canlıyken ikinci koşu açılmaz; uzun süredir yazılmayan artık
/// kayıt ise `start`ı kapatmaz.
#[test]
fn a_live_run_on_disk_blocks_a_second_start() {
    let t = tempfile::tempdir().unwrap();
    let dir = StateDir::at(t.path());
    let docs = StateDocs::isolated(dir.clone(), Some(Backend::Files), "");
    let store = OrchStore {
        docs: &docs,
        dir: &dir,
    };
    let save = |id: &str, status: &str, updated: f64| {
        let doc = format!(
            r#"{{"id": "{id}", "status": "{status}", "updated_at": {updated:?}, "worker_timeout": 60.0, "results": []}}"#
        );
        store.save_run(&Json::parse(&doc).unwrap()).unwrap();
    };
    let now = 1_700_000_000.0;
    let new = || "rust-1".to_string();
    save("p0", "done", now);
    save("p1", "working", now - 100_000.0);
    assert_eq!(live_run(&store, None, now), None, "biten ve artık koşu");
    save("p2", "briefing", now - 30.0);
    assert_eq!(live_run(&store, None, now).as_deref(), Some("p2"));
    assert_eq!(live_run(&store, Some("p2"), now), None);

    let state = OrchState::default();
    let err = state.reserve(&store, &new, now).unwrap_err();
    assert!(err.contains("already active (p2)"), "{err}");
    assert_eq!(state.active_run(), None, "red rezervasyon bırakmaz");
    save("p2", "failed", now);
    assert_eq!(state.reserve(&store, &new, now).unwrap(), "rust-1");
    // kendi rezervasyonu (kaydı henüz yok) da engeller
    let err = state.reserve(&store, &new, now).unwrap_err();
    assert!(err.contains("already active (rust-1)"), "{err}");
}

#[test]
fn open_resumes_lists_resuming_records_sorted() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let paths = Paths {
        claudeops_dir: root.to_string_lossy().into_owned(),
        home: root.join("home").to_string_lossy().into_owned(),
        repo_dir: root.to_string_lossy().into_owned(),
    };
    let store = ApprovalStore::new(&paths);
    assert!(open_resumes(&store).is_empty(), "defter yok = boş");
    let argv = vec!["ucli".to_string()];
    let new = || NewRun {
        cwd: "/w",
        session: "s",
        argv_resume: &argv,
        owner: "u",
    };
    for key in ["rb", "ra", "rc"] {
        store.register_suspended(key, new()).unwrap();
    }
    assert!(
        open_resumes(&store).is_empty(),
        "suspended sürdürme sayılmaz"
    );
    assert!(store.begin_resume("rc").unwrap().is_some());
    assert!(store.begin_resume("ra").unwrap().is_some());
    assert_eq!(open_resumes(&store), vec!["ra", "rc"]);
}
