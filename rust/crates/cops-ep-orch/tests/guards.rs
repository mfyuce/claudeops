//! `guards::{open_runs, open_resumes}` birim testleri (copsdev'in geri dönüş/etkinleştirme betiği için).

use cops_ep_orch::guards::{open_resumes, open_runs};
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
