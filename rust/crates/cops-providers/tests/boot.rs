//! Bağlayan uç: açılış kurtarması yalnız sürdürme sahibinde ([`ResumeOwner`]) ve canlı sürdürme yokken; kompozisyon
//! kökünün onay defteri ve alt ajan kataloğu açılış engeli ([`SpawnRuntime`]). Yalnız geçici dizin ve sahte `/proc`
//! ağacı; gerçek `/proc` testi kendi başlattığı, bayrağı argv'sinde taşıyan çocukla sınırlı.

#[path = "g8/support.rs"]
mod support;

use cops_providers::approval::NewRun;
use cops_providers::pyjson::Py;
use cops_providers::real::approval::ApprovalStore;
use cops_providers::real::boot::{live_resumes, BootRecovery, ResumeOwner, RESUME_FLAG};
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_providers::real::Env;
use cops_providers::Settings;
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use support::Tmp;

fn runtime_with(t: &Tmp, env: Env) -> SpawnRuntime {
    SpawnRuntime::build(RuntimeParts::new(
        t.paths(),
        env,
        "/usr/bin/python3",
        support::file_docs(&t.paths()),
    ))
}

fn runtime(t: &Tmp) -> SpawnRuntime {
    runtime_with(t, t.env(&[]))
}

fn register(a: &ApprovalStore) {
    let argv = vec!["/bin/ucli".to_string()];
    a.register(
        "k1",
        NewRun {
            cwd: "/c",
            session: "",
            argv_resume: &argv,
            owner: "",
        },
    )
    .unwrap();
}

/// Sürdürme başladı (`begin_resume` yazdı), ucli kartı henüz `resumed` yapmadı: kart hâlâ `pending`.
fn in_flight(a: &ApprovalStore) {
    register(a);
    a.set_state("k1", "resuming").unwrap();
    let card = r#"{"id":"a1","kind":"edit","tool":"write_file","summary":"s","expires_at":9e12,"status":"pending"}"#;
    fs::write(
        format!("{}/pending/a1.json", a.dir_for("k1", false).unwrap()),
        card,
    )
    .unwrap();
}

fn state(a: &ApprovalStore) -> String {
    let raw = fs::read_to_string(a.index_path()).unwrap();
    Py::parse(&raw)
        .unwrap()
        .get("k1")
        .unwrap()
        .get("state")
        .unwrap()
        .py_str()
}

fn diag_events(t: &Tmp) -> Vec<Value> {
    fs::read_to_string(t.path("state/diag.log"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect()
}

fn events_named(t: &Tmp, name: &str) -> Vec<Value> {
    diag_events(t)
        .into_iter()
        .filter(|e| e["event"] == name)
        .collect()
}

/// Sahte `/proc`: (pid, argv) çiftleri bu kullanıcıya ait dizinler.
fn fake_proc(t: &Tmp, procs: &[(u32, &[&str])]) -> String {
    let root = t.path("proc");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(format!("{root}/self")).unwrap();
    for (pid, argv) in procs {
        fs::create_dir_all(format!("{root}/{pid}")).unwrap();
        let mut raw = argv.join("\0");
        raw.push('\0');
        fs::write(format!("{root}/{pid}/cmdline"), raw).unwrap();
    }
    root
}

fn own_uid() -> u32 {
    fs::metadata("/proc/self").unwrap().uid()
}

// ------------------------------------------------------------------------------------------------ sahiplik

#[test]
fn ownership_is_exclusive_and_released_on_drop() {
    let t = Tmp::new();
    let first = ResumeOwner::claim(&t.paths()).unwrap();
    assert!(ResumeOwner::claim(&t.paths()).is_err());
    let lock = t.path("state/ucli_approval/resume-owner.lock");
    assert_eq!(fs::metadata(&lock).unwrap().mode() & 0o777, 0o600);
    drop(first);
    // başka iş parçacığının `fork`u tanıtıcıyı kısa süre taşıyabilir: tek deneme değil kısa bekleme
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match ResumeOwner::claim(&t.paths()) {
            Ok(_) => break,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("bırakılan sahiplik alınamadı: {e}"),
        }
    }
}

#[test]
fn a_linked_owner_lock_is_refused() {
    let t = Tmp::new();
    fs::create_dir_all(t.path("state/ucli_approval")).unwrap();
    symlink(
        t.path("elsewhere"),
        t.path("state/ucli_approval/resume-owner.lock"),
    )
    .unwrap();
    assert!(ResumeOwner::claim(&t.paths()).is_err());
    assert!(!std::path::Path::new(&t.path("elsewhere")).exists());
}

// ------------------------------------------------------------------------------------------------ açılış kurtarması

#[test]
fn without_a_live_resume_the_owner_recovers_like_python() {
    let t = Tmp::new();
    let rt = runtime(&t);
    in_flight(&rt.approvals);
    let proc_root = fake_proc(&t, &[(10, &["/bin/ucli", "chat", "--repl"])]);
    let owner = ResumeOwner::claim(&t.paths())
        .unwrap()
        .with_proc_root(proc_root);
    assert_eq!(
        rt.recover_approvals_at_boot(&owner),
        BootRecovery::Recovered(1)
    );
    assert_eq!(state(&rt.approvals), "suspended");
    assert!(events_named(&t, "ucli_approval_recover_skipped").is_empty());
}

#[test]
fn a_live_resume_process_blocks_recovery_and_the_record_stays_resuming() {
    for flag in [vec![RESUME_FLAG, "a1"], vec!["--resume-approval=a1"]] {
        let t = Tmp::new();
        let rt = runtime(&t);
        in_flight(&rt.approvals);
        let mut argv = vec!["/bin/ucli", "chat", "--model", "m"];
        argv.extend(flag.iter().copied());
        let proc_root = fake_proc(&t, &[(7, &["bash"]), (4242, &argv)]);
        let owner = ResumeOwner::claim(&t.paths())
            .unwrap()
            .with_proc_root(proc_root);
        assert_eq!(
            rt.recover_approvals_at_boot(&owner),
            BootRecovery::LiveResume(vec![4242])
        );
        // çift sürdürme yok: kayıt `suspended`a dönmedi, kart yeniden cevaplanamaz
        assert_eq!(state(&rt.approvals), "resuming");
        let skipped = events_named(&t, "ucli_approval_recover_skipped");
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0]["reason"], "live_resume");
        assert_eq!(skipped[0]["pids"], json!([4242]));
    }
}

#[test]
fn an_unreadable_process_list_fails_closed() {
    let t = Tmp::new();
    let rt = runtime(&t);
    in_flight(&rt.approvals);
    let owner = ResumeOwner::claim(&t.paths())
        .unwrap()
        .with_proc_root(t.path("no-such-proc"));
    assert_eq!(
        rt.recover_approvals_at_boot(&owner),
        BootRecovery::ProcUnreadable("FileNotFoundError")
    );
    assert_eq!(state(&rt.approvals), "resuming");
    let skipped = events_named(&t, "ucli_approval_recover_skipped");
    assert_eq!(skipped[0]["reason"], "proc_unreadable");
    assert_eq!(skipped[0]["error"], "FileNotFoundError");
}

#[test]
fn another_users_resume_process_is_not_ours_and_vanished_processes_are_skipped() {
    let t = Tmp::new();
    let root = fake_proc(&t, &[(5, &["/bin/ucli", RESUME_FLAG, "x"])]);
    // cmdline'ı olmayan (okunurken bitmiş) süreç
    fs::create_dir_all(format!("{root}/6")).unwrap();
    let uid = own_uid();
    assert_eq!(
        live_resumes(std::path::Path::new(&root), uid).unwrap(),
        vec![5]
    );
    assert!(
        live_resumes(std::path::Path::new(&root), uid.wrapping_add(1))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn the_real_proc_sees_a_live_child_carrying_the_flag() {
    let mut child = Command::new("/usr/bin/python3")
        .args([
            "-c",
            "import sys,time; sys.stdin.read(); time.sleep(0)",
            RESUME_FLAG,
            "cops-boot-test",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let seen = live_resumes(std::path::Path::new("/proc"), own_uid()).unwrap();
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(seen.contains(&pid), "{pid} görülmedi: {seen:?}");
}

#[test]
fn a_failing_recovery_writes_nothing_and_is_logged_like_python() {
    let t = Tmp::new();
    let rt = runtime(&t);
    register(&rt.approvals);
    rt.approvals.set_state("k1", "suspended").unwrap();
    // sayıya çevrilemeyen `created_at`: Python `float("x")` -> ValueError, hiçbir kayıt yazılmaz
    let raw = fs::read_to_string(rt.approvals.index_path()).unwrap();
    let mut doc: Value = serde_json::from_str(&raw).unwrap();
    doc["k1"]["created_at"] = json!("x");
    fs::write(rt.approvals.index_path(), doc.to_string()).unwrap();
    let before = fs::read(rt.approvals.index_path()).unwrap();
    let owner = ResumeOwner::claim(&t.paths())
        .unwrap()
        .with_proc_root(fake_proc(&t, &[]));
    let got = rt.recover_approvals_at_boot(&owner);
    assert!(
        matches!(&got, BootRecovery::Failed(e) if e.class == "ValueError"),
        "{got:?}"
    );
    assert_eq!(fs::read(rt.approvals.index_path()).unwrap(), before);
    let failed = events_named(&t, "ucli_approval_recover_failed");
    assert_eq!(
        failed[0]["error"],
        "ValueError(\"could not convert string to float: 'x'\")"
    );
}

#[test]
fn a_refused_index_lock_goes_to_the_runtime_log() {
    let t = Tmp::new();
    let rt = runtime(&t);
    register(&rt.approvals);
    let lock = format!("{}.lock", rt.approvals.index_path());
    fs::remove_file(&lock).unwrap();
    symlink(t.path("elsewhere"), &lock).unwrap();
    assert!(rt.approvals.set_state("k1", "suspended").is_err());
    let refused = events_named(&t, "file_lock_refused");
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0]["path"], json!(rt.approvals.index_path()));
}

#[test]
fn the_runtime_shares_one_approval_store() {
    let t = Tmp::new();
    let rt = runtime(&t);
    let a = rt.approvals.clone();
    assert!(std::sync::Arc::ptr_eq(&a, &rt.approvals));
    assert_eq!(a.index_path(), t.path("state/ucli_approval/index.json"));
}

// ------------------------------------------------------------------------------------------------ katalog engeli

const HELP: &str = "Usage: ucli chat [OPTIONS]\n\nOptions:\n      --model <VAL>\n      --price <VAL>\n      --max-session-usd <VAL>\n";

#[test]
fn the_catalog_marks_an_unpriced_model_under_a_session_cap() {
    let t = Tmp::new();
    let bin = t.script("bin/fake-ucli", &format!("printf '%s' '{HELP}'"));
    let rt = runtime(&t);
    let settings = Settings::from_json(&json!({"provider_bin": {"ucli": bin}}).to_string());
    let block = rt.catalog_start_block(&settings, "openai", "nobody-knows-1");
    assert_eq!(block["startable"], json!(false));
    assert!(block["reason"]
        .as_str()
        .unwrap()
        .starts_with("nobody-knows-1: ucli bu modelin fiyatını bilmiyor"));
    // fiyatı bilinen model ve tavansız ayar: engel yok
    assert!(rt
        .catalog_start_block(&settings, "claude", "claude-sonnet-5-5")
        .is_empty());
    let no_cap = Settings::from_json(
        &json!({"provider_bin": {"ucli": bin}, "ucli_max_session_usd": 0}).to_string(),
    );
    assert!(rt
        .catalog_start_block(&no_cap, "openai", "nobody-knows-1")
        .is_empty());
    assert!(events_named(&t, "ucli_agent_catalog_check_failed").is_empty());
}

#[test]
fn a_missing_binary_leaves_the_model_unmarked_and_logs_the_class() {
    let t = Tmp::new();
    let env = Env::fixed([
        ("HOME", t.path("home")),
        ("CLAUDEOPS_DIR", t.path("state")),
        ("PATH", t.path("bin")),
    ]);
    let rt = runtime_with(&t, env);
    let block = rt.catalog_start_block(&Settings::default(), "openai", "nobody-knows-1");
    assert!(block.is_empty());
    let failed = events_named(&t, "ucli_agent_catalog_check_failed");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["model"], "nobody-knows-1");
    assert_eq!(failed[0]["error"], "UcliError");
}

#[test]
fn a_refused_agy_sid_lock_goes_to_the_runtime_log() {
    use cops_providers::agy_resume::AgySidStore;
    let t = Tmp::new();
    let rt = runtime(&t);
    let lock = format!("{}.lock", t.paths().agy_sids_json());
    fs::create_dir_all(t.path("state")).unwrap();
    symlink(t.path("elsewhere"), &lock).unwrap();
    let store = rt.agy_sids();
    assert!(store.locked(&mut || Ok(true)).is_err());
    let refused = events_named(&t, "file_lock_refused");
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0]["path"], json!(t.paths().agy_sids_json()));
}
