//! Dilim 3a: TODO/DONE/TBD salt okuma ucu (`todofs`), Python `_scan_todo`/`_doc_text_of`/`_todo_sha_of` kurallarıyla.
use cops_steward_core::types::{Idea, Project, SessionView};
use cops_steward_engine::ideaexport::append_idea_item;
use cops_steward_engine::todofs::{
    doc_lookup, doc_path, doc_write_path, read_doc, write_doc, DocLookup, TodoFs,
};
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
    let projects: IndexMap<String, Project> = [("alfa", ""), ("uzak", "node_b")]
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
    // "en eski açık madde" de yalnız projeye etiketli satırdan gelir
    put(
        &main.join("TODO.md"),
        "- [ ] (cops) onun\n- [ ] (rsstew, x) benim\n",
    );
    assert_eq!(fs.oldest_open("rsstew"), "(rsstew, x) benim");
    assert_eq!(fs.oldest_open("cops"), "(cops) onun");
    put(&main.join("TODO.md"), "- [ ] (cops) onun\n");
    assert_eq!(fs.oldest_open("rsstew"), "");
}

/// P5-03: "iş yok" kapatması yalnız var ama okunamayan TODO.md'de durur (`None`); dosya yoksa 0.
#[test]
fn close_count_is_unknown_only_for_an_unreadable_file() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("alfa");
    std::fs::create_dir_all(&a).unwrap();
    let projects: IndexMap<String, Project> = [("alfa".to_string(), proj("alfa", "", ""))].into();
    let cwd_of = |_: &str| a.to_str().unwrap().to_string();
    let fs = TodoFs::new(&projects, &cwd_of);
    let todo = a.join("TODO.md");
    assert_eq!(fs.open_work_close("alfa"), Some(0));
    put(&todo, "- [ ] bir\n");
    assert_eq!(fs.open_work_close("alfa"), Some(1));
    // 2 MB'ı aşan dosya hâlâ sayılır
    put(&todo, &format!("{}\n- [ ] bir\n", "x".repeat(2_100_000)));
    assert_eq!(fs.open_work_close("alfa"), Some(1));
    std::fs::File::options()
        .write(true)
        .open(&todo)
        .unwrap()
        .set_len(cops_steward_engine::todofs::TODO_MAX_BYTES + 1)
        .unwrap();
    assert_eq!(fs.open_work_close("alfa"), None);
    std::fs::remove_file(&todo).unwrap();
    std::os::unix::fs::symlink("/yok/TODO.md", &todo).unwrap();
    assert_eq!(fs.open_work_close("alfa"), None);
}

/// F11-4: bakılamayan TODO.md "0 açık iş" değildir (klasör bilinmiyor/yok, `.git` dosyası okunamıyor ya da tanınmıyor).
#[test]
fn close_count_is_unknown_when_the_lookup_itself_failed() {
    let d = tempfile::tempdir().unwrap();
    let (main, wt) = (d.path().join("main"), d.path().join("wt"));
    let gitdir = main.join(".git/worktrees/wt");
    std::fs::create_dir_all(&gitdir).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    put(&gitdir.join("commondir"), "../..\n");
    let link = format!("gitdir: {}\n", gitdir.display());
    put(&wt.join(".git"), &link);
    put(&main.join("TODO.md"), "- [ ] (w) iş\n");
    let projects: IndexMap<String, Project> = [("p".to_string(), proj("p", "", ""))].into();
    let count = |cwd: &str| {
        let cwd = cwd.to_string();
        let cwd_of = move |_: &str| cwd.clone();
        let fs = TodoFs::new(&projects, &cwd_of);
        fs.open_work_close("p")
    };
    let w = wt.to_str().unwrap();
    assert_eq!(count(w), Some(1));
    assert_eq!(count(""), None);
    assert_eq!(count(d.path().join("yok").to_str().unwrap()), None);
    put(&wt.join(".git"), "bozuk\n");
    assert_eq!(doc_lookup(w, "TODO.md"), DocLookup::Unknown);
    assert_eq!(count(w), None);
    // `.git` tanınmasa da kendi klasöründeki dosya bulunur
    put(&wt.join("TODO.md"), "- [x] biten\n");
    assert_eq!(count(w), Some(0));
    std::fs::remove_file(wt.join("TODO.md")).unwrap();
    // gerçekten yok
    put(&wt.join(".git"), &link);
    std::fs::remove_file(main.join("TODO.md")).unwrap();
    assert_eq!(doc_lookup(w, "TODO.md"), DocLookup::Missing);
    assert_eq!(count(w), Some(0));
    let plain = d.path().join("duz");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(count(plain.to_str().unwrap()), Some(0));
}

/// P5-07: worktree projesinde ana checkout'a yazılan bulgu bulunur, başka klasördeki bulunmaz.
#[test]
fn exported_finding_in_the_main_checkout_is_found() {
    use cops_steward_engine::extras::todo_status;
    let d = tempfile::tempdir().unwrap();
    let (main, wt, other) = (
        d.path().join("ana"),
        d.path().join("wt"),
        d.path().join("baska"),
    );
    let line = "- [ ] (review p:a:R-1) düzelt\n";
    put(&main.join("TODO.md"), line);
    put(&other.join("TODO.md"), line);
    let gitdir = main.join(".git/worktrees/wt");
    std::fs::create_dir_all(&gitdir).unwrap();
    put(&wt.join(".git"), &format!("gitdir: {}\n", gitdir.display()));
    let st =
        |p: &Path, cwd: &Path| todo_status(p.to_str().unwrap(), cwd.to_str().unwrap(), "p:a:R-1");
    assert_eq!(st(&main.join("TODO.md"), &wt), "open");
    assert_eq!(st(&other.join("TODO.md"), &wt), "missing");
    assert_eq!(st(&main.join("TODO.md"), &other), "missing");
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
    let (ctx, errs) = read_close_ctx(
        &r,
        "default",
        &cfg,
        &settings,
        100.0,
        (&[], &[], &Ok(vec![])),
    );
    assert!(errs.is_empty(), "{errs:?}");
    // F11-6: okunamayan ilerletme adayı "bekleyen yok" sayılmaz
    let bad = Err("findings".to_string());
    let (_, errs) = read_close_ctx(&r, "default", &cfg, &settings, 100.0, (&[], &[], &bad));
    assert_eq!(errs, ["review:findings"]);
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
    let adv = advance_candidates(&r, &cfg, &rv, &world, &cwd_of, None).unwrap();
    assert_eq!(adv.len(), 1, "{adv:?}");
    assert_eq!(adv[0].get("todo").and_then(|v| v.as_str()), Some("open"));
    assert_eq!(
        todo_status(proj.join("TODO.md").to_str().unwrap(), "", "f1"),
        "missing"
    );
}

/// F11-6: reviewer bulguları okunamazsa aday listesi boş DEĞİL, hatadır.
#[test]
fn unreadable_findings_are_an_error() {
    use cops_steward_engine::extras::advance_candidates;
    use cops_steward_engine::reader::Reader;
    let d = tempfile::tempdir().unwrap();
    // UTF-8 olmayan içerik: Python `_load_json` de yükseltir (klasör ya da okuma hatası orada "yok" sayılır).
    std::fs::create_dir_all(d.path().join("steward/stewards/rev")).unwrap();
    std::fs::write(
        d.path().join("steward/stewards/rev/findings.json"),
        b"\xff\xfe",
    )
    .unwrap();
    let r = Reader::new(d.path());
    let rv = vec!["rev".to_string()];
    let world = cops_steward_core::types::World::default();
    let mut cfg = cops_steward_core::types::Config::default();
    let read = |cfg: &_| advance_candidates(&r, cfg, &rv, &world, &|_| String::new(), None);
    cfg.advance_findings = false;
    assert_eq!(read(&cfg), Ok(vec![]));
    cfg.advance_findings = true;
    assert!(read(&cfg).is_err());
}

/// P3-06/P3-08: symlink belge bağın ARKASINA yazılır; kök dışına çıkan bağ ve kırık bağ yazılmaz; yoksa klasörde yeni yol.
#[test]
fn doc_write_path_never_replaces_a_link() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().canonicalize().unwrap();
    let (main, wt) = (root.join("main"), root.join("wt"));
    let gd = main.join(".git/worktrees/wt");
    std::fs::create_dir_all(&gd).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    put(&gd.join("commondir"), "../..\n");
    put(&wt.join(".git"), &format!("gitdir: {}\n", gd.display()));
    put(&main.join("TODO.md"), "- [ ] eski\n");
    let link = wt.join("TODO.md");
    std::os::unix::fs::symlink(main.join("TODO.md"), &link).unwrap();
    let w = wt.to_str().unwrap();
    let p = doc_write_path(w, "TODO.md").unwrap();
    assert_eq!(p, main.join("TODO.md"));
    let idea = Idea {
        id: "i1".into(),
        text: "yeni fikir".into(),
        ..Idea::default()
    };
    assert!(append_idea_item(&p, &idea, "2026-12-22").unwrap());
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(std::fs::read_to_string(main.join("TODO.md"))
        .unwrap()
        .contains("yeni fikir"));
    assert_eq!(doc_write_path(w, "DONE.md"), Some(wt.join("DONE.md")));
    put(&root.join("disari.md"), "x\n");
    std::os::unix::fs::symlink(root.join("disari.md"), wt.join("OUT.md")).unwrap();
    std::os::unix::fs::symlink(root.join("yok.md"), wt.join("KIRIK.md")).unwrap();
    assert_eq!(doc_write_path(w, "OUT.md"), None);
    assert_eq!(doc_write_path(w, "KIRIK.md"), None);
}

/// Python `errors="surrogateescape"`: UTF-8 olmayan baytlar aynen geri yazılır; belirsiz (özel kullanım karakterli) belge okunmaz.
#[test]
fn doc_bytes_round_trip() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("a.md");
    assert_eq!(read_doc(&p).unwrap(), "");
    std::fs::write(&p, b"- \xe7ay\r\n\xff\xfe \xc3\xa7\n").unwrap();
    let text = read_doc(&p).unwrap();
    write_doc(&p, &format!("{text}- son \u{e7}\n")).unwrap();
    assert_eq!(
        std::fs::read(&p).unwrap(),
        b"- \xe7ay\n\xff\xfe \xc3\xa7\n- son \xc3\xa7\n"
    );
    std::fs::write(&p, "x \u{10F7E7}\n").unwrap();
    assert!(read_doc(&p).is_err());
}
