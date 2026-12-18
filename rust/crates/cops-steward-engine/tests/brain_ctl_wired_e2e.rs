//! G8e bağı (`realports_brainctl`): `BrainControl` motora bağlı, GERÇEK tmux + GERÇEK tarama, tümüyle yalıtılmış ortam
//! (`brain_isolated_e2e` ile aynı kalıp: özel tmux soketi + geçici `TMUX_TMPDIR`, geçici HOME/durum dizini, SAHTE `claude` betiği,
//! penceresiz tmux; canlı filoya/değnekçiye/gerçek `claude`a dokunulmaz). Sınanan: kimlik kilidi sırası, durdurmanın yalnız kill
//! yolundan geçmesi, `SetPorts::brain_control`/`CtlPorts::brain_start` gövdelerinin `BrainControl`e gitmesi.
use cops_ep_steward::ctlports::{CtlPorts, JobSubmit};
use cops_ep_steward::setports::SetPorts;
use cops_procscan::{Config, CpuMode};
use cops_providers::real::docs::StateDocStore;
use cops_providers::real::runtime::{RuntimeParts, SpawnRuntime};
use cops_providers::real::Env;
use cops_providers::spawn_exec::{LaunchError, Terminal};
use cops_providers::Paths;
use cops_state::{Json, StateDir, StateDocs};
use cops_steward_engine::brainlife::BrainCfg;
use cops_steward_engine::mcpsteward::BrainSpec;
use cops_steward_engine::realports_brain::{BrainHooks, BrainLocks};
use cops_steward_engine::realports_brainctl::{
    brain_control_of, kill_path_stop, BrainCtlPorts, BrainEnvOwned, BrainSetPorts, BrainWorld,
};
use cops_steward_engine::realports_brainwire::{
    shared_brain_control, wrap_ctl_ports, wrap_set_ports, BrainWireIn,
};
use cops_tmux::Tmux;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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

/// Soket adı sandbox'a özgüdür: paralel testlerin beyin adları (ve süreç taraması) çakışmaz.
fn brain_name(tag: &str, sid: &str) -> String {
    // geçerli ad: harf/rakam/_ (556fa0ce geçersizi reddeder)
    format!("brainctl_{sid}_{tag}").replace('-', "_")
}

struct Probe {
    tag: String,
    locks: Arc<BrainLocks>,
    stops: Arc<Mutex<Vec<String>>>,
    events: Arc<Mutex<Vec<String>>>,
    cfg: Config,
    tmux: Tmux,
}

fn world(sb: &Sandbox) -> (BrainWorld, Probe) {
    let env = sb.env();
    let paths = Paths {
        claudeops_dir: sb.p("state").to_string_lossy().into_owned(),
        home: sb.p("home").to_string_lossy().into_owned(),
        repo_dir: repo(),
    };
    let docs = Arc::new(StateDocs::new(StateDir::at(sb.p("state"))));
    let mut parts = RuntimeParts::new(
        paths.clone(),
        env.clone(),
        "python3",
        Arc::new(StateDocStore::new(docs.clone())),
    );
    parts.cost_settings = None;
    let rt = Arc::new(SpawnRuntime::build(parts));
    let cfg = Config::for_dirs(&sb.p("home"), &sb.p("state"));
    let tmux = sb.tmux();
    let locks = Arc::new(BrainLocks::default());
    let stops: Arc<Mutex<Vec<String>>> = Arc::default();
    let events: Arc<Mutex<Vec<String>>> = Arc::default();
    let kill = kill_path_stop(cfg.clone(), tmux.clone());
    let (st, k) = (stops.clone(), kill);
    let (ws_root, state, hb) = (sb.p("ws"), sb.p("state"), sb.p("state/brain_mcp.json"));
    let ws2 = ws_root.clone();
    let (tag, tag2) = (sb.socket.clone(), sb.socket.clone());
    let ev = events.clone();
    let l2 = locks.clone();
    let w = BrainWorld {
        rt,
        paths,
        env,
        tmux: tmux.clone(),
        scan_cfg: cfg.clone(),
        docs,
        terminal: Arc::new(NoTerminal),
        lock_of: Arc::new(move |sid| l2.get(sid)),
        cfg_of: Arc::new(move |sid| match sid {
            "default" | "ikinci" => Some(BrainCfg {
                sid: sid.into(),
                role: String::new(),
                enabled: true,
                brain_name: brain_name(&tag2, sid),
                brain_cli: "claude".into(),
                brain_model: "sonnet".into(),
                brain_effort: "low".into(),
                brain_permission: String::new(),
            }),
            _ => None,
        }),
        env_of: Arc::new(move |sid, c| {
            Some(BrainEnvOwned {
                brain_name: c.brain_name.clone(),
                cfg_topic: String::new(),
                workspace: ws_root.join(sid),
                mcp_file: hb.clone(),
                mcp_root: state.clone(),
                mcp_check: true,
                mcp_wait_seconds: 20,
                spec: BrainSpec {
                    name: "cops-steward".into(),
                    command: "/bin/true".into(),
                    args: vec!["mcp-steward".into()],
                    allowed_tools: vec!["steward_status".into()],
                },
                guard_path: Some(state.join("guard.lock")),
            })
        }),
        hooks_of: Arc::new(move |sid| {
            let w = ws2.join(sid);
            let ev = ev.clone();
            BrainHooks {
                ensure_workspace: Box::new(move || {
                    std::fs::create_dir_all(&w).map_err(|e| e.to_string())
                }),
                ucli_opts: Box::new(|m, _| (Default::default(), m.to_string(), String::new())),
                log_event: Box::new(move |e, _| ev.lock().unwrap().push(e.to_string())),
                close_counts: Box::new(|| (0, vec![])),
            }
        }),
        stop: Arc::new(move |n| {
            st.lock().unwrap().push(n.to_string());
            k(n)
        }),
        notifier: Some(Arc::new(|_| {})),
        sleeper: None,
    };
    (
        w,
        Probe {
            tag,
            locks,
            stops,
            events,
            cfg,
            tmux,
        },
    )
}

fn running(p: &Probe, sid: &str) -> bool {
    !cops_procscan::find_by_name(&p.cfg, &brain_name(&p.tag, sid), CpuMode::Skip).is_empty()
}

fn started(j: &Json) -> (bool, bool) {
    (
        j.get("ok") == Some(&Json::Bool(true)),
        j.get("started") == Some(&Json::Bool(true)),
    )
}

/// Aynı kimlik için iki eşzamanlı `start`: kilit sıraya dizer, İKİNCİ görür ki beyin zaten koşuyor (`started:false`); tek açılış.
#[test]
fn same_sid_concurrent_start_opens_one_brain_and_stop_uses_kill_path_only() {
    let sb = Sandbox::new();
    sb.write_fake_claude(1);
    let (w, p) = world(&sb);
    let bc = Arc::new(brain_control_of(w));
    let hs: Vec<_> = (0..2)
        .map(|_| {
            let b = bc.clone();
            std::thread::spawn(move || b.start("default").expect("start devredildi"))
        })
        .collect();
    let rs: Vec<Json> = hs.into_iter().map(|h| h.join().unwrap()).collect();
    assert!(rs.iter().all(|r| started(r).0), "{rs:?}");
    assert_eq!(
        rs.iter().filter(|r| started(r).1).count(),
        1,
        "tam bir açılış: {rs:?}"
    );
    assert_eq!(sb.launches(), 1, "tek claude açılışı");
    assert!(running(&p, "default"));
    assert!(
        p.stops.lock().unwrap().is_empty(),
        "başlatma durdurma çağırmaz"
    );
    // durdurma: SetPorts sarmalayıcısı üzerinden, yalnız kill yolu, tam adla
    let sp = BrainSetPorts {
        inner: Inert,
        brain: bc.clone(),
    };
    let out = sp
        .brain_control("default", false)
        .expect("brain_control devredildi");
    assert_eq!(
        out.get("ok"),
        Some(&Json::Bool(true)),
        "{}",
        out.to_compact()
    );
    assert_eq!(
        *p.stops.lock().unwrap(),
        vec![brain_name(&p.tag, "default")]
    );
    assert!(!running(&p, "default"), "süreç kaldı");
    assert!(
        p.tmux.list_sessions().map(|v| v.is_empty()).unwrap_or(true),
        "tmux oturumu kaldı"
    );
    assert!(p.events.lock().unwrap().iter().any(|e| e == "brain_stop"));
}

/// Farklı kimlikler birbirini beklemez: `default` kilidi tutulurken `ikinci` açılır; `default`un `start`ı kilit bırakılana dek bloklanır.
#[test]
fn different_sids_do_not_wait_for_each_other() {
    let sb = Sandbox::new();
    sb.write_fake_claude(1);
    let (w, p) = world(&sb);
    let bc = Arc::new(brain_control_of(w));
    let held = p.locks.get("default");
    let g = held.lock().unwrap();
    let b2 = bc.clone();
    let blocked = std::thread::spawn(move || b2.start("default"));
    std::thread::sleep(Duration::from_millis(300));
    let t0 = Instant::now();
    let other = ctl_of(bc.clone())
        .brain_start("ikinci")
        .expect("devredildi");
    assert!(started(&other).1, "{}", other.to_compact());
    assert!(t0.elapsed() < Duration::from_secs(50));
    assert!(
        !blocked.is_finished(),
        "default kilitliyken start bitmemeliydi"
    );
    assert!(!running(&p, "default") && running(&p, "ikinci"));
    drop(g);
    let r = blocked.join().unwrap().expect("devredildi");
    assert!(started(&r).1, "{}", r.to_compact());
    assert_eq!(sb.launches(), 2);
    assert!(running(&p, "default") && running(&p, "ikinci"));
    for sid in ["default", "ikinci"] {
        assert!(bc.control(sid, false).is_some());
    }
    assert!(!running(&p, "default") && !running(&p, "ikinci"));
    assert_eq!(p.stops.lock().unwrap().len(), 2);
}

/// `CtlPorts::brain_start` sarmalayıcısı `BrainControl::start`a gider; kimlik ayarı yoksa `None` (Python'a devir), hiçbir şey açılmaz.
#[test]
fn ctl_wrapper_routes_to_brain_and_unknown_sid_defers() {
    let sb = Sandbox::new();
    sb.write_fake_claude(1);
    let (w, p) = world(&sb);
    let bc = Arc::new(brain_control_of(w));
    let c = ctl_of(bc.clone());
    assert!(c.brain_start("yok").is_none());
    assert_eq!(sb.launches(), 0);
    assert!(started(&c.brain_start("default").unwrap()).1);
    assert_eq!(sb.launches(), 1);
    assert!(bc.control("default", false).is_some());
    assert!(!running(&p, "default"));
}

/// `real_brain_world`: BrainWorld'ün TÜM alanları gerçek durum dosyalarından (settings.json, paths_for, brain_spec, ensure_workspace,
/// kapanış notu, günlük) dolar; sahte yalnız `claude`. Başlat -> CLAUDE.md + koşan beyin; durdur (kill yolu) -> NOTLAR.md + günlük.
#[test]
fn real_world_fields_come_from_state_files_and_start_stop_works() {
    let sb = Sandbox::new();
    sb.write_fake_claude(99);
    // Ayar `brain_name`i yalnız harf/rakam/alt çizgi kabul eder (aksi halde canlı `degnekci`ye düşer: ASLA o ad kullanılmasın).
    let name = format!(
        "wiretest_{}_{}",
        std::process::id(),
        sb.socket.len() + nanos() as usize
    );
    assert_ne!(name, "degnekci");
    std::fs::write(
        sb.p("state/settings.json"),
        format!(
            r#"{{"steward":{{"brain_name":"{name}","brain_mcp_check":false,"brain_cli":"claude","brain_model":"sonnet","brain_effort":"low","enabled":true,"label":"deneme","lang":"tr"}},"steward_persona_text":"kalici persona"}}"#
        ),
    )
    .unwrap();
    let env = sb.env();
    let paths = Paths {
        claudeops_dir: sb.p("state").to_string_lossy().into_owned(),
        home: sb.p("home").to_string_lossy().into_owned(),
        repo_dir: repo(),
    };
    let docs = Arc::new(StateDocs::new(StateDir::at(sb.p("state"))));
    let mut parts = RuntimeParts::new(
        paths.clone(),
        env.clone(),
        "python3",
        Arc::new(StateDocStore::new(docs.clone())),
    );
    parts.cost_settings = None;
    let rt = Arc::new(SpawnRuntime::build(parts));
    let cfg = Config::for_dirs(&sb.p("home"), &sb.p("state"));
    let locks = Arc::new(BrainLocks::default());
    let bc = shared_brain_control(BrainWireIn {
        rt,
        paths,
        env,
        tmux: sb.tmux(),
        scan_cfg: cfg.clone(),
        docs,
        terminal: None,
        locks: locks.clone(),
        notifier: Some(Arc::new(|_| {})),
        guard_path: Some(sb.p("state/guard.lock")),
    });
    // geçersiz kimlik: ayar yok -> Python'a devir, hiçbir şey açılmaz
    assert!(bc.start("Bad!").is_none());
    assert_eq!(sb.launches(), 0);
    let ctl = wrap_ctl_ports(Inert, bc.clone());
    let r = ctl.brain_start("default").expect("devredildi");
    assert!(started(&r).1, "{}", r.to_compact());
    assert_eq!(sb.launches(), 1);
    let claude_md = std::fs::read_to_string(sb.p("state/steward/workspace/CLAUDE.md"))
        .expect("CLAUDE.md yazılmadı");
    assert!(
        claude_md.contains("kalici persona"),
        "persona ayardan gelmeli"
    );
    assert!(!cops_procscan::find_by_name(&cfg, &name, CpuMode::Skip).is_empty());
    // durdur: SetPorts sarmalayıcısı, kill yolu; kapanış notu + günlük
    let sp = wrap_set_ports(Inert, bc.clone());
    let out = sp.brain_control("default", false).expect("devredildi");
    assert_eq!(
        out.get("ok"),
        Some(&Json::Bool(true)),
        "{}",
        out.to_compact()
    );
    // Python `_stop` ile aynı biçim: `result` küçük harfli sözcük LİSTESİ (`["clean"]`), Debug adı (`"Clean"`) değil
    let compact = out.to_compact();
    assert!(
        compact.contains(r#""result": ["clean"]"#) || compact.contains(r#""result": ["forced"]"#),
        "{compact}"
    );
    assert!(cops_procscan::find_by_name(&cfg, &name, CpuMode::Skip).is_empty());
    let notes = std::fs::read_to_string(sb.p("state/steward/workspace/NOTLAR.md"))
        .expect("kapanış notu yok");
    assert!(notes.contains("Kapanış notu") && notes.contains("açık soru sayısı: 0"));
    let log = std::fs::read_to_string(sb.p("state/steward/log.jsonl")).unwrap_or_default();
    assert!(log.contains("brain_stop"), "olay günlüğü: {log}");
    // kilit defteri paylaşımlı: aynı kimlik aynı Arc
    assert!(Arc::ptr_eq(&locks.get("default"), &locks.get("default")));
}

fn ctl_of(b: Arc<cops_steward_engine::realports_brain::BrainControl>) -> BrainCtlPorts<Inert> {
    BrainCtlPorts {
        inner: Inert,
        brain: b,
    }
}

/// Beyin dışındaki kapılar çağrılmaz.
struct Inert;
impl SetPorts for Inert {
    fn brain_running(&self, _: &str) -> Option<bool> {
        None
    }
    fn running_reviews(&self, _: &str) -> Option<Vec<String>> {
        None
    }
    fn brain_control(&self, _: &str, _: bool) -> Option<Json> {
        panic!("iç brain_control çağrılmamalı")
    }
    fn host_known(&self, _: &str) -> Option<bool> {
        None
    }
    fn remote_files_gate(&self, _: &str, _: &str) -> Option<bool> {
        None
    }
    fn in_remote_roster(&self, _: &str, _: &str) -> Option<bool> {
        None
    }
    fn fleet_has(&self, _: &str) -> Option<bool> {
        None
    }
    fn register_project(&self, _: &str, _: &str, _: &str, _: &str, _: &str) -> Option<Json> {
        None
    }
    fn git_init(&self, _: &str) {}
    fn reopen_models(&self, _: &str) -> Option<bool> {
        None
    }
    fn remove_labels(&self, _: &str) -> Option<Vec<String>> {
        None
    }
}
impl CtlPorts for Inert {
    fn tick_manual(&self, _: &str) -> Option<Json> {
        None
    }
    fn tour_forced(&self, _: &str) -> Option<Json> {
        None
    }
    fn brain_start(&self, _: &str) -> Option<Json> {
        panic!("iç brain_start çağrılmamalı")
    }
    fn reopen_models(&self, _: &str) -> Option<bool> {
        None
    }
    fn project_cwd(&self, _: &str) -> Option<String> {
        None
    }
    fn note_dry(&self, _: &str, _: &Json) {}
    fn submit_job(&self, _: &JobSubmit) -> Option<Json> {
        None
    }
    fn notify_approvals(&self, _: &str) {}
}
