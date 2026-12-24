//! C6c dilim 6 kuru koşu: GERÇEK `RealOrchHost` (yerel yol) + `TmuxPane` + `PaneTurnIo`, özel tmux soketinde (O8, O9, O16 parçası).
//!
//! YALITIM (`cops-ep-v1/tests/dry_run.rs` ile aynı): soket `cops-test-<pid>` + geçici `TMUX_TMPDIR`, geçici HOME/durum
//! dizini, oturumlar `cat` (gerçek CLI YOK), kapanışta yalnız KENDİ soketimizin `kill-server`ı. Uzak host yolu bu testte YOK
//! (`OrchEnv::cached_hosts` boş; uzak bekleme `remote_wait_parity`de). Python kehaneti yok: karşılaştırılan, gerçek tmux ve
//! transkriptle gözlenen davranıştır (çağrı günlüğü eşitliği `runner_parity`de).

use cops_ep_orch::dispatch::Dispatch;
use cops_ep_orch::guards::open_runs;
use cops_ep_orch::host::{OrchEnv, RealOrchHost, RemoteRow};
use cops_ep_orch::runner::{run_thread, run_turn, Index, OrchHost, RunSpec};
use cops_ep_orch::start::{begin_run, Eligible, Participant, StartReq};
use cops_ep_orch::OrchState;
use cops_ep_v1::real_host::V1Env;
use cops_orch_store::OrchStore;
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::pane::TmuxPane;
use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
use cops_providers::real::Env as ProcEnv;
use cops_providers::settings::Settings;
use cops_providers::{LiveProbe, Paths};
use cops_state::{Backend, Json, StateDir, StateDocs};
use cops_tmux::Tmux;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

struct OpenGate;
impl CostGate for OpenGate {
    fn check_and_reserve(&self, _: &str) -> Result<(), cops_providers::cost::CostRefusal> {
        Ok(())
    }
    fn release(&self, _: &str) {}
}
struct NoSearch;
impl SearchUrl for NoSearch {
    fn search_url(&self, _: &str, _: bool) -> Option<String> {
        None
    }
}

struct Sandbox {
    root: PathBuf,
    socket: String,
}

impl Sandbox {
    fn tmux(&self, args: &[&str]) -> std::process::Output {
        Command::new("tmux")
            .arg("-L")
            .arg(&self.socket)
            .args(args)
            .env_remove("TMUX")
            .env("TMUX_TMPDIR", &self.root)
            .output()
            .unwrap()
    }
    fn start(&self, name: &str, cmd: &str) -> u32 {
        let o = self.tmux(&[
            "new-session",
            "-d",
            "-s",
            name,
            "-x",
            "100",
            "-y",
            "30",
            cmd,
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let o = self.tmux(&["list-panes", "-t", &format!("={name}"), "-F", "#{pane_pid}"]);
        String::from_utf8_lossy(&o.stdout).trim().parse().unwrap()
    }
    fn screen(&self, name: &str) -> String {
        let o = self.tmux(&["capture-pane", "-p", "-t", &format!("={name}:")]);
        String::from_utf8_lossy(&o.stdout).into_owned()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.tmux(&["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct V1<'a> {
    sb: &'a Sandbox,
    sessions: Vec<cops_procscan::Session>,
}

impl V1Env for V1<'_> {
    fn scan(&self) -> Result<Vec<cops_procscan::Session>, String> {
        Ok(self.sessions.clone())
    }
    fn registered(&self, _: &str) -> bool {
        true
    }
    fn tmux_backed(&self, pid: u32) -> bool {
        let o = self.sb.tmux(&["list-panes", "-a", "-F", "#{pane_pid}"]);
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .any(|l| l.trim().parse() == Ok(pid))
    }
    fn has_session(&self, name: &str) -> bool {
        self.sb
            .tmux(&["has-session", "-t", &format!("={name}")])
            .status
            .success()
    }
    fn open_dialog(&self, _: &cops_procscan::Session) -> String {
        String::new()
    }
}

#[derive(Default)]
struct Orch {
    notified: AtomicUsize,
    diags: std::sync::Mutex<Vec<String>>,
}

impl OrchEnv for Orch {
    fn wall(&self) -> f64 {
        1_700_000_000.0
    }
    fn cached_hosts(&self) -> Vec<(String, Option<Vec<RemoteRow>>)> {
        vec![]
    }
    fn proxy_get(&self, _: &str, _: &str, _: &[(&str, &str)]) -> (Json, u16) {
        panic!("uzak host yolu bu testte yok")
    }
    fn proxy_action(&self, _: &str, _: &str, _: Json) -> (Json, u16) {
        panic!("uzak host yolu bu testte yok")
    }
    fn notify(&self) {
        self.notified.fetch_add(1, Ordering::SeqCst);
    }
    fn diag(&self, event: &str, _: Vec<(&str, Json)>) {
        self.diags.lock().unwrap().push(event.to_string());
    }
}

struct Idx<'a>(&'a Index);
impl Eligible for Idx<'_> {
    fn lookup(&self, host: &str, name: &str) -> Option<(String, String)> {
        self.0
            .get(&(host.to_string(), name.to_string()))
            .map(|t| (t.cli.clone(), t.cwd.clone()))
    }
}

fn append(p: &Path, text: &str) {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(p)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn row(ty: &str, text: &str) -> String {
    serde_json::json!({"type": ty, "message": {"role": ty, "content": text}}).to_string() + "\n"
}

fn participant(name: &str) -> Participant {
    Participant {
        role: "worker".into(),
        host: "local".into(),
        name: name.into(),
        cli: "claude".into(),
    }
}

#[test]
fn orch_local_dry_run_on_private_tmux() {
    if Command::new("tmux").arg("-V").output().is_err() {
        eprintln!("tmux yok: atlandı");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::mem::forget(dir); // silme Sandbox::drop'ta
    let sb = Sandbox {
        socket: format!("cops-test-{}", std::process::id()),
        root: root.clone(),
    };
    let (home, work, state) = (root.join("home"), root.join("work"), root.join("state"));
    for d in [&home, &work, &state] {
        std::fs::create_dir_all(d).unwrap();
    }
    let paths = Paths {
        claudeops_dir: state.to_string_lossy().into_owned(),
        home: home.to_string_lossy().into_owned(),
        repo_dir: root.to_string_lossy().into_owned(),
    };
    let sdir = StateDir::at(&paths.claudeops_dir);
    let docs = Arc::new(StateDocs::isolated(sdir.clone(), Some(Backend::Files), ""));
    let deps = RealDeps {
        docs: Arc::new(StateDocStore::new(docs.clone())),
        projects: Arc::new(HomeProjects::new(&paths.home)),
        cost: Arc::new(OpenGate),
        search: Arc::new(NoSearch),
        help: Arc::new(HelpCache::default()),
        panel_port: None,
    };
    let probe = RealProbe::new(paths.clone(), ProcEnv::fixed::<String, String>([]), deps)
        .with_cwd(root.to_string_lossy().into_owned());
    let settings = Settings::default();
    let clock = || Clock {
        now: 1_700_000_000.0,
        zone: Zone::Local,
    };
    let pane = TmuxPane::new(Tmux::with_socket(sb.socket.clone()).tmpdir(&root));
    let workdir = work.to_string_lossy().into_owned();
    let pid = sb.start("ow", "cat");
    let mut s = cops_procscan::Session::default();
    (s.name, s.pid, s.cwd, s.cli, s.sid) = (
        "ow".into(),
        pid,
        workdir.clone(),
        "claude".into(),
        Some("sid1".into()),
    );
    let v1 = V1 {
        sb: &sb,
        sessions: vec![s],
    };
    let env = Orch::default();
    let host = RealOrchHost {
        env: &env,
        v1: &v1,
        pane: &pane,
        settings: &settings,
        paths: &paths,
        probe: &probe,
        clock: &clock,
    };
    let pdir = PathBuf::from(probe.claude_project_dir(&workdir));
    std::fs::create_dir_all(&pdir).unwrap();
    let jsonl = pdir.join("sid1.jsonl");
    std::fs::write(&jsonl, row("user", "old q") + &row("assistant", "old a")).unwrap();
    let index = host.eligible_index().unwrap();
    assert!(index.contains_key(&("local".to_string(), "ow".to_string())));
    let store = OrchStore {
        docs: &docs,
        dir: &sdir,
    };
    let state_o = OrchState::default();
    let p = participant("ow");

    // O8a: iptal gönderimden ÖNCE: mesaj pane'e GİTMEZ
    let cancel = AtomicBool::new(true);
    let r = run_turn(
        &host,
        &state_o,
        &p,
        1,
        "work",
        &index,
        &Dispatch::inline("never-typed-prompt"),
        5.0,
        &cancel,
        "",
        "run0",
    )
    .unwrap();
    assert_eq!(r.status, "cancelled");
    assert!(!sb.screen("ow").contains("never-typed-prompt"));
    assert!(!env
        .diags
        .lock()
        .unwrap()
        .contains(&"orch_turn_dispatch".to_string()));

    // O9: bekleme sırasında `result` itmesi: tur itilen metinle biter (zarf COPS-VERDICT/COPS-END)
    let cancel = AtomicBool::new(false);
    let r = std::thread::scope(|sc| {
        sc.spawn(|| {
            for _ in 0..60 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                if state_o.push_result("run1", "ow", "go", "pushed body", None) {
                    break;
                }
            }
        });
        run_turn(
            &host,
            &state_o,
            &p,
            2,
            "work",
            &index,
            &Dispatch::inline("push-prompt"),
            30.0,
            &cancel,
            "",
            "run1",
        )
    })
    .unwrap();
    assert_eq!(r.status, "ok", "{r:?}");
    assert!(
        r.text.contains("pushed body") && r.text.contains("COPS-VERDICT:"),
        "{}",
        r.text
    );
    assert!(
        sb.screen("ow").contains("push-prompt"),
        "mesaj pane'e yazılmalıydı"
    );

    // O8b: tur SIRASINDA iptal: mesaj gitti, sonuç cancelled
    let cancel = AtomicBool::new(false);
    let r = std::thread::scope(|sc| {
        sc.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            cancel.store(true, Ordering::SeqCst);
        });
        run_turn(
            &host,
            &state_o,
            &p,
            3,
            "work",
            &index,
            &Dispatch::inline("mid-prompt"),
            30.0,
            &cancel,
            "",
            "run2",
        )
    })
    .unwrap();
    assert_eq!(r.status, "cancelled", "{r:?}");
    assert!(sb.screen("ow").contains("mid-prompt"));

    // O16 parçası: tam koşu (tek işçi): transkript büyür, koşu biter, bildirimler gider, açık koşu KALMAZ
    let before = env.notified.load(Ordering::SeqCst);
    let req = StartReq {
        participants: vec![Json::parse(r#"{"role": "worker", "name": "ow"}"#).unwrap()],
        task: "do the thing".into(),
        verdict_hint: String::new(),
        worker_timeout: 60.0,
    };
    let new_id = || "20261215-000000-aaaa".to_string();
    let plan = begin_run(
        &state_o,
        &store,
        &Idx(&index),
        &req,
        &new_id,
        1_700_000_000.0,
    )
    .unwrap();
    assert_eq!(
        open_runs(&store),
        vec![plan.run_id.clone()],
        "kayıt `working` yazıldı"
    );
    let spec = RunSpec {
        run_id: &plan.run_id,
        workers: &plan.workers,
        controller: plan.controller.as_ref(),
        decider: plan.decider.as_ref(),
        task: &plan.task,
        verdict_hint: &plan.verdict_hint,
        worker_timeout: plan.worker_timeout,
        cancel: &plan.cancel,
    };
    std::thread::scope(|sc| {
        sc.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(2500));
            append(&jsonl, &row("user", "do the thing"));
            append(
                &jsonl,
                &row(
                    "assistant",
                    "worker-reply-text\nCOPS-VERDICT: yes\nCOPS-END",
                ),
            );
        });
        run_thread(&host, &state_o, &store, &spec);
    });
    assert!(open_runs(&store).is_empty(), "koşu bitti: açık koşu yok");
    let saved = store.load_run(&plan.run_id).unwrap();
    let text = saved.to_compact();
    assert!(text.contains("worker-reply-text"), "{text}");
    assert!(
        env.notified.load(Ordering::SeqCst) > before,
        "ilerleme bildirimi gitmeli"
    );
    assert!(
        state_o
            .reserve(&store, &|| "next".into(), 1_700_000_000.0)
            .is_ok(),
        "etkin koşu serbest"
    );
}
