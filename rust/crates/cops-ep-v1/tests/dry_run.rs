//! C6c dilim 5 kuru koşu: GERÇEK `RealV1Host` + `TmuxPane` + `PaneTurnIo` (V2, V3, V4 ve olumlu tur; `docs/rs-ep-c6c-rest.md` §B.6).
//!
//! YALITIM: özel tmux soketi `cops-test-<pid>` (`TMUX_TMPDIR` geçici), canlı `-L cops` filosuna ulaşılamaz; HOME geçici;
//! oturumlar `cat`/`bash` çalıştırır (gerçek CLI YOK); kapanışta yalnız KENDİ soketimizin `kill-server`ı. `pkill` YOK.
//! Kapsam DIŞI: V10 (`sid` yok + canlı sid keşfi: `sessions/<pid>.json` taklidi gerekir), V11'in host düzeyi (iki süreç
//! serileşmesi `real_host::tests::cross_process_lock_serialises_same_name_only` birim testinde).

use cops_ep_v1::chat::{chat_completion, Out};
use cops_ep_v1::real_host::{NameLocks, RealV1Host, V1Env};
use cops_providers::bg_work::{Clock, Zone};
use cops_providers::pyjson::Py;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::pane::TmuxPane;
use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
use cops_providers::real::Env as ProcEnv;
use cops_providers::settings::Settings;
use cops_providers::{Live, Paths};
use cops_state::{Backend, StateDir, StateDocs};
use cops_tmux::Tmux;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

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

struct Env1<'a> {
    sb: &'a Sandbox,
    sessions: Vec<cops_procscan::Session>,
}

impl V1Env for Env1<'_> {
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

fn sess(name: &str, pid: u32, cwd: &str, cli: &str, sid: Option<&str>) -> cops_procscan::Session {
    cops_procscan::Session {
        name: name.into(),
        pid,
        cwd: cwd.into(),
        cli: cli.into(),
        sid: sid.map(String::from),
        ..Default::default()
    }
}

fn body(model: &str, text: &str) -> Py {
    Py::parse(
        &serde_json::json!({"model": model, "messages": [{"role": "user", "content": text}]})
            .to_string(),
    )
    .unwrap()
}

fn status_and_text(out: &Out) -> (u16, String) {
    match out {
        Out::Json(r) => (r.status, String::from_utf8(r.body_bytes()).unwrap()),
        Out::Stream(_) => panic!("akış beklenmiyordu"),
    }
}

#[test]
fn v1_dry_run_on_private_tmux() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let sb = Sandbox {
        socket: format!("cops-test-{}", std::process::id()),
        root: root.clone(),
    };
    if Command::new("tmux").arg("-V").output().is_err() {
        eprintln!("tmux yok: atlandı");
        return;
    }
    std::mem::forget(dir); // silme Sandbox::drop'ta
    let home = root.join("home");
    let work = root.join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let state = root.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let paths = Paths {
        claudeops_dir: state.to_string_lossy().into_owned(),
        home: home.to_string_lossy().into_owned(),
        repo_dir: root.to_string_lossy().into_owned(),
    };
    let docs = Arc::new(StateDocs::isolated(
        StateDir::at(&paths.claudeops_dir),
        Some(Backend::Files),
        "",
    ));
    let deps = RealDeps {
        docs: Arc::new(StateDocStore::new(docs)),
        projects: Arc::new(HomeProjects::new(&paths.home)),
        cost: Arc::new(OpenGate),
        search: Arc::new(NoSearch),
        help: Arc::new(HelpCache::default()),
        panel_port: None,
    };
    let probe = RealProbe::new(paths.clone(), ProcEnv::fixed::<String, String>([]), deps)
        .with_cwd(root.to_string_lossy().into_owned());
    let settings = Settings::default();
    let live = Live {
        settings: &settings,
        paths: &paths,
        probe: &probe,
        clock: Clock {
            now: 1_700_000_000.0,
            zone: Zone::Local,
        },
    };
    let pane = TmuxPane::new(Tmux::with_socket(sb.socket.clone()).tmpdir(&root));
    let workdir = work.to_string_lossy().into_owned();

    let cat = sb.start("vcl", "cat");
    let sh = sb.start("vsh", "bash --norc");
    let uc = sb.start("vuc", "cat");
    let ns = sb.start("vns", "cat");
    let sessions = vec![
        sess("vcl", cat, &workdir, "claude", Some("sid1")),
        sess("vsh", sh, &workdir, "shell", None),
        sess("vuc", uc, &workdir, "ucli", None),
        sess("vns", ns, &workdir, "claude", None),
        sess("vghost", 999_999, &workdir, "claude", Some("sid2")),
    ];
    let env = Env1 { sb: &sb, sessions };
    let locks = NameLocks::default();
    let lock_dir = state.join("v1_locks").to_string_lossy().into_owned();
    let counter = Mutex::new(0u32);
    let new_id = || {
        let mut c = counter.lock().unwrap();
        *c += 1;
        format!("chatcmpl-{c:024}")
    };
    let now = || 1_700_000_001;
    let host = RealV1Host {
        env: &env,
        pane: &pane,
        live: &live,
        locks: &locks,
        lock_dir: Some(&lock_dir),
        send_deadline: std::time::Instant::now() + cops_ep_v1::real_host::LOCK_WAIT,
        new_id: &new_id,
        now: &now,
    };

    // V2: oturum yok / tmux'lu değil
    let (s, t) = status_and_text(&chat_completion(&host, &body("nope", "hi")));
    assert_eq!(s, 404, "{t}");
    let (s, t) = status_and_text(&chat_completion(&host, &body("vghost", "hi")));
    assert_eq!(s, 404, "{t}");

    // V3: düz kabuk: 404, pane'e hiçbir şey yazılmaz
    let (s, t) = status_and_text(&chat_completion(&host, &body("vsh", "typed-in-shell")));
    assert_eq!(s, 404, "{t}");
    assert!(t.contains("plain shell"), "{t}");
    assert!(!sb.screen("vsh").contains("typed-in-shell"));

    // süresi dolmuş istek: 429, mesaj pane'e GİTMEZ (istemci cevabı artık beklemiyor olabilir)
    let late = RealV1Host {
        send_deadline: std::time::Instant::now(),
        ..host
    };
    std::thread::sleep(std::time::Duration::from_millis(5));
    let (s, t) = status_and_text(&chat_completion(&late, &body("vcl", "typed-too-late")));
    assert_eq!(s, 429, "{t}");
    assert!(!sb.screen("vcl").contains("typed-too-late"));

    // V4: transkript okunamaz (ucli, sid yok): 404, mesaj GÖNDERİLMEZ
    let (s, t) = status_and_text(&chat_completion(&host, &body("vuc", "typed-in-ucli")));
    assert_eq!(s, 404, "{t}");
    assert!(!sb.screen("vuc").contains("typed-in-ucli"), "{t}");

    // olumlu tur: claude transkripti sonradan büyür; yanıt dönüş anı = değişim + meşgul deseni yok
    let pdir = PathBuf::from(live.probe.claude_project_dir(&workdir));
    std::fs::create_dir_all(&pdir).unwrap();
    let jsonl = pdir.join("sid1.jsonl");
    let row = |ty: &str, text: &str| {
        serde_json::json!({"type": ty, "message": {"role": ty, "content": text}}).to_string() + "\n"
    };
    std::fs::write(&jsonl, row("user", "old q") + &row("assistant", "old a")).unwrap();
    let writer = {
        let jsonl: PathBuf = jsonl.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1800));
            append(&jsonl, &row("user", "ping-v1"));
            append(&jsonl, &row("assistant", "pong-v1"));
        })
    };
    let (s, t) = status_and_text(&chat_completion(&host, &body("vcl", "ping-v1")));
    writer.join().unwrap();
    assert_eq!(s, 200, "{t}");
    assert!(t.contains("pong-v1"), "{t}");
    assert!(
        sb.screen("vcl").contains("ping-v1"),
        "mesaj pane'e yazılmalıydı"
    );
    // kilide ulaşan iki oturum (vuc, vcl) için birer 0600 kilit dosyası; düz kabuk (vsh) kilide hiç ulaşmaz
    use std::os::unix::fs::PermissionsExt;
    let files: Vec<_> = std::fs::read_dir(&lock_dir)
        .unwrap()
        .map(|e| e.unwrap())
        .collect();
    assert_eq!(files.len(), 2);
    assert!(files
        .iter()
        .all(|f| f.metadata().unwrap().permissions().mode() & 0o777 == 0o600));

    // kimliği bilinmeyen claude (canlı keşif yok: cwd'nin en yenisi okunur) + aynı soruya aynı cevap: yalnız `uuid` değişir
    let answer = |uuid: &str| {
        serde_json::json!({"type": "assistant", "uuid": uuid, "message": {"role": "assistant", "content": "same-a"}})
            .to_string()
            + "\n"
    };
    append(&jsonl, &(row("user", "same-q") + &answer("A1")));
    let writer = {
        let (jsonl, rows) = (jsonl.clone(), row("user", "same-q") + &answer("A2"));
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1800));
            append(&jsonl, &rows);
        })
    };
    let (s, t) = status_and_text(&chat_completion(&host, &body("vns", "same-q")));
    writer.join().unwrap();
    assert_eq!(s, 200, "{t}");
    assert!(t.contains("same-a"), "{t}");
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
