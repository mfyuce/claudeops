//! `chat_backup_dry` (Dilim 17 madde 3 + Dilim 16 (a)): kuru koşu apply=false SABİT, hiçbir şey yazmaz; `Unsupported` sayacı.
//! YALNIZ geçici dizinler (gerçek sohbet/yedek deposu/ağ yok).
use cops_periodic::exec::{chat_backup_dry, ChatHooks, ExecError};
use cops_periodic::state::State;
use cops_state::StateDir;

fn snapshot(root: &std::path::Path) -> Vec<(String, u64)> {
    let mut v = Vec::new();
    fn walk(d: &std::path::Path, root: &std::path::Path, v: &mut Vec<(String, u64)>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, v);
            } else {
                let m = e.metadata().unwrap();
                v.push((
                    p.strip_prefix(root).unwrap().to_string_lossy().into(),
                    m.len(),
                ));
            }
        }
    }
    walk(root, root, &mut v);
    v.sort();
    v
}

#[test]
fn dry_run_writes_nothing_outside_counter_db() {
    let td = tempfile::tempdir().unwrap();
    let home = td.path().join("home");
    let repo = td.path().join("repo");
    let state = td.path().join("state");
    for d in [&home, &repo, &state] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::create_dir_all(home.join(".claude/projects/p")).unwrap();
    std::fs::write(home.join(".claude/projects/p/a.jsonl"), "{}\n").unwrap();
    let dir = StateDir::at(&state);
    let st = State::open(&state.join("periodic.db")).unwrap();
    let h = ChatHooks::system(home.to_str().unwrap(), repo.to_str().unwrap());
    let before_home = snapshot(&home);
    let before_repo = snapshot(&repo);
    let r = chat_backup_dry(&dir, &st, &h);
    match r {
        Ok(res) => assert!(!res.applied, "kuru koşu uygulamaz: {}", res.msg),
        Err(ExecError::Unsupported(_)) => {}
        Err(e) => panic!("beklenmeyen: {e}"),
    }
    assert_eq!(snapshot(&home), before_home, "ev değişmedi");
    assert_eq!(snapshot(&repo), before_repo, "depo değişmedi");
    assert!(!state.join("periodic_manifest.json").exists());
    // iş durumu girdisi yazılmadı
    assert!(st.get("chat_backup").unwrap().is_none());
}

#[test]
fn unsupported_counter_increments() {
    let st = State::open_memory().unwrap();
    assert_eq!(st.note_unsupported("chat_backup", 10.0, "a").unwrap(), 1);
    assert_eq!(st.note_unsupported("chat_backup", 20.0, "b").unwrap(), 2);
    let v = st.unsupported_counts().unwrap();
    assert_eq!(v, vec![("chat_backup".into(), 2, 10.0, 20.0, "b".into())]);
}
