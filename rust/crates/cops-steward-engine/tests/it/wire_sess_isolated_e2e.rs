//! B2 bağı, motorun `wire_sess` yolundan: `apply(Action{handover})` -> `RealEffects` -> `RealSessOps` (sess_ports) -> `act_handover_hook(act_handover_fn)` GERÇEK tmux + GERÇEK süreç taramasıyla, yalıtılmış ortamda
//! (kalıp: rs/proc `brain_isolated_e2e.rs`). Canlıya dokunulmaz:
//! - tmux: YALNIZ bu testin rastgele adlı soketi + geçici `TMUX_TMPDIR` (`-L cops` ve kullanıcının sunucusu açılmaz);
//! - durum: geçici `HOME`/`CLAUDEOPS_DIR`/`CLAUDEOPS_DIAG_LOG` (gerçek `~/.claude/settings.json` okunmaz/yazılmaz);
//! - oturumda koşan `claude` SAHTE bir Python betiğidir (model/ağ/kimlik yok): `/model` ve `/effort` komutlarını genel
//!   `settings.json`a YAZAR (gerçek claude'un "saved as your default" davranışının taklidi), devir mesajının son satırında
//!   (`Yanıt dili`) `READY FOR HANDOVER` ile yanıt verir (ya da vermez);
//! - hiçbir süreç öldürülmez: `Drop` yalnız KENDİ soketini `kill-server` eder.
//!
//! SINIR (bilerek sahte): gerçek claude TUI'si ("Switch model?" diyaloğu, önbellek sıcaklığı, gerçek transkript); `act_handover`
//! yalnız mesajı yazar, READY'yi BEKLEMEZ (bekleme `ho_stop`ta).
use cops_session_svc::Kind;
use cops_state::Json;
use cops_steward_core::types::Action;
use cops_steward_core::types::{Config, Project};
use cops_steward_engine::apply::{apply, ApplyCfg};
use cops_steward_engine::gate::GateOwned;
use cops_steward_engine::reader::Reader;
use cops_steward_engine::realfx::RealEffects;
use cops_steward_engine::realports_handover::{act_handover_fn, HandoverEnv};
use cops_steward_engine::realports_sess::SessRunner;
use cops_steward_engine::realports_wire::{
    act_handover_hook, sess_hooks, sess_ports, wire_sess, Extra, WireData,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// Süreç ortamı (HOME/CLAUDEOPS_DIR) değiştirildiği için testler sıralı.
static LOCK: Mutex<()> = Mutex::new(());

const FAKE: &str = r##"
import os, sys, json, tty, time
st = os.environ["FAKE_ST"]
home = os.environ["HOME"]
ready = os.environ.get("FAKE_READY", "1") == "1"
settings = os.path.join(home, ".claude", "settings.json")
lines, buf = [], b""
def put(k, v):
    try:
        d = json.load(open(settings))
    except Exception:
        d = {}
    d[k] = v
    json.dump(d, open(settings, "w"))
    open(os.path.join(st, "wrote"), "a").write(k + "=" + v + "\n")
def draw():
    sys.stdout.write("\x1b[2J\x1b[H")
    for l in lines[-6:]:
        sys.stdout.write(l + "\n")
    sys.stdout.write("─" * 60 + "\n❯ " + buf.decode("utf-8", "ignore") + "\n" + "─" * 60 + "\n  ? for shortcuts\n")
    sys.stdout.flush()
tty.setcbreak(0)
draw()
while True:
    c = os.read(0, 1)
    if not c:
        time.sleep(0.2); continue
    if c in (b"\n", b"\r"):
        line = buf.decode("utf-8", "ignore"); buf = b""
        open(os.path.join(st, "lines"), "a").write(line + "\n")
        if line.startswith("/model "):
            put("model", line.split(" ", 1)[1]); lines.append("Set model to " + line.split(" ", 1)[1])
        elif line.startswith("/effort "):
            put("effortLevel", line.split(" ", 1)[1]); lines.append("Set effort level to " + line.split(" ", 1)[1])
        elif line.startswith("Yanıt dili") and ready:
            lines.append("READY FOR HANDOVER ozet")
    else:
        buf += c
    draw()
"##;

struct Sandbox {
    dir: TempDir,
    socket: String,
}

impl Sandbox {
    fn new() -> Sandbox {
        let dir = tempfile::tempdir().unwrap();
        for d in ["home/.claude", "state", "tmux", "ws", "fake"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        let socket = format!("hoiso{}-{}", std::process::id(), nanos());
        std::fs::write(dir.path().join("fake/fake.py"), FAKE).unwrap();
        // süreç ortamı: DiagLog/Env::process gerçek duruma gitmesin
        std::env::set_var("HOME", dir.path().join("home"));
        std::env::set_var("CLAUDEOPS_DIR", dir.path().join("state"));
        std::env::set_var("CLAUDEOPS_DIAG_LOG", dir.path().join("state/diag.log"));
        Sandbox { dir, socket }
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    fn tmux_cmd(&self) -> Command {
        let mut c = Command::new("tmux");
        c.args(["-L", &self.socket])
            .env("TMUX_TMPDIR", self.p("tmux"))
            .env_remove("TMUX");
        c
    }
    fn tmux(&self) -> cops_tmux::Tmux {
        cops_tmux::Tmux::with_socket(self.socket.clone()).tmpdir(self.p("tmux"))
    }
    fn settings(&self) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(self.p("home/.claude/settings.json")).unwrap(),
        )
        .unwrap()
    }
    fn fake_file(&self, f: &str) -> String {
        std::fs::read_to_string(self.p("fake").join(f)).unwrap_or_default()
    }

    /// Sahte claude'u özel soketteki `name` oturumunda açar; taramada görünene dek bekler.
    fn open(&self, name: &str, ready: bool) -> cops_procscan::Config {
        let run = self.p("fake/run.sh");
        std::fs::write(
            &run,
            format!(
                "#!/bin/bash\nexport HOME={h} CLAUDEOPS_DIR={s} FAKE_ST={f} FAKE_READY={r} LANG=C.UTF-8\nexec -a claude python3 {f}/fake.py --remote-control {n} --model claude-opus-5-5 --effort max\n",
                h = self.p("home").display(),
                s = self.p("state").display(),
                f = self.p("fake").display(),
                r = if ready { 1 } else { 0 },
                n = name
            ),
        )
        .unwrap();
        let st = self
            .tmux_cmd()
            .args([
                "new-session",
                "-d",
                "-s",
                name,
                "-x",
                "200",
                "-y",
                "50",
                "-c",
            ])
            .arg(self.p("ws"))
            .arg(format!("/bin/bash {}", run.display()))
            .status()
            .unwrap();
        assert!(st.success());
        let cfg = self.cfg();
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let all = cops_procscan::find_sessions(&cfg, cops_procscan::CpuMode::Skip).sessions;
            let seen = all.iter().any(|s| s.name == name);
            if seen && self.pane(name).contains("shortcuts") {
                return cfg;
            }
            assert!(
                Instant::now() < until,
                "sahte claude görünmedi (taramada: {seen}; oturumlar: {:?}); pane:\n{}",
                all.iter().map(|s| (&s.name, &s.cli)).collect::<Vec<_>>(),
                self.pane(name)
            );
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    fn cfg(&self) -> cops_procscan::Config {
        cops_procscan::Config::for_dirs(&self.p("home"), &self.p("state"))
    }
    fn pane(&self, name: &str) -> String {
        let o = self
            .tmux_cmd()
            .args(["capture-pane", "-p", "-t", &format!("={name}:")])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    }
    fn wait_pane(&self, name: &str, needle: &str, secs: u64) -> bool {
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            if self.pane(name).contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        false
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = self.tmux_cmd().arg("kill-server").output(); // yalnız KENDİ soketimiz
    }
}

fn nanos() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
}

fn orig(sb: &Sandbox) -> Value {
    let o = json!({"model": "opus-orig", "effortLevel": "max", "theme": "dark"});
    std::fs::write(sb.p("home/.claude/settings.json"), o.to_string()).unwrap();
    o
}

/// Devir yolunda açma/durdurma ÇAĞRILMAZ: çağrılırsa test düşer (yalnız `handover` kolu denenir).
struct NoRun;
impl SessRunner for NoRun {
    fn run(&self, k: Kind, _: &Json) -> Option<(u16, Json)> {
        panic!("devir yolunda Kind::{k:?} çağrılmamalı");
    }
}

struct Wd;
impl WireData for Wd {
    fn project_of(&self, n: &str) -> Option<String> {
        n.starts_with("hoiso").then(|| n.to_string())
    }
    fn blueprint_of(&self, _: &str) -> Option<String> {
        None
    }
    fn cwd_of(&self, _: &str) -> String {
        String::new()
    }
    fn project_cli(&self, _: &str) -> String {
        "claude".into()
    }
    fn last_launch(&self, _: &str) -> Option<serde_json::Map<String, Value>> {
        None
    }
    fn resume_id(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn jsonl_path(&self, _: &str, _: Option<&str>) -> Option<PathBuf> {
        None
    }
    fn project(&self, n: &str) -> Option<Project> {
        Some(Project {
            name: n.into(),
            ..Project::default()
        })
    }
    fn config(&self) -> Config {
        Config::default()
    }
    fn default_model(&self) -> String {
        "claude-sonnet-5-5".into()
    }
    fn log(&self, _: &str, _: Value) {}
    fn now(&self) -> f64 {
        0.0
    }
}

fn seed(sb: &Sandbox, session: &str, pending: bool) {
    let sd = sb.p("state/steward");
    std::fs::create_dir_all(&sd).unwrap();
    let p = json!({session: {"name": session, "phase": "planned", "goal": "g", "priority": 3, "cadence_minutes": 240}});
    std::fs::write(sd.join("projects.json"), p.to_string()).unwrap();
    let q = json!([{"id": "q20261216_100000_0001", "project": session, "text": "Acik soru izole?", "created_at": 1.0e9,
        "status": "open", "answer": "", "answered_at": 0.0}]);
    std::fs::write(sd.join("questions.json"), q.to_string()).unwrap();
    let st = if pending {
        json!({"ho_pending": {session: 1.0e9}, "ho_close": {session: "pause"}})
    } else {
        json!({})
    };
    std::fs::write(sd.join("state.json"), st.to_string()).unwrap();
    std::fs::write(sd.join("log.jsonl"), "").unwrap();
}

/// Motor kurulumu: gerçek `RealEffects` + `wire_sess(sess_ports(..))`; devir kapanışı `act_handover_hook(act_handover_fn(..))`.
fn run_action(
    sb: &Sandbox,
    cfg: cops_procscan::Config,
    session: &str,
    kind: &str,
    inval: Arc<AtomicUsize>,
) -> Value {
    let dir = sb.p("state");
    let reader = Reader::new(&dir);
    let settings = reader.settings().unwrap();
    let mut c = reader.config(&settings, "default").unwrap();
    c.brain_name = "degnekci".into();
    let projects = reader.projects("default").unwrap();
    let index = reader.ownership_index(&settings).unwrap();
    let world = reader.world(
        "default",
        &c,
        &index,
        &reader.state("default").unwrap_or_default(),
        None,
    );
    let gate = GateOwned {
        sid: "default".into(),
        cfg: c,
        role: "steward".into(),
        world,
        known_hosts: Default::default(),
        fresh_auto: Default::default(),
        fresh_human: Default::default(),
        blueprints: Default::default(),
    };
    let wd: Arc<dyn WireData> = Arc::new(Wd);
    let env_cfg = cfg.clone();
    let tmux = sb.tmux();
    let (home, state) = (sb.p("home"), sb.p("state"));
    let mk = {
        let (tmux, wd) = (tmux.clone(), wd.clone());
        move || {
            let env = HandoverEnv::new(
                env_cfg.clone(),
                home.to_str().unwrap(),
                state.to_str().unwrap(),
                tmux.clone(),
                "tr",
            );
            let inv = inval.clone();
            sess_hooks(
                wd.clone(),
                Extra {
                    act_handover: act_handover_hook(
                        act_handover_fn(env),
                        Box::new(move || {
                            inv.fetch_add(1, Ordering::SeqCst);
                        }),
                    ),
                    mark_card_stale: Box::new(|_| {}),
                    has_periodic_label: Box::new(|_| false),
                    brain_start_fresh: Box::new(|| json!({"ok": true})),
                    note_ho_pending: Box::new(|_| {}),
                    sleeper: Box::new(|_| {}),
                },
            )
        }
    };
    let ports = sess_ports(Arc::new(NoRun), cfg, tmux, mk);
    let mut fx = RealEffects::new(
        &dir,
        "default",
        "",
        projects,
        Box::new(|| 1.0e9),
        Box::new(|_| "00".into()),
    )
    .with_gate(gate)
    .with_notifier(Box::new(|_| true));
    fx = wire_sess(fx, ports);
    let acfg = ApplyCfg {
        sid: "default".into(),
        lang: "tr".into(),
        brain_name: "degnekci".into(),
    };
    let a = Action {
        kind: kind.into(),
        name: session.into(),
        reason: "r".into(),
        ..Action::default()
    };
    apply(&a, &acfg, &mut fx)
}

#[test]
fn engine_handover_goes_through_wire_sess_and_restores_defaults() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::in_own_process() {
        return;
    }
    let sb = Sandbox::new();
    let want = orig(&sb);
    seed(&sb, "hoisow", false);
    let cfg = sb.open("hoisow", true);
    let inval = Arc::new(AtomicUsize::new(0));
    let r = run_action(&sb, cfg, "hoisow", "handover", inval.clone());
    assert_eq!(r["ok"], json!(true), "yanıt: {r}");
    assert!(
        sb.wait_pane("hoisow", "READY FOR HANDOVER", 10),
        "READY görünmedi:\n{}",
        sb.pane("hoisow")
    );
    let lines = sb.fake_file("lines");
    let at = |s: &str| lines.find(s).unwrap_or_else(|| panic!("yok: {s}\n{lines}"));
    assert!(at("/model sonnet") < at("/effort high"));
    assert!(at("/effort high") < at("ÖNCE: CLAUDE.md BÜYÜKLÜK KONTROLÜ"));
    // motor açık soru notunu devir mesajına ekledi (realfx handover kolu)
    assert!(lines.contains("Acik soru izole?"), "{lines}");
    assert_eq!(sb.settings(), want, "genel ayar geri konmadı");
    assert_eq!(
        inval.load(Ordering::SeqCst),
        1,
        "tarama önbelleği düşürme çağrılmadı"
    );
}

#[test]
fn engine_refused_handover_undoes_pending_state() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::in_own_process() {
        return;
    }
    let sb = Sandbox::new();
    let want = orig(&sb);
    seed(&sb, "hoisov", true);
    let cfg = sb.open("hoisov", true);
    let k = sb
        .tmux_cmd()
        .args(["send-keys", "-t", "=hoisov:", "-l", "taslak metin"])
        .status()
        .unwrap();
    assert!(k.success());
    assert!(sb.wait_pane("hoisov", "taslak metin", 5));
    let inval = Arc::new(AtomicUsize::new(0));
    let r = run_action(&sb, cfg, "hoisov", "handover", inval.clone());
    assert_eq!(r["ok"], json!(false), "yanıt: {r}");
    assert_eq!(r["code"], json!("handover_switch_blocked"), "yanıt: {r}");
    assert_eq!(sb.fake_file("lines"), "");
    assert!(sb.pane("hoisov").contains("taslak metin"));
    assert_eq!(sb.settings(), want);
    // reddedilen devir geri alındı: ho_pending/ho_close temizlendi (undo_refused_handover)
    let st: Value =
        serde_json::from_str(&std::fs::read_to_string(sb.p("state/steward/state.json")).unwrap())
            .unwrap();
    assert!(st["ho_pending"].get("hoisov").is_none(), "{st}");
    assert!(st["ho_close"].get("hoisov").is_none(), "{st}");
}
