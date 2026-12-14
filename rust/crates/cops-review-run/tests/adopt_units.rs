//! D5 küçük birim sınamaları (GERÇEK süreç AÇMAZ): sahte `/proc` kökü ile `AdoptedProc`, sinyal yetkisi (pid yeniden kullanımı ya da
//! grup lideri olmayan süreçlere HİÇBİR sinyal gitmez), sohbet kaydından kurtarma, açık koşu bekçisi.
mod common;
use common::*;
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_run::adopt::{adoptable, recover_from_io, AdoptedProc, SIGNALLED_RC};
use cops_review_run::env::{RealPaths, RealReviewEnv, ReviewEnv, ReviewSettings, Timing};
use cops_review_run::guards::{open_runs, NoRemote, OpenRuns, RemoteRuns};
use cops_review_run::runner::{RunCfg, Runner};
use cops_review_run::secret::{EnvPairs, Secret};
use cops_state::json::{Json, Map};
use cops_state::{Backend, StateDir, StateDocs};
use serde_json::{json, Value};
use std::fs::File;
use std::io;
use std::path::Path;
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn stat_line(pid: i64, comm: &str, state: &str, pgrp: i64, start: &str) -> String {
    // pid (comm) state ppid pgrp session tty tpgid flags minflt cminflt majflt cmajflt utime stime cutime cstime priority nice
    // num_threads itrealvalue starttime ...
    format!("{pid} ({comm}) {state} 1 {pgrp} {pgrp} 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0 0")
}

fn put_proc(root: &Path, pid: i64, comm: &str, state: &str, pgrp: i64, start: &str) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("stat"), stat_line(pid, comm, state, pgrp, start)).unwrap();
}

#[test]
fn adopted_proc_liveness_uses_pid_and_start_time_and_ignores_zombies() {
    let d = tempfile::tempdir().unwrap();
    let proc_root = d.path().join("proc");
    let rc = d.path().join("x.rc");
    let root = proc_root.to_str().unwrap();
    // `comm` boşluk ve parantez taşıyabilir
    put_proc(&proc_root, 500, "we ird) na(me", "S", 500, "9001");
    let mut a = AdoptedProc::new(500, "9001", rc.to_str().unwrap(), root);
    assert!(a.alive() && a.owns_group());
    assert_eq!(a.signal_pid(), Some(500));
    assert_eq!(a.poll(), None);
    // başlangıç saati farklı = pid yeniden kullanılmış: ölü, SİNYAL YOK
    let reused = AdoptedProc::new(500, "1", rc.to_str().unwrap(), root);
    assert!(!reused.alive() && !reused.owns_group() && reused.signal_pid().is_none());
    // grup lideri değil: canlı ama sinyal yetkisi yok
    put_proc(&proc_root, 501, "x", "S", 77, "5");
    let nl = AdoptedProc::new(501, "5", rc.to_str().unwrap(), root);
    assert!(nl.alive() && !nl.owns_group() && nl.signal_pid().is_none());
    // pid <= 1 ve taşan pid asla sinyal almaz
    put_proc(&proc_root, 1, "init", "S", 1, "1");
    assert!(AdoptedProc::new(1, "1", "", root).signal_pid().is_none());
    assert!(AdoptedProc::new(i64::MAX, "1", "", root)
        .signal_pid()
        .is_none());
    assert!(!AdoptedProc::new(-5, "1", "", root).alive());
    // zombi ölü sayılır; `.rc` yoksa -15
    put_proc(&proc_root, 500, "x", "Z", 500, "9001");
    assert!(!a.alive());
    assert_eq!(a.poll(), Some(SIGNALLED_RC));
    assert_eq!(a.returncode(), Some(SIGNALLED_RC));
    // `.rc` varsa o
    let mut b = AdoptedProc::new(500, "9001", rc.to_str().unwrap(), root);
    std::fs::write(&rc, "0").unwrap();
    assert_eq!(b.poll(), Some(0));
    // süreç hiç yok
    let mut c = AdoptedProc::new(999, "1", rc.to_str().unwrap(), root);
    std::fs::write(&rc, "7").unwrap();
    assert_eq!(c.poll(), Some(7));
}

fn rec(v: Value) -> Map {
    match Json::parse(&v.to_string()).unwrap() {
        Json::Object(m) => m,
        _ => unreachable!(),
    }
}

#[test]
fn adoptable_requires_every_field_and_the_stdout_file() {
    let d = tempfile::tempdir().unwrap();
    let md = d.path().join("r.md");
    let (md_s, out) = (md.to_str().unwrap(), d.path().join("r.stdout"));
    let good = json!({"detached": true, "pid": 12, "proc_start": "34", "report": md_s,
        "target": {"mode": "evren", "model": "glm", "slug": "m1", "effort": null, "lens": "dry"}});
    assert!(
        adoptable(&rec(good.clone()), "/proc").is_none(),
        "stdout yok"
    );
    std::fs::write(&out, "").unwrap();
    let a = adoptable(&rec(good.clone()), "/proc").expect("tam kayıt");
    assert_eq!(
        (
            a.target.mode.as_str(),
            a.target.lens.as_str(),
            a.target.effort.as_str()
        ),
        ("evren", "dry", "")
    );
    assert_eq!((a.proc.pid, a.proc.start.as_str()), (12, "34"));
    assert!(a.proc.rc_path.ends_with("r.rc"));
    for (k, bad) in [
        ("detached", json!(false)),
        ("pid", json!("12")),
        ("report", json!("/x/r.txt")),
        ("target", json!("bozuk")),
        ("target", json!({"mode": "evren"})),
    ] {
        let mut g = good.clone();
        g[k] = bad;
        assert!(adoptable(&rec(g), "/proc").is_none(), "{k}");
    }
}

#[test]
fn recover_from_io_joins_assistant_chunks_and_takes_the_last_header() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.io.jsonl");
    let lines = [
        json!({"role": "assistant", "kind": "delta", "text": "## R-1 | P2 | a | Eski\n"}),
        json!({"role": "tool", "kind": "x", "text": "yok sayılır"}),
        json!({"role": "assistant", "kind": "result", "text": "gövde\n\n## R-1 | P1 | b | Son\nson gövde"}),
    ];
    let mut t: String = lines.iter().map(|l| format!("{l}\n")).collect();
    t.push_str("bozuk satır\n");
    std::fs::write(&p, t).unwrap();
    assert_eq!(
        recover_from_io(p.to_str().unwrap()),
        "## R-1 | P1 | b | Son\nson gövde"
    );
    assert_eq!(recover_from_io(d.path().join("yok").to_str().unwrap()), "");
    let link = d.path().join("l.io.jsonl");
    std::os::unix::fs::symlink(&p, &link).unwrap();
    assert_eq!(
        recover_from_io(link.to_str().unwrap()),
        "",
        "symlink izlenmez"
    );
}

/// Sinyalleri SAYAN ama GÖNDERMEYEN ortam (gerçek `/proc` yerine sahte kök).
struct CountingEnv {
    inner: RealReviewEnv,
    kills: Mutex<Vec<(u32, i32)>>,
}

impl ReviewEnv for CountingEnv {
    fn settings(&self) -> &dyn ReviewSettings {
        self.inner.settings()
    }
    fn now(&self) -> f64 {
        self.inner.now()
    }
    fn timing(&self) -> Timing {
        self.inner.timing()
    }
    fn ucli_key(&self) -> Secret {
        self.inner.ucli_key()
    }
    fn anthropic_key(&self) -> Secret {
        self.inner.anthropic_key()
    }
    fn anthropic_key_file(&self) -> String {
        self.inner.anthropic_key_file()
    }
    fn real_home(&self) -> String {
        self.inner.real_home()
    }
    fn agy_log_dir(&self) -> String {
        self.inner.agy_log_dir()
    }
    fn spawn_detached(
        &self,
        _: &[String],
        _: &str,
        _: &EnvPairs,
        _: File,
        _: File,
        _: &str,
    ) -> io::Result<Child> {
        Err(io::Error::other("bu ortam süreç başlatmaz"))
    }
    fn proc_start(&self, pid: u32) -> String {
        self.inner.proc_start(pid)
    }
    fn proc_root(&self) -> String {
        self.inner.proc_root()
    }
    fn read_rc(&self, rc_path: &str) -> Option<i64> {
        self.inner.read_rc(rc_path)
    }
    fn killpg(&self, pid: u32, sig: i32) -> bool {
        if sig != 0 {
            self.kills.lock().unwrap().push((pid, sig));
        }
        false // HİÇBİR gerçek sinyal gitmez
    }
}

struct Fx {
    l: Lay,
    env: Arc<CountingEnv>,
    runner: Arc<Runner>,
    md: String,
    proc_root: std::path::PathBuf,
}

const PID: i64 = 424_242;

/// Sahte `/proc` kökünde canlı bir süreç + `detached` kayıt (`pgrp`: süreç grubu; liderse `pid`).
fn fixture_with_fake_proc(d: &Path, pgrp: i64) -> Fx {
    let l = Lay { d: d.to_path_buf() };
    reset(&l, &json!({}));
    let w = world(&l, &[], 0.3, Some(1_797_000_000.5), None);
    let proc_root = d.join("fakeproc");
    put_proc(&proc_root, PID, "ucli", "S", pgrp, "4242");
    let home = l.home().to_string_lossy().into_owned();
    let inner = RealReviewEnv::new(
        w.settings.clone(),
        RealPaths::under(&home, &format!("{home}/.claude/claudeops/ucli_api_key")),
    )
    .with_clock(Arc::new(|| 1_797_000_000.5))
    .with_proc_root(proc_root.to_str().unwrap())
    .with_timing(Timing {
        step: Duration::from_millis(100),
        heartbeat: Duration::from_secs(100),
        kill_grace: Duration::from_millis(300),
        kill_wait: Duration::from_millis(600),
    });
    let env = Arc::new(CountingEnv {
        inner,
        kills: Mutex::new(vec![]),
    });
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(l.state()),
        Some(Backend::Files),
        "",
    ));
    let store = Arc::new(ReviewStore::new(docs, ReviewPaths::at(l.steward())));
    let runner = Runner::new(env.clone(), store, "default");
    let dir = l
        .steward()
        .join("reviews/proj/evren/glm/default/20261211144000");
    std::fs::create_dir_all(&dir).unwrap();
    let md = dir.join("20261211144000.md").to_string_lossy().into_owned();
    let stem = md.strip_suffix(".md").unwrap().to_string();
    std::fs::write(format!("{stem}.stdout"), "").unwrap();
    std::fs::write(format!("{stem}.stderr"), "").unwrap();
    let hist = json!({"version": 1, "runs": [], "pairs": {"proj|evren/m1": {
        "status": "running", "started_at": 1_797_000_000.5, "finished_at": null, "file": null, "error": null, "pid": PID,
        "io_file": format!("{stem}.io.jsonl"), "detached": true, "proc_start": "4242", "report": md,
        "agy_log_dir": "", "manual": true,
        "target": {"mode": "evren", "model": "glm", "slug": "m1", "effort": "", "lens": ""}}}});
    std::fs::write(l.steward().join("review_history.json"), hist.to_string()).unwrap();
    Fx {
        l,
        env,
        runner,
        md,
        proc_root,
    }
}

fn status_of(fx: &Fx) -> (String, String) {
    let h: Value =
        serde_json::from_str(&rd(&fx.l.steward().join("review_history.json")).unwrap()).unwrap();
    let r = &h["pairs"]["proj|evren/m1"];
    (
        s(&r["status"]).to_string(),
        r["error"].as_str().unwrap_or("").to_string(),
    )
}

fn cfg(minutes: f64) -> RunCfg {
    let mut c = RunCfg::default();
    c.budget.review_timeout_minutes = minutes;
    c
}

#[test]
fn timeout_never_signals_a_process_we_do_not_own() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    // grup lideri DEĞİL (pgrp != pid): canlı görünür ama sinyal yetkisi yok
    let fx = fixture_with_fake_proc(d.path(), 777);
    let rec = fx.runner.recover_on_start(Some(&cfg(0.0))).unwrap();
    assert_eq!(rec.adopted, vec!["proj|evren/m1"]);
    for h in rec.handles {
        h.join().unwrap();
    }
    assert!(
        fx.env.kills.lock().unwrap().is_empty(),
        "sahibi olmadığımız gruba sinyal gitti"
    );
    let (st, err) = status_of(&fx);
    assert_eq!(st, "error");
    assert_eq!(err, "timeout 0 dk");
    assert!(fx.runner.running_keys().is_empty() && fx.runner.slots().active_slots().is_empty());
}

#[test]
fn timeout_signals_only_the_owned_group_term_then_kill() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    let fx = fixture_with_fake_proc(d.path(), PID); // lider + başlangıç saati eşleşir
    let rec = fx.runner.recover_on_start(Some(&cfg(0.0))).unwrap();
    for h in rec.handles {
        h.join().unwrap();
    }
    let pid = PID as u32;
    assert_eq!(*fx.env.kills.lock().unwrap(), vec![(pid, 15), (pid, 9)]);
    assert_eq!(status_of(&fx).1, "timeout 0 dk");
    let _ = &fx.proc_root;
}

#[test]
fn adopted_run_finishes_when_the_process_exits_and_reads_the_rc_file() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    let fx = fixture_with_fake_proc(d.path(), PID);
    let rec = fx.runner.recover_on_start(Some(&cfg(45.0))).unwrap();
    assert_eq!(rec.partial, 0);
    assert!(
        fx.runner
            .running_keys()
            .contains(&"proj|evren/m1".to_string()),
        "iş kaydı sahiplenildi"
    );
    assert!(fx.runner.busy_keys().contains(&"proj|evren/m1".to_string()));
    // süreç "bitti": çıktı + rc, /proc kaydı zombi
    let stem = fx.md.strip_suffix(".md").unwrap().to_string();
    std::thread::sleep(Duration::from_millis(400));
    let ans = json!({"answer": "## R-1 | P2 | a.py:3 | Başlık\nGövde.\n"}).to_string();
    std::fs::write(format!("{stem}.stdout"), ans).unwrap();
    std::fs::write(format!("{stem}.rc"), "0").unwrap();
    put_proc(&fx.proc_root, PID, "ucli", "Z", PID, "4242");
    for h in rec.handles {
        h.join().unwrap();
    }
    assert_eq!(status_of(&fx).0, "done");
    assert!(fx.env.kills.lock().unwrap().is_empty());
    assert!(
        !Path::new(&format!("{stem}.stdout")).exists(),
        "akış dosyaları silinir"
    );
    let io = rd(&fx
        .l
        .steward()
        .join("reviews/proj/evren/glm/default/20261211144000/20261211144000.io.jsonl"))
    .unwrap();
    assert!(io.contains("sahiplenildi (servis yeniden başladı): proj evren/m1, pid 424242"));
    // elle başlatılmış koşu bayrağı korunur (iptal muafiyeti)
    let h = rd(&fx.l.steward().join("review_history.json")).unwrap();
    assert!(h.contains("\"manual\":true") || h.contains("\"manual\": true"));
}

#[test]
fn busy_pair_is_left_alone_and_cfg_none_marks_partial() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    let fx = fixture_with_fake_proc(d.path(), PID);
    fx.runner.insert_job_for_test("proj|evren/m1");
    let rec = fx.runner.recover_on_start(Some(&cfg(45.0))).unwrap();
    assert_eq!((rec.partial, rec.adopted.len()), (0, 0));
    assert_eq!(status_of(&fx).0, "running");
    let d2 = tempfile::tempdir().unwrap();
    let fx2 = fixture_with_fake_proc(d2.path(), PID);
    let rec = fx2.runner.recover_on_start(None).unwrap();
    assert_eq!(rec.partial, 1);
    assert_eq!(
        status_of(&fx2),
        (
            "partial".into(),
            "yeniden başlatma: koşu yarıda kaldı".into()
        )
    );
}

struct OneRemote;
impl RemoteRuns for OneRemote {
    fn open_remote(&self) -> Vec<String> {
        vec!["rvw_proj".into()]
    }
}

#[test]
fn open_runs_guard_reports_jobs_verify_sent_running_pairs_and_remote() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    let fx = fixture_with_fake_proc(d.path(), PID);
    let store = ReviewStore::new(
        Arc::new(StateDocs::isolated(
            StateDir::at(fx.l.state()),
            Some(Backend::Files),
            "",
        )),
        ReviewPaths::at(fx.l.steward()),
    );
    // diskte `running` çift var; bellek boş
    let o = open_runs(None, &store, &NoRemote);
    assert_eq!(o.running_pairs, vec!["proj|evren/m1"]);
    assert!(!o.is_empty() && o.total() == 1);
    assert_eq!(o.describe(), "running_pairs=[proj|evren/m1]");
    // bellek + findings + uzak
    fx.runner.insert_job_for_test("proj|evren/m1");
    std::fs::write(
        fx.l.steward().join("findings.json"),
        json!({"f1": {"state": "verify_sent"}, "f0": {"state": "verify_sent"}, "f2": {"state": "new"}}).to_string(),
    )
    .unwrap();
    let o = open_runs(Some(&fx.runner), &store, &OneRemote);
    assert_eq!(o.jobs, vec!["proj|evren/m1"]);
    assert_eq!(o.verify_sent, vec!["f0", "f1"]);
    assert_eq!(o.remote, vec!["rvw_proj"]);
    assert_eq!(o.total(), 5);
    // tertemiz kimlik: boş
    let d2 = tempfile::tempdir().unwrap();
    let l2 = Lay {
        d: d2.path().to_path_buf(),
    };
    std::fs::create_dir_all(l2.steward()).unwrap();
    let store2 = ReviewStore::new(
        Arc::new(StateDocs::isolated(
            StateDir::at(l2.state()),
            Some(Backend::Files),
            "",
        )),
        ReviewPaths::at(l2.steward()),
    );
    let o = open_runs(None, &store2, &NoRemote);
    assert!(o.is_empty() && o == OpenRuns::default());
    assert_eq!(o.describe(), "açık koşu yok");
    // bozuk geçmiş: GÜVENLİ SAYILMAZ
    std::fs::write(l2.steward().join("review_history.json"), "{bozuk").unwrap();
    let o = open_runs(None, &store2, &NoRemote);
    assert_eq!(o.unreadable, vec!["review_history.json"]);
    assert!(!o.is_empty());
}
