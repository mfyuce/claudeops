//! A2 gerçek uygulayıcı sınaması: `RealAgentOps::start` = `apply_start` (TEK oturum açma yolu) + `Instances` kaydı, ÖZEL tmux soketi
//! (gerçek `cops` soketine/oturumlarına DOKUNMAZ), sahte `Host` (spawn = özel soketin içinde `cat`; gerçek CLI/ağ/canlı dizin YOK),
//! sahte saat. Doğrulananlar: açılış sırası ve spawn bağımsız değişkenleri, kayıt kilidi spawn kilidinden AYRI (iç içe yok),
//! `<üst>_aj<N>` adı, instance `origin=agent`, görev tam adlı oturuma gider, açılış hatasında `start_failed` + unutma, üst
//! arayıcısız `start` reddi, geçersiz `cli_opts` spawn'a ulaşmaz, ajan token'ı hiçbir yanıt/defter/günlükte yok.
use cops_ep_agents::real_env::RealAgentsEnv;
use cops_ep_agents::real_ops::RealAgentOps;
use cops_ep_agents::{
    dispatch_post, resolve_caller, Caller, Credentials, Ctx, ParentSession, StartFail, StartOps,
};
use cops_ep_session::{Host, KillResult, Opened, Proc, SpawnErr};
use cops_providers::pyjson::Py;
use cops_providers::real::agents::{AgentRegistry, Sources};
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::help::HelpCache;
use cops_providers::real::probe::{CostGate, HomeProjects, RealDeps, RealProbe, SearchUrl};
use cops_providers::real::Env as ProcEnv;
use cops_providers::Paths;
use cops_state::instances::Instances;
use cops_state::{Backend, StateDir, StateDocs, TestEnv};
use cops_tmux::Tmux;
use std::cell::RefCell;
use std::collections::HashSet;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOW: f64 = 1000.0;

fn fixed_now() -> f64 {
    NOW
}

struct Sandbox {
    dir: tempfile::TempDir,
    socket: String,
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        Sandbox {
            dir: tempfile::tempdir().unwrap(),
            socket: format!("rsagstart-{tag}-{}", std::process::id()),
        }
    }
    fn tmux(&self) -> Tmux {
        Tmux::with_socket(self.socket.clone()).tmpdir(self.dir.path())
    }
    fn cli(&self, args: &[&str]) -> std::process::Output {
        Command::new("tmux")
            .arg("-L")
            .arg(&self.socket)
            .args(args)
            .env("TMUX_TMPDIR", self.dir.path())
            .output()
            .unwrap()
    }
    fn new_session(&self, name: &str, cmd: &str) {
        let o = self.cli(&["new-session", "-d", "-s", name, cmd]);
        assert!(o.status.success(), "{o:?}");
    }
    fn has(&self, name: &str) -> bool {
        self.cli(&["has-session", "-t", &format!("={name}")])
            .status
            .success()
    }
    fn pane_pid(&self, name: &str) -> u32 {
        let o = self.cli(&[
            "list-panes",
            "-t",
            &format!("={name}:"),
            "-F",
            "#{pane_pid}",
        ]);
        String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse()
            .unwrap_or(0)
    }
    fn capture(&self, name: &str) -> String {
        let o = self.cli(&["capture-pane", "-p", "-t", &format!("={name}:")]);
        String::from_utf8_lossy(&o.stdout).into_owned()
    }
    fn names(&self) -> Vec<String> {
        let o = self.cli(&["list-sessions", "-F", "#{session_name}"]);
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(String::from)
            .collect()
    }
    fn wait_for(&self, name: &str, what: impl Fn(&str) -> bool) -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(5) {
            if what(&self.capture(name)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.cli(&["kill-server"]); // yalnız KENDİ özel soketimiz
    }
}

struct World {
    env: TestEnv,
    sb: Sandbox,
    docs: StateDocs,
}

impl World {
    fn new(tag: &str) -> World {
        let env = TestEnv::new().unwrap();
        let state = env.dir().root().to_path_buf();
        std::fs::create_dir_all(env.root().join("home")).unwrap();
        std::fs::create_dir_all(env.root().join("work")).unwrap();
        std::fs::write(
            state.join("settings.json"),
            serde_json::json!({
                "ucli_services": [{"id": "anth", "env": "ANTH_KEY", "endpoint": "https://x.test/v1",
                    "wire": "anthropic-messages", "models": ["a2"]}],
                "byok": {"ucli": {"ANTH_KEY": "k"}},
            })
            .to_string(),
        )
        .unwrap();
        let docs = StateDocs::isolated(
            StateDir::at(state.to_str().unwrap()),
            Some(Backend::Files),
            "",
        );
        World {
            env,
            sb: Sandbox::new(tag),
            docs,
        }
    }
    fn state(&self) -> std::path::PathBuf {
        self.env.dir().root().to_path_buf()
    }
    fn work(&self) -> String {
        self.env.root().join("work").to_string_lossy().into_owned()
    }
    fn paths(&self) -> Paths {
        Paths {
            claudeops_dir: self.state().to_string_lossy().into_owned(),
            home: self.env.root().join("home").to_string_lossy().into_owned(),
            repo_dir: self.env.root().to_string_lossy().into_owned(),
        }
    }
    fn registry(&self) -> AgentRegistry {
        AgentRegistry::new(&self.paths()).with_sources(Sources {
            now: fixed_now,
            ..Sources::default()
        })
    }
    fn agents_env(&self) -> RealAgentsEnv {
        let paths = self.paths();
        let docs =
            StateDocs::isolated(StateDir::at(&paths.claudeops_dir), Some(Backend::Files), "");
        let deps = RealDeps {
            docs: Arc::new(StateDocStore::new(Arc::new(docs))),
            projects: Arc::new(HomeProjects::new(&paths.home)),
            cost: Arc::new(OpenGate),
            search: Arc::new(NoSearch),
            help: Arc::new(HelpCache::default()),
            panel_port: None,
        };
        let probe = RealProbe::new(paths.clone(), ProcEnv::fixed::<String, String>([]), deps)
            .with_cwd(self.env.root().to_string_lossy().into_owned());
        let (socket, dir) = (self.sb.socket.clone(), self.sb.dir.path().to_path_buf());
        let names = move || -> HashSet<String> {
            let o = Command::new("tmux")
                .arg("-L")
                .arg(&socket)
                .args(["list-sessions", "-F", "#{session_name}"])
                .env("TMUX_TMPDIR", &dir)
                .output()
                .unwrap();
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(String::from)
                .collect()
        };
        RealAgentsEnv::new(paths, Arc::new(probe), Box::new(names))
            .with_clock(fixed_now)
            .with_sources(Sources {
                now: fixed_now,
                ..Sources::default()
            })
    }
}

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

/// Sahte `Host`: `spawn` = özel soketin içinde `cat`; çağrılar günlüğe; `lock` anında kayıt kilidinin SERBEST olduğu denetlenir.
struct TestHost<'a> {
    w: &'a World,
    log: RefCell<Vec<String>>,
    spawn_args: RefCell<Vec<Vec<(String, String)>>>,
    spawn_fails: bool,
    nested_lock: RefCell<bool>,
}

impl<'a> TestHost<'a> {
    fn new(w: &'a World) -> TestHost<'a> {
        TestHost {
            w,
            log: RefCell::new(vec![]),
            spawn_args: RefCell::new(vec![]),
            spawn_fails: false,
            nested_lock: RefCell::new(false),
        }
    }
    fn note(&self, s: &str) {
        self.log.borrow_mut().push(s.to_string());
    }
}

impl Host for TestHost<'_> {
    fn lock(&self, _: f64) -> Result<(), String> {
        self.note("lock");
        // Kayıt kilidi (`ucli_agents.json.lock`) tutuluyor olsaydı bu yazma bloklanırdı: iç içe tutma = kilitlenme.
        let reg = self.w.registry();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = reg.update_child("yok_aj999", vec![]);
            let _ = tx.send(());
        });
        if rx.recv_timeout(Duration::from_secs(3)).is_err() {
            *self.nested_lock.borrow_mut() = true;
        }
        Ok(())
    }
    fn unlock(&self) {
        self.note("unlock");
    }
    fn scan(&self) -> Vec<Proc> {
        self.w
            .sb
            .names()
            .into_iter()
            .map(|n| Proc {
                pid: self.w.sb.pane_pid(&n),
                base: n.clone(),
                cwd: self.w.work(),
                cli: "ucli".into(),
                name: n,
                ..Default::default()
            })
            .collect()
    }
    fn spawn(&self, args: &[(String, String)]) -> Result<String, SpawnErr> {
        self.note("spawn");
        self.spawn_args.borrow_mut().push(args.to_vec());
        if self.spawn_fails {
            return Err(SpawnErr::Other("OSError: yok".into()));
        }
        let name = &args.iter().find(|(k, _)| k == "name").unwrap().1;
        self.w.sb.new_session(name, "cat");
        Ok("new".into())
    }
    fn trust(&self, _: &str, _: bool) -> String {
        "none".into()
    }
    fn wait_open(&self, _: &str) -> Opened {
        self.note("wait_open");
        Opened::Yes
    }
    fn kill(&self, _: u32, _: &str) -> KillResult {
        panic!("kill çağrılmamalı")
    }
    fn parent_closed(&self, _: &str) {}
    fn send_keys(&self, _: &str, _: &str) {
        panic!("send_keys çağrılmamalı")
    }
    fn release_quota(&self, _: &str) {
        self.note("release_quota");
    }
    fn mark_started(&self, name: &str, cli: &str, model: &str, mode: &str, effort: &str) {
        self.note(&format!(
            "mark_started {name} {cli} {model} {mode} {effort}"
        ));
    }
    fn forget_instance(&self, _: &str) {}
    fn commit_record(&self, _: &str) {}
    fn log(&self, _: &str) {}
    fn forget_roster_rows(&self, _: &str) {}
    fn sleep(&self, _: f64) {}
    fn registered(&self, name: &str) -> bool {
        Instances::new(&self.w.docs).get(name).is_some()
    }
}

fn parent_of(w: &World) -> impl Fn(&str) -> Option<ParentSession> + '_ {
    move |name: &str| {
        (name == "p").then(|| ParentSession {
            cli: "ucli".into(),
            permission_mode: Some("allow-edit".into()),
            cwd: w.work(),
            pid: None,
        })
    }
}

fn ops_for<'a>(w: &'a World, host: &'a TestHost<'a>) -> RealAgentOps<'a> {
    RealAgentOps::new(host, w.sb.tmux())
        .with_instances(&w.docs)
        .with_parent_lookup(parent_of(w))
        .with_settings(|| {
            cops_providers::settings::Settings::from_json(
                &serde_json::json!({
                    "ucli_services": [{"id": "anth", "env": "ANTH_KEY", "endpoint": "https://x.test/v1",
                        "wire": "anthropic-messages", "models": ["a2"]}],
                    "byok": {"ucli": {"ANTH_KEY": "k"}},
                })
                .to_string(),
            )
        })
        .with_display(":0")
}

fn body(task: &str) -> Py {
    Py::parse(
        &serde_json::json!({"model": "a2", "effort": "medium", "task": task, "mode": "read", "parent": "p"})
            .to_string(),
    )
    .unwrap()
}

fn start(w: &World, ops: &RealAgentOps<'_>, b: &Py) -> cops_ep_agents::Reply {
    let env = w.agents_env();
    dispatch_post(
        &Ctx { env: &env },
        ops,
        "/api/agents/start",
        b,
        Some(Caller::Human),
    )
}

#[test]
fn start_opens_exact_named_child_through_apply_start() {
    let w = World::new("ok");
    w.sb.new_session("p", "cat");
    let host = TestHost::new(&w);
    let ops = ops_for(&w, &host);
    let r = start(&w, &ops, &body("merhaba-ajan-gorevi"));
    assert_eq!(
        r.status,
        200,
        "{}",
        String::from_utf8_lossy(&r.body_bytes())
    );
    assert_eq!(r.body_bytes(), br#"{"ok": true, "name": "p_aj1"}"#);
    // TEK açılış yolu: kilit -> spawn -> bekleme -> kilit bırak -> mark_started (instance kaydı olduğu için)
    assert_eq!(
        *host.log.borrow(),
        vec![
            "lock",
            "spawn",
            "wait_open",
            "unlock",
            "mark_started p_aj1 ucli a2 read-only medium"
        ]
    );
    assert!(
        !*host.nested_lock.borrow(),
        "kayıt kilidi spawn kilidi alınırken TUTULMAMALI"
    );
    let args = host.spawn_args.borrow()[0].clone();
    let get = |k: &str| args.iter().find(|(x, _)| x == k).unwrap().1.clone();
    assert_eq!(get("name"), "p_aj1");
    assert_eq!(get("cwd"), w.work());
    assert_eq!(get("model"), "a2");
    assert_eq!(get("permission_mode"), "read-only");
    assert_eq!(get("effort"), "medium");
    assert_eq!(get("force_new"), "True");
    assert_eq!(get("hidden"), "True");
    assert_eq!(get("cli"), "ucli");
    assert_eq!(get("display"), ":0");
    // sözlük anahtar sırası doğrulayıcının `serde_json::Map`ine bağlı (alfabetik); içerik aynı
    let opts = get("cli_opts");
    assert!(
        opts.contains("'service': 'anth'") && opts.contains("'max_cost_usd': 2.0"),
        "{opts}"
    );
    // instance kaydı origin=agent
    let rec = Instances::new(&w.docs).get("p_aj1").unwrap();
    assert_eq!(rec.get("origin").and_then(|v| v.as_str()), Some("agent"));
    assert_eq!(rec.get("cli").and_then(|v| v.as_str()), Some("ucli"));
    assert_eq!(
        rec.get("cwd").and_then(|v| v.as_str()),
        Some(w.work().as_str())
    );
    // defter: running + parent_caps
    let ledger = std::fs::read_to_string(w.state().join("ucli_agents.json")).unwrap();
    assert!(ledger.contains("\"status\": \"running\"") && ledger.contains("\"parent_caps\""));
    // görev yalnız tam adlı çocuk oturuma gitti (üstüne DEĞİL)
    assert!(w
        .sb
        .wait_for("p_aj1", |c| c.contains("merhaba-ajan-gorevi")));
    assert!(!w.sb.capture("p").contains("merhaba-ajan-gorevi"));
}

#[test]
fn spawn_failure_discards_record_and_forgets_instance() {
    let w = World::new("fail");
    w.sb.new_session("p", "cat");
    let mut host = TestHost::new(&w);
    host.spawn_fails = true;
    let ops = ops_for(&w, &host);
    let r = start(&w, &ops, &body("x"));
    assert_eq!(r.status, 502);
    assert_eq!(r.body_bytes(), br#"{"ok": false, "error": "OSError: yok"}"#);
    assert!(!w.sb.has("p_aj1"));
    let ledger = std::fs::read_to_string(w.state().join("ucli_agents.json")).unwrap();
    assert!(
        ledger.contains("\"reason\": \"start_failed\"")
            && ledger.contains("\"status\": \"stopped\"")
    );
    let rec = Instances::new(&w.docs).get("p_aj1").unwrap();
    assert_eq!(rec.get("forgotten").and_then(|v| v.as_bool()), Some(true));
    assert!(!host
        .log
        .borrow()
        .iter()
        .any(|l| l.starts_with("mark_started")));
}

#[test]
fn start_without_parent_lookup_is_refused_and_opens_nothing() {
    let w = World::new("nolookup");
    w.sb.new_session("p", "cat");
    let host = TestHost::new(&w);
    let ops = RealAgentOps::new(&host, w.sb.tmux()).with_instances(&w.docs);
    let r = start(&w, &ops, &body("x"));
    assert_eq!(r.status, 409);
    assert!(host.log.borrow().is_empty() && host.spawn_args.borrow().is_empty());
    assert!(!w.state().join("ucli_agents.json").exists());
}

#[test]
fn invalid_cli_opts_never_reach_spawn() {
    let w = World::new("opts");
    let host = TestHost::new(&w);
    let ops = ops_for(&w, &host);
    let r = ops.start(
        "p_aj1",
        &w.work(),
        "a2",
        "read-only",
        "medium",
        &[("service".into(), Py::Str("yok-hizmet".into()))],
    );
    assert_eq!(
        r,
        Err(StartFail::Error("bilinmeyen hizmet: yok-hizmet".into()))
    );
    assert!(host.spawn_args.borrow().is_empty() && host.log.borrow().is_empty());
}

#[test]
fn already_running_name_is_refused_without_spawn() {
    let w = World::new("dup");
    w.sb.new_session("p_aj1", "cat");
    let host = TestHost::new(&w);
    let ops = ops_for(&w, &host);
    let r = ops.start(
        "p_aj1",
        &w.work(),
        "a2",
        "read-only",
        "medium",
        &[("service".into(), Py::Str("anth".into()))],
    );
    assert!(matches!(r, Err(StartFail::Error(m)) if m.starts_with("already_running")));
    assert!(host.spawn_args.borrow().is_empty());
}

#[test]
fn agent_token_never_appears_in_reply_ledger_or_logs() {
    let w = World::new("token");
    w.sb.new_session("p", "cat");
    let reg = w.registry();
    let path = reg.issue_token("p").unwrap();
    let token = std::fs::read_to_string(&path).unwrap().trim().to_string();
    assert!(token.len() >= 32);
    let auth = format!("Bearer {token}");
    let caller = resolve_caller(
        &Credentials {
            authorization: Some(&auth),
            ..Credentials::default()
        },
        &reg,
    )
    .unwrap();
    assert_eq!(caller, Caller::Agent("p".into()));
    let host = TestHost::new(&w);
    let diag: RefCell<Vec<String>> = RefCell::new(vec![]);
    let ops = ops_for(&w, &host).with_diag(|e, f| {
        diag.borrow_mut().push(format!("{e} {f:?}"));
    });
    let env = w.agents_env();
    let b = Py::parse(r#"{"model": "a2", "task": "gorev", "mode": "read"}"#).unwrap();
    let r = dispatch_post(
        &Ctx { env: &env },
        &ops,
        "/api/agents/start",
        &b,
        Some(caller),
    );
    assert_eq!(
        r.status,
        200,
        "{}",
        String::from_utf8_lossy(&r.body_bytes())
    );
    let ledger = std::fs::read_to_string(w.state().join("ucli_agents.json")).unwrap();
    let hay = format!(
        "{}\n{ledger}\n{:?}\n{:?}\n{:?}\n{}",
        String::from_utf8_lossy(&r.body_bytes()),
        host.log.borrow(),
        host.spawn_args.borrow(),
        diag.borrow(),
        w.sb.capture("p_aj1")
    );
    assert!(!hay.contains(&token), "token sızdı");
    assert!(!hay.contains(&path), "token dosya yolu sızdı");
    assert!(diag
        .borrow()
        .iter()
        .any(|d| d.starts_with("ucli_agent_started")));
}
