//! C8d dilim 7: `RealEffects::preserve_undelivered_answer` (py `_preserve_undelivered_answer`): written (TBD dosyası + yalnız o dosya commit),
//! already (aynı qid ikinci kez yazılmaz), no_folder/remote (yazılmaz, sahibe bildirim), `answer_preserved` günlüğü.
use cops_steward_engine::apply::{Effects, QuestionReq};
use cops_steward_engine::realfx::RealEffects;
use indexmap::IndexMap;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;

fn git(cwd: &std::path::Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn fx(
    dir: &std::path::Path,
    cwd: String,
    notes: Rc<RefCell<Vec<String>>>,
    hosts: HashMap<String, String>,
) -> RealEffects {
    let n = Rc::new(RefCell::new(0u64));
    RealEffects::new(
        dir,
        "default",
        "",
        IndexMap::new(),
        Box::new(|| 1700000000.0),
        Box::new(move |k| {
            *n.borrow_mut() += 1;
            format!("{:0width$x}", *n.borrow(), width = 2 * k)
        }),
    )
    .with_cwd_resolver(Box::new(move |_| cwd.clone()))
    .with_hosts(hosts)
    .with_notifier(Box::new(move |t| {
        notes.borrow_mut().push(t.to_string());
        true
    }))
}

fn ask(f: &mut RealEffects, project: &str) -> String {
    let req = QuestionReq {
        project: project.into(),
        text: "Hangi yol?".into(),
        source: "t".into(),
        options: Value::Null,
        routine: false,
        detail: String::new(),
    };
    let (q, _) = f.add_question_ex(&req);
    f.answer_question(&q.id, "ikinci yol", "owner").unwrap();
    q.id
}

#[test]
fn written_already_no_folder_remote() {
    std::env::set_var("TZ", "UTC");
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("st");
    std::fs::create_dir_all(state.join("steward")).unwrap();
    let repo = d.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "t@example.invalid"]);
    git(&repo, &["config", "user.name", "t"]);
    std::fs::write(repo.join("TOBEDECIDED.md"), "# TBD\n").unwrap();
    git(&repo, &["add", "TOBEDECIDED.md"]);
    git(&repo, &["commit", "-q", "-m", "i"]);
    std::fs::write(repo.join("baska.txt"), "x").unwrap(); // commit'e GİRMEMELİ
    git(&repo, &["add", "baska.txt"]);

    let notes = Rc::new(RefCell::new(vec![]));
    let mut f = fx(
        &state,
        repo.to_string_lossy().into_owned(),
        notes.clone(),
        HashMap::new(),
    );
    let id = ask(&mut f, "p1");
    assert_eq!(f.preserve_undelivered_answer(&id), "written");
    let tbd = std::fs::read_to_string(repo.join("TOBEDECIDED.md")).unwrap();
    assert!(
        tbd.contains(&format!("[{id}]")) && tbd.contains("ikinci yol"),
        "{tbd}"
    );
    assert!(git(&repo, &["log", "-1", "--format=%s"]).contains(&format!("sahip cevabı [{id}]")));
    assert!(!git(&repo, &["show", "--stat", "--format=", "HEAD"]).contains("baska.txt"));
    assert_eq!(f.preserve_undelivered_answer(&id), "already");
    assert!(notes.borrow().is_empty());

    let mut f2 = fx(&state, String::new(), notes.clone(), HashMap::new());
    assert_eq!(f2.preserve_undelivered_answer(&id), "no_folder");
    assert!(notes.borrow()[0].contains("proje klasörü bilinmiyor"));

    let mut h = HashMap::new();
    h.insert("p1".to_string(), "node_b".to_string());
    let mut f3 = fx(
        &state,
        repo.to_string_lossy().into_owned(),
        notes.clone(),
        h,
    );
    assert_eq!(f3.preserve_undelivered_answer(&id), "remote");
    assert!(notes.borrow()[1].contains("uzak proje"));
    assert_eq!(f3.preserve_undelivered_answer("yok"), "failed");

    // proje kökü dışına çıkan bağ: yazılmaz, sahibe nedeniyle bildirilir (P3-08)
    std::fs::remove_file(repo.join("TOBEDECIDED.md")).unwrap();
    std::fs::write(d.path().join("disari.md"), "x\n").unwrap();
    std::os::unix::fs::symlink(d.path().join("disari.md"), repo.join("TOBEDECIDED.md")).unwrap();
    assert_eq!(f.preserve_undelivered_answer(&id), "failed");
    assert!(notes.borrow()[2].contains("dosya yazılamadı"));

    let log = std::fs::read_to_string(state.join("steward/log.jsonl")).unwrap();
    for r in ["written", "already", "no_folder", "remote"] {
        assert!(
            log.contains(&format!("\"result\": \"{r}\""))
                || log.contains(&format!("\"result\":\"{r}\"")),
            "{r}\n{log}"
        );
    }
}
