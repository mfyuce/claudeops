//! Dilim 3a: TODO/DONE/TBD salt okuma ucu (`todofs`), Python `_scan_todo`/`_doc_text_of`/`_todo_sha_of` kurallarıyla.
use cops_steward_core::types::{Project, SessionView};
use cops_steward_engine::todofs::{doc_path, TodoFs};
use indexmap::IndexMap;
use std::collections::HashMap;
use std::path::Path;

fn proj(name: &str, host: &str, notes: &str) -> Project {
    Project {
        name: name.into(),
        host: host.into(),
        notes: notes.into(),
        ..Project::default()
    }
}

fn put(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

#[test]
fn scan_sha_tbd_and_gating() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("alfa");
    put(
        &a.join("TODO.md"),
        "- [ ] bir\n- [ ] SAHİPTE iki\n- [x] üç\n- [ ] Fable cila: x (y)\n",
    );
    put(&a.join("TOBEDECIDED.md"), "## Açık\n### 1) soru — AÇIK\n");
    let projects: IndexMap<String, Project> = [("alfa", ""), ("uzak", "yuhem")]
        .into_iter()
        .map(|(n, h)| (n.to_string(), proj(n, h, "")))
        .collect();
    let cwds: HashMap<&str, String> = [("alfa", a.to_str().unwrap().to_string())].into();
    let cwd_of = |n: &str| cwds.get(n).cloned().unwrap_or_default();
    let fs = TodoFs::new(&projects, &cwd_of);
    assert_eq!(fs.open_work("alfa", false), Some(2));
    assert_eq!(fs.open_work("alfa", true), Some(1));
    assert_eq!(fs.open_work("uzak", false), None);
    assert_eq!(fs.open_work("yok", false), None);
    assert_eq!(fs.oldest_open("alfa"), "bir");
    assert_eq!(fs.todo_sha("alfa").len(), 64);
    assert_eq!(fs.todo_sha("uzak"), "");
    assert_eq!(fs.open_tbd("alfa"), Some(1));
    // cila dışı iş var: ham sayı
    assert_eq!(fs.open_work_gated("alfa"), Some(1));
    put(&a.join("TODO.md"), "- [ ] Fable cila: x (y)\n");
    // yalnız cila + açık TBD: 0
    assert_eq!(fs.open_work_gated("alfa"), Some(0));
    put(&a.join("TOBEDECIDED.md"), "");
    assert_eq!(fs.open_work_gated("alfa"), Some(1));
}

#[test]
fn shared_todo_counts_only_tagged_lines_and_worktree_doc() {
    let d = tempfile::tempdir().unwrap();
    let main = d.path().join("main");
    let wt = d.path().join("wt");
    put(
        &main.join("TODO.md"),
        "- [ ] (rsstew, x) benim\n- [ ] (cops) onun\n",
    );
    std::fs::create_dir_all(main.join(".git/worktrees/wt")).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(
        wt.join(".git"),
        format!("gitdir: {}\n", main.join(".git/worktrees/wt").display()),
    )
    .unwrap();
    std::fs::write(main.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
    assert!(doc_path(wt.to_str().unwrap(), "TODO.md").is_some());
    let projects: IndexMap<String, Project> = ["rsstew", "cops"]
        .iter()
        .map(|n| (n.to_string(), proj(n, "", "")))
        .collect();
    let cwds: HashMap<&str, String> = [
        ("rsstew", wt.to_str().unwrap().into()),
        ("cops", main.to_str().unwrap().into()),
    ]
    .into();
    let cwd_of = |n: &str| cwds.get(n).cloned().unwrap_or_default();
    let fs = TodoFs::new(&projects, &cwd_of);
    assert_eq!(fs.open_work("rsstew", false), Some(1));
    assert_eq!(fs.doc_text("rsstew", "TODO.md"), "");
    assert_eq!(fs.todo_sha("rsstew"), "");
    assert_eq!(fs.open_work("cops", false), Some(2));
}

#[test]
fn ready_check_and_claims() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("alfa");
    put(&a.join("x/READY.done"), "");
    let projects: IndexMap<String, Project> =
        [("alfa".to_string(), proj("alfa", "", "STEWARD-NEXT: bekle"))].into();
    let cwd_of = |_: &str| a.to_str().unwrap().to_string();
    let fs = TodoFs::new(&projects, &cwd_of);
    let check = fs.ready_check();
    let v = SessionView {
        name: "alfa".into(),
        cwd: a.to_str().unwrap().into(),
        ..SessionView::default()
    };
    let got = check(
        &v,
        &[
            "x/READY.done".to_string(),
            "../out".to_string(),
            "yok".to_string(),
        ],
    );
    assert_eq!(got, vec!["x/READY.done".to_string()]);
    assert!(fs.claim_check("alfa").is_empty());
}

#[test]
fn close_ctx_reads_questions_jobs_findings() {
    use cops_steward_engine::closectx::read_close_ctx;
    use cops_steward_engine::reader::Reader;
    let d = tempfile::tempdir().unwrap();
    let st = d.path().join("steward");
    put(
        &d.path().join("settings.json"),
        r#"{"steward":{"enabled":true},"stewards":{"rev":{"role":"reviewer","enabled":true}}}"#,
    );
    put(
        &st.join("questions.json"),
        r#"[{"id":"q1","project":"alfa","text":"?","status":"open","created_at":5.0}]"#,
    );
    put(
        &st.join("jobs.json"),
        r#"[{"project":"beta","state":"queued"}]"#,
    );
    put(
        &st.join("stewards/rev/findings.json"),
        r#"{"f1":{"project":"gamma","state":"approved","created_at":1.0}}"#,
    );
    let r = Reader::new(d.path());
    let settings = r.settings().unwrap();
    let cfg = r.config(&settings, "default").unwrap();
    let (ctx, errs) = read_close_ctx(&r, "default", &cfg, &settings, 100.0, (&[], &[], &[]));
    assert!(errs.is_empty(), "{errs:?}");
    assert!(ctx.open_q.contains("alfa"));
    assert_eq!(ctx.open_q_since.get("alfa"), Some(&5.0));
    assert_eq!(
        ctx.review.get("gamma").map(String::as_str),
        Some("bulgu:approved")
    );
}

#[test]
fn lessons_and_advance_from_reviewer_dirs() {
    use cops_steward_engine::extras::{advance_candidates, lessons, todo_status};
    use cops_steward_engine::reader::Reader;
    let d = tempfile::tempdir().unwrap();
    let st = d.path().join("steward");
    put(
        &d.path().join("settings.json"),
        r#"{"steward":{"enabled":true,"advance_findings":true},"stewards":{"rev":{"role":"reviewer","enabled":true}}}"#,
    );
    let tag = cops_steward_core::lessons::AUTO_TAG;
    put(
        &st.join("stewards/rev/ucli-lessons.md"),
        &format!("# baslik\n{tag} ders bir\n{tag} ders bir\nnot\n"),
    );
    let proj = d.path().join("p");
    put(&proj.join("TODO.md"), "- [ ] x (review f1)\n");
    put(
        &st.join("stewards/rev/findings.json"),
        &format!(
            r#"{{"f1":{{"project":"alfa","state":"exported","severity":"high","where":"a.rs","title":"t","exported_to":"{}"}}}}"#,
            proj.join("TODO.md").display()
        ),
    );
    let r = Reader::new(d.path());
    let settings = r.settings().unwrap();
    let mut cfg = r.config(&settings, "default").unwrap();
    cfg.lessons_project = "alfa".into();
    cfg.advance_findings = true;
    let rv = vec!["rev".to_string()];
    assert_eq!(lessons(&r, &cfg, &rv).len(), 1);
    cfg.lessons_project = "off".into();
    assert!(lessons(&r, &cfg, &rv).is_empty());
    let cwd_of = |n: &str| {
        if n == "alfa" {
            proj.to_string_lossy().into_owned()
        } else {
            String::new()
        }
    };
    let world = cops_steward_core::types::World::default();
    let adv = advance_candidates(&r, &cfg, &rv, &world, &cwd_of, None);
    assert_eq!(adv.len(), 1, "{adv:?}");
    assert_eq!(adv[0].get("todo").and_then(|v| v.as_str()), Some("open"));
    assert_eq!(
        todo_status(proj.join("TODO.md").to_str().unwrap(), "", "f1"),
        "missing"
    );
}
