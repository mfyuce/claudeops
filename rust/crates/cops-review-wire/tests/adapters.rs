//! Gerçek durum dizini (geçici) üzerinde `StewardOwnership` + `StewardQuestions`.
use cops_review_run::remote::ops::{
    owner_of, remote_projects, RemoteOwnership, RemoteQuestions, ASK_OPTIONS, ASK_SOURCE,
};
use cops_review_wire::{StewardOwnership, StewardQuestions};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};

fn write(p: &Path, v: &Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

fn fixture(d: &Path) {
    write(
        &d.join("settings.json"),
        &json!({"steward": {"enabled": true, "lang": "en"},
                "stewards": {"iso": {"enabled": false}, "rev": {"role": "reviewer"}}}),
    );
    write(
        &d.join("steward/projects.json"),
        &json!({"far": {"phase": "planned", "host": "node_b", "review_where": "ask", "local_path": "/tmp/far"},
                "loc": {"phase": "planned"}}),
    );
    write(
        &d.join("steward/stewards/iso/projects.json"),
        &json!({"other": {"phase": "planned", "host": "acme"}}),
    );
}

#[test]
fn ownership_reads_index_projects_and_lang() {
    let t = tempfile::tempdir().unwrap();
    fixture(t.path());
    let o = StewardOwnership::new(t.path());
    let idx = o.index();
    assert_eq!(idx.owners.get("far").map(String::as_str), Some("default"));
    assert_eq!(idx.owners.get("other").map(String::as_str), Some("iso"));
    assert_eq!(idx.hosts.get("far").map(String::as_str), Some("node_b"));
    assert!(!idx.hosts.contains_key("loc"));
    let p = o.project("default", "far").unwrap();
    assert_eq!(
        (
            p.review_where.as_str(),
            p.local_path.as_str(),
            p.host.as_str()
        ),
        ("ask", "/tmp/far", "node_b")
    );
    assert!(o.project("default", "yok").is_none());
    assert!(o.project("nosuch", "far").is_none());
    assert_eq!(o.lang("default"), "en");
    let rp = remote_projects(&o, None);
    assert_eq!(rp.keys().cloned().collect::<Vec<_>>(), vec!["far", "other"]);
    assert_eq!(owner_of(&o, "other"), "iso");
    assert_eq!(owner_of(&o, "yok"), "default");
}

#[test]
fn ownership_errors_become_empty() {
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("settings.json"), "{bozuk").unwrap();
    let o = StewardOwnership::new(t.path());
    assert!(o.index().owners.is_empty());
    assert_eq!(o.lang("default"), "tr");
    assert!(o.project("default", "x").is_none());
}

#[test]
fn questions_add_load_mark_asked_notify() {
    let t = tempfile::tempdir().unwrap();
    fixture(t.path());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = seen.clone();
    let q = StewardQuestions::new(t.path()).with_notifier(Box::new(move |sid, q| {
        s2.lock().unwrap().push((sid.to_string(), q.id.clone()));
    }));
    assert!(q.load("default").unwrap().is_empty());
    let added = q
        .add(
            "default",
            "far",
            "Uzak projeyi nasıl inceleyeyim?",
            &ASK_OPTIONS,
        )
        .unwrap();
    assert_eq!(
        (
            added.project.as_str(),
            added.status.as_str(),
            added.source.as_str()
        ),
        ("far", "open", ASK_SOURCE)
    );
    assert!(added.id.starts_with('q'));
    let all = q.load("default").unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, added.id);
    // dosya içeriği: seçenekler yazıldı
    let raw: Value = serde_json::from_str(
        &std::fs::read_to_string(t.path().join("steward/questions.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(raw[0]["options"], json!(ASK_OPTIONS));
    q.mark_asked("default", "far").unwrap();
    q.notify("default", &added);
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        &[("default".to_string(), added.id.clone())]
    );
    // olmayan kimlik/proje: Err (Python istisnası)
    assert!(q.mark_asked("default", "Gecersiz Ad").is_err());
    // bildirici yoksa notify sessiz
    StewardQuestions::new(t.path()).notify("default", &added);
}
