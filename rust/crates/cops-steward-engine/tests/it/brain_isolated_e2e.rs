//! G8e canlıdan önce: `RealBrainPorts` ile `brain_start -> MCP doğrulama -> brain_stop` GERÇEK tmux + GERÇEK süreç taramasıyla,
//! tümüyle yalıtılmış ortamda. Canlıya dokunulmaz:
//! - tmux: YALNIZ bu testin rastgele adlı soketi + geçici `TMUX_TMPDIR` (`-L cops` soketi ve kullanıcının sunucusu hiç açılmaz);
//! - durum: geçici `HOME` ve `CLAUDEOPS_DIR` (`~/.claude`, `~/.claude/claudeops` okunmaz/yazılmaz), `guard.lock` geçici;
//! - kimlik/token YOK: oturumda koşan `claude` SAHTE bir betiktir (geçici `PATH`in başında); model çağrısı, ağ, kimlik kopyası yok;
//! - gnome-terminal çalıştırılmaz (`Terminal::available() == false`: `spawn_session` doğrudan penceresiz tmux açar);
//! - durdurma YALNIZ `kill.py` yolunun Rust karşılığı (`cops_ep_session::kill::kill_session_and_parent` + `LibcOs`): tam çözülmüş
//!   pid, SIGTERM/grace/SIGKILL, tmux `kill-session -t =ad`; `pkill`/süreç ağacı yok.
//!
//! SINIR (bilerek sahte): (1) `claude` ikilisi; "ekran hazır" ve "MCP bağlandı" nabzı (`brain_mcp.json` `connected_at`) betik tarafından
//! yazılır, gerçek `py/cops mcp-steward` süreci/panel bu denemede YOK (o hat `mcp_steward_cmd` parite testlerinde); (2) `_act("stop")`
//! sarmalayıcısı (kayıt/günlük) copsd'nin işidir: burada `StopFn` yalnız süreci tam adla çözüp kill yolunu çağırır.
use cops_ep_session::kill::{kill_session_and_parent, LibcOs};
use cops_ep_session::real_env::RealEnv;
use cops_procscan::{find_sessions, Config, CpuMode};
use cops_providers::hooks::Hooks as SpawnHooks;
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::launch::SystemClock;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_providers::real::scan::{scan_config, ProcScan};
use cops_providers::real::tmux::CopsTmux;
use cops_providers::real::Env;
use cops_providers::spawn_exec::{LaunchError, Launcher, SpawnDeps, Terminal};
use cops_providers::{Live, ModelCatalog, Paths, Providers, Settings};
use cops_state::instances::Instances;
use cops_state::{StateDir, StateDocs};
use cops_steward_engine::brainlife::{brain_start, brain_stop, BrainCfg};
use cops_steward_engine::mcpsteward::BrainSpec;
use cops_steward_engine::realports_brain::{BrainEnv, BrainHooks, RealBrainPorts};
use cops_tmux::Tmux;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use tempfile::TempDir;

fn repo() -> String {
    std::fs::canonicalize(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."))
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// gnome-terminal YOK: `spawn_session` penceresiz tmux'a düşer, hiçbir pencere ya da `wmctrl` çağrısı olmaz.
struct NoTerminal;
impl Terminal for NoTerminal {
    fn available(&self) -> bool {
        false
    }
    fn path_exists(&self, _: &str) -> bool {
        false
    }
    fn launch(&self, _: &[String], _: &[(String, String)]) -> Result<bool, LaunchError> {
        Ok(false)
    }
    fn window_list(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
}

struct Sandbox {
    dir: TempDir,
    socket: String,
}

impl Sandbox {
    fn new() -> Sandbox {
        let dir = tempfile::tempdir().unwrap();
        for d in ["home", "state", "bin", "tmux", "ws"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        let socket = format!("brainiso{}-{}", std::process::id(), nanos());
        Sandbox { dir, socket }
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    fn tmux(&self) -> Tmux {
        Tmux::with_socket(self.socket.clone()).tmpdir(self.p("tmux"))
    }
    fn env(&self) -> Env {
        let path = format!("{}:/usr/bin:/bin", self.p("bin").display());
        Env::fixed([
            ("PATH", path.as_str()),
            ("HOME", self.p("home").to_str().unwrap()),
            ("CLAUDEOPS_DIR", self.p("state").to_str().unwrap()),
            ("SHELL", "/bin/sh"),
            ("TERM", "xterm-256color"),
            ("LANG", "C.UTF-8"),
        ])
    }

    /// Sahte `claude`: `--remote-control <ad>` argv'de görünür (tarama adı oradan çıkarır), `argv[0]` = `claude`.
    /// `hb_from`: bu sayıdaki açılıştan itibaren MCP nabzı yazar (1 = hep, 99 = hiç).
    fn write_fake_claude(&self, hb_from: u32) {
        let st = self.p("fake");
        std::fs::create_dir_all(&st).unwrap();
        let hb = self.p("state/brain_mcp.json");
        let script = format!(
            r##"#!/bin/bash
# SAHTE claude: model/ağ/kimlik yok.
if [ "$1" = "--help" ] || [ "$1" = "-h" ]; then
  echo "Usage: claude [options]"; echo "  --remote-control <name>"; echo "  --mcp-config <configs...>"; echo "  --permission-mode <mode>"; echo "  --effort <level>"; echo "  --model <model>"; exit 0
fi
if [ "$1" = "--version" ]; then echo "0.0.0 (fake)"; exit 0; fi
n=$(cat "{st}/count" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "{st}/count"
echo "$@" > "{st}/argv.$n"
if [ "$n" -ge {hb_from} ]; then
  t=$(date +%s.%N)
  printf '{{"connected_at": %s, "call_at": %s}}' "$t" "$t" > "{hb}"
fi
exec -a claude bash -c 'trap "exit 0" TERM HUP; echo "fake claude ready"; echo; echo "❯ "; while :; do sleep 0.5; done' claude "$@"
"##,
            st = st.display(),
            hb = hb.display(),
            hb_from = hb_from
        );
        let f = self.p("bin/claude");
        std::fs::write(&f, script).unwrap();
        Command::new("chmod").arg("755").arg(&f).status().unwrap();
    }

    fn launches(&self) -> usize {
        std::fs::read_to_string(self.p("fake/count"))
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // yalnız KENDİ soketimiz
        let _ = Command::new("tmux")
            .args(["-L", &self.socket, "kill-server"])
            .env("TMUX_TMPDIR", self.p("tmux"))
            .env_remove("TMUX")
            .output();
    }
}

fn nanos() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
}

type Events = Rc<RefCell<Vec<(String, Value)>>>;

struct Run {
    started: Value,
    stopped: Value,
    events: Vec<(String, Value)>,
    notes: Vec<String>,
    sleeps: Vec<f64>,
    running_after_start: bool,
    running_after_stop: bool,
    tmux_after_stop: Vec<String>,
    instance: Option<Value>,
    name: String,
}

/// `brain_start` + `brain_stop`i gerçek `RealBrainPorts` ile koşturur.
fn run(sb: &Sandbox, mcp_wait: i64, name: &str) -> Run {
    let env = sb.env();
    let paths = Paths {
        claudeops_dir: sb.p("state").to_string_lossy().into_owned(),
        home: sb.p("home").to_string_lossy().into_owned(),
        repo_dir: repo(),
    };
    let docs = StateDocs::new(StateDir::at(sb.p("state")));
    let mut parts = RuntimeParts::new(
        paths.clone(),
        env.clone(),
        "python3",
        Arc::new(StateDocStore::new(Arc::new(StateDocs::new(StateDir::at(
            sb.p("state"),
        ))))),
    );
    parts.cost_settings = None;
    let rt = SpawnRuntime::build(parts);
    let settings = Settings::from_json("{}");
    let probe = rt.probe();
    let catalog = ModelCatalog::default();
    let providers = Providers {
        settings: &settings,
        catalog: &catalog,
        paths: &paths,
        probe: &probe,
    };
    let live = Live {
        settings: &settings,
        paths: &paths,
        probe: &probe,
        clock: rt.clock(),
    };
    let agy = rt.agy_sids();
    let scan_cfg = scan_config(&paths);
    let scan = ProcScan::new(scan_cfg.clone(), &agy, &rt.diag);
    let hooks = SpawnHooks {
        repo_dir: paths.repo_dir.clone(),
        ..SpawnHooks::default()
    };
    let deps = SpawnDeps {
        providers: &providers,
        resume: &live,
        scan: &scan,
        hooks: &hooks,
        cost: &*rt.ledger,
    };
    let tmux = sb.tmux();
    let cops_tmux = Arc::new(CopsTmux::new(tmux.clone(), &paths.repo_dir, env.clone()));
    let launcher = Launcher {
        tmux: cops_tmux,
        terminal: Arc::new(NoTerminal),
        clock: Arc::new(SystemClock),
        diag: Arc::new(rt.diag.clone()),
        parent_env: env.vars(),
    };
    let proc_cfg: Config = Config::for_dirs(&sb.p("home"), &sb.p("state"));

    let events: Events = Rc::default();
    let notes: Rc<RefCell<Vec<String>>> = Rc::default();
    let sleeps: Rc<RefCell<Vec<f64>>> = Rc::default();
    let ev = events.clone();
    let nt = notes.clone();
    let sl = sleeps.clone();
    let sl2 = sleeps.clone();

    let ws = sb.p("ws");
    let ws2 = ws.clone();
    let kill_cfg = proc_cfg.clone();
    let kill_tmux = tmux.clone();
    let stop_name = name.to_string();
    let stop: Box<dyn FnMut(&str) -> Value> = Box::new(move |n| {
        assert_eq!(n, stop_name, "durdurma tam adla çağrılmalı");
        // kill.py yolu: pid TAM adla çözülür (çoğul/ön ek eşleşmesi yok), sonra kill_session_and_parent
        let rows: Vec<_> = find_sessions(&kill_cfg, CpuMode::Skip)
            .sessions
            .into_iter()
            .filter(|s| s.name == n)
            .collect();
        if rows.len() != 1 {
            return json!({"ok": false, "error": format!("{} eşleşme", rows.len())});
        }
        let env = RealEnv::new(kill_tmux.clone(), Some(kill_cfg.clone()));
        let r = kill_session_and_parent(&LibcOs, &env, rows[0].pid, 10.0, n);
        json!({"ok": true, "name": n, "result": format!("{r:?}")})
    });
    let brain_env = BrainEnv {
        sid: "default".into(),
        brain_name: name.to_string(),
        cfg_topic: String::new(),
        claudeops_dir: sb.p("state"),
        workspace: ws.clone(),
        mcp_file: sb.p("state/brain_mcp.json"),
        mcp_root: sb.p("state"),
        mcp_check: true,
        mcp_wait_seconds: mcp_wait,
        spec: BrainSpec {
            name: "cops-steward".into(),
            command: "/bin/true".into(),
            args: vec!["mcp-steward".into()],
            allowed_tools: vec!["steward_status".into()],
        },
        guard_path: Some(sb.p("guard.lock")),
        scan_cfg: proc_cfg.clone(),
        tmux: tmux.clone(),
        docs: &docs,
    };
    let bh = BrainHooks {
        ensure_workspace: Box::new(move || {
            std::fs::create_dir_all(&ws2).map_err(|e| e.to_string())
        }),
        ucli_opts: Box::new(|m, _| (Default::default(), m.to_string(), String::new())),
        log_event: Box::new(move |e, f| {
            let mut o = serde_json::Map::new();
            for (k, v) in f {
                o.insert(k.into(), v);
            }
            ev.borrow_mut().push((e.to_string(), Value::Object(o)));
        }),
        close_counts: Box::new(|| (0, vec![])),
    };
    let notifier: Box<dyn FnMut(&str)> = Box::new(move |t| nt.borrow_mut().push(t.to_string()));
    let mut ports = RealBrainPorts {
        env: brain_env,
        providers: &providers,
        deps: &deps,
        launcher: &launcher,
        hooks: bh,
        stop,
        notifier: Some(notifier),
        sleeper: Box::new(move |s| {
            sl.borrow_mut().push(s);
            std::thread::sleep(std::time::Duration::from_secs_f64(s));
        }),
    };
    let _ = &sl2;
    let cfg = BrainCfg {
        sid: "default".into(),
        role: String::new(),
        enabled: true,
        brain_name: name.to_string(),
        brain_cli: "claude".into(),
        brain_model: "sonnet".into(),
        brain_effort: "low".into(),
        brain_permission: String::new(),
    };
    let started = brain_start(&cfg, &mut ports, true, false).expect("brain_start Err");
    let running_after_start =
        cops_procscan::find_by_name(&proc_cfg, name, CpuMode::Skip).len() == 1;
    let stopped = brain_stop(&cfg, &mut ports);
    let running_after_stop =
        !cops_procscan::find_by_name(&proc_cfg, name, CpuMode::Skip).is_empty();
    let tmux_after_stop = tmux
        .list_sessions()
        .map(|v| v.into_iter().map(|s| s.name).collect())
        .unwrap_or_default();
    let instance = Instances::new(&docs)
        .get(name)
        .map(|j| serde_json::from_str(&j.to_compact()).unwrap_or(Value::Null));
    drop(ports);
    let _ = Path::new("");
    let (events, notes, sleeps) = (
        events.borrow().clone(),
        notes.borrow().clone(),
        sleeps.borrow().clone(),
    );
    Run {
        started,
        stopped,
        events,
        notes,
        sleeps,
        running_after_start,
        running_after_stop,
        tmux_after_stop,
        instance,
        name: name.to_string(),
    }
}

fn event_names(r: &Run) -> Vec<&str> {
    r.events.iter().map(|(n, _)| n.as_str()).collect()
}

/// Mutlu yol: spawn (gerçek tmux) -> hazır -> MCP nabzı görüldü -> durdur (kill yolu); tmux/süreç kalmaz.
#[test]
fn isolated_brain_start_verify_mcp_stop() {
    let sb = Sandbox::new();
    sb.write_fake_claude(1);
    let r = run(&sb, 20, "brainiso_ok");
    assert_eq!(r.started["ok"], true, "{:?}", r.started);
    assert_eq!(r.started["started"], true);
    assert_eq!(r.started["name"], r.name);
    assert_eq!(
        r.started["ready"], true,
        "ekran hazır sayılmadı: {:?}",
        r.events
    );
    assert!(r.running_after_start, "tarama oturumu görmedi");
    assert_eq!(sb.launches(), 1, "tek açılış beklenirdi");
    assert_eq!(
        event_names(&r),
        ["brain_start", "brain_stop"],
        "{:?}",
        r.events
    );
    assert!(
        r.notes.is_empty(),
        "MCP bağlandıysa bildirim yok: {:?}",
        r.notes
    );
    assert_eq!(r.stopped["ok"], true, "{:?}", r.stopped);
    assert!(!r.running_after_stop, "durdurma sonrası süreç kaldı");
    assert!(
        r.tmux_after_stop.is_empty(),
        "tmux oturumu kaldı: {:?}",
        r.tmux_after_stop
    );
    // spawn tanı günlüğü: yalıtılmış durum dizininde, hata/reddetme olayı yok (gerçek tmux yolu penceresiz açıldı)
    let diag = std::fs::read_to_string(sb.p("state/diag.log")).unwrap_or_default();
    for bad in [
        "spawn_launch_failed",
        "spawn_bad_name",
        "spawn_env_file_refused",
        "spawn_fallback_used",
        "spawn_hidden_no_tmux",
    ] {
        assert!(!diag.contains(bad), "{bad} görüldü:\n{diag}");
    }
    assert!(
        diag.contains("spawn_no_gnome_terminal"),
        "penceresiz yol izi yok:\n{diag}"
    );
    let inst = r.instance.expect("steward oturum kaydı yazılmadı");
    assert_eq!(inst["origin"], "steward", "{inst:?}");
    // argv: ad, model, effort, MCP yapılandırması gerçekten verildi
    let argv = std::fs::read_to_string(sb.p("fake/argv.1")).unwrap();
    assert!(argv.contains("--remote-control brainiso_ok"), "{argv}");
    assert!(argv.contains("--model"), "{argv}");
    assert!(argv.contains("--mcp-config"), "{argv}");
}

/// MCP nabzı hiç gelmezse: bir kez yeniden açılır (stop = kill yolu + 3 sn + yeni start), sonra "hâlâ bağlanmadı" bildirimi.
#[test]
fn isolated_mcp_missing_retries_once_then_notifies() {
    let sb = Sandbox::new();
    sb.write_fake_claude(99);
    let r = run(&sb, 2, "brainiso_nomcp");
    assert_eq!(r.started["ok"], true, "{:?}", r.started);
    assert_eq!(r.started["mcp_retried"], true, "{:?}", r.started);
    assert_eq!(sb.launches(), 2, "tam bir yeniden açılış beklenirdi");
    let names = event_names(&r);
    assert_eq!(
        names,
        [
            "brain_start",
            "brain_mcp_missing",
            "brain_stop",
            "brain_start",
            "brain_mcp_missing",
            "brain_stop"
        ],
        "{:?}",
        r.events
    );
    assert_eq!(r.notes.len(), 2, "{:?}", r.notes);
    assert!(
        r.notes[0].contains("bir kez yeniden açılıyor"),
        "{:?}",
        r.notes
    );
    assert!(r.notes[1].contains("hâlâ bağlanmadı"), "{:?}", r.notes);
    assert!(
        r.sleeps.contains(&3.0),
        "yeniden açmadan önce 3 sn: {:?}",
        r.sleeps
    );
    assert!(!r.running_after_stop && r.tmux_after_stop.is_empty());
}

/// Yeniden açılışta nabız gelirse toparlanır (ikinci açılış nabzı yazar).
#[test]
fn isolated_mcp_recovers_on_retry() {
    let sb = Sandbox::new();
    sb.write_fake_claude(2);
    let r = run(&sb, 2, "brainiso_retry");
    assert_eq!(r.started["ok"], true, "{:?}", r.started);
    assert_eq!(r.started["mcp_retried"], true, "{:?}", r.started);
    assert_eq!(sb.launches(), 2);
    assert_eq!(r.notes.len(), 1, "{:?}", r.notes);
    assert!(!r.running_after_stop && r.tmux_after_stop.is_empty());
}
