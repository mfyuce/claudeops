//! `RealEngineBinder` GERÇEK `human_stop_with_ho` yolu, yalıtılmış ortamda (özel tmux soketi, sahte claude, geçici HOME/durum):
//! panel Durdur = kayıtlı projenin oturumuna DEVİR gider (anında öldürülmez), `ho_pending`/`ho_close` yazılır, genel ayarlar geri konur.
//! Canlıya dokunulmaz; hiçbir süreç öldürülmez (yalnız KENDİ soketi `kill-server`).
use cops_ho_stop_hook::compose::EngineBinder;
use cops_ho_stop_hook::real::RealEngineBinder;
use cops_session_svc::Kind;
use cops_state::Json;
use cops_steward_core::types::{Config, Project};
use cops_steward_engine::directive_in::human_stop_with_ho;
use cops_steward_engine::realports_handover::{act_handover_fn, HandoverEnv};
use cops_steward_engine::realports_sess::SessRunner;
use cops_steward_engine::realports_wire::{
    act_handover_hook, sess_hooks, sess_ports, Extra, WireData,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

struct NoRun;
impl SessRunner for NoRun {
    fn run(&self, k: Kind, _: &Json) -> Option<(u16, Json)> {
        panic!("devir yolunda Kind::{k:?} çağrılmamalı");
    }
}

struct Wd;
impl WireData for Wd {
    fn project_of(&self, n: &str) -> Option<String> {
        n.starts_with("hoeng").then(|| "hoeng".to_string())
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

struct Noremote;
impl cops_steward_engine::remotesess::RemoteIo for Noremote {
    fn rows(&mut self, _: &str) -> Option<Vec<serde_json::Map<String, Value>>> {
        None
    }
    fn post_raw(&mut self, h: &str, _: &str, _: &Value, _: f64) -> (Value, u16) {
        (
            json!({"ok": false, "error": format!("{h} unreachable: test")}),
            0,
        )
    }
    fn get_raw(&mut self, h: &str, _: &str, _: &Value, _: f64) -> (Value, u16) {
        (
            json!({"ok": false, "error": format!("{h} unreachable: test")}),
            0,
        )
    }
}

struct Sb {
    dir: tempfile::TempDir,
    socket: String,
}
impl Sb {
    fn p(&self, r: &str) -> PathBuf {
        self.dir.path().join(r)
    }
    fn tmux_cmd(&self) -> Command {
        let mut c = Command::new("tmux");
        c.args(["-L", &self.socket])
            .env("TMUX_TMPDIR", self.p("tmux"))
            .env_remove("TMUX");
        c
    }
    fn fake_file(&self, f: &str) -> String {
        std::fs::read_to_string(self.p("fake").join(f)).unwrap_or_default()
    }
}
impl Drop for Sb {
    fn drop(&mut self) {
        let _ = self.tmux_cmd().arg("kill-server").output();
    }
}

#[test]
fn panel_stop_on_a_registered_project_sends_handover_not_kill() {
    let dir = tempfile::tempdir().unwrap();
    for d in ["home/.claude", "state/steward", "tmux", "ws", "fake"] {
        std::fs::create_dir_all(dir.path().join(d)).unwrap();
    }
    let socket = format!(
        "hoeng{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
    );
    let sb = Sb { dir, socket };
    std::env::set_var("HOME", sb.p("home"));
    std::env::set_var("CLAUDEOPS_DIR", sb.p("state"));
    std::env::set_var("CLAUDEOPS_DIAG_LOG", sb.p("state/diag.log"));
    std::fs::write(sb.p("fake/fake.py"), FAKE).unwrap();
    let orig = json!({"model": "opus-orig", "effortLevel": "max", "theme": "dark"});
    std::fs::write(sb.p("home/.claude/settings.json"), orig.to_string()).unwrap();
    // değnekçi ACT kipinde, proje kayıtlı
    std::fs::write(
        sb.p("state/settings.json"),
        json!({"steward": {"enabled": true, "mode": "act"}}).to_string(),
    )
    .unwrap();
    std::fs::write(
        sb.p("state/steward/projects.json"),
        json!({"hoeng": {"name": "hoeng", "phase": "planned", "goal": "g", "priority": 3, "cadence_minutes": 240}}).to_string(),
    )
    .unwrap();
    std::fs::write(sb.p("state/steward/state.json"), "{}").unwrap();
    std::fs::write(
        sb.p("fake/run.sh"),
        format!(
            "#!/bin/bash\nexport HOME={h} CLAUDEOPS_DIR={s} FAKE_ST={f} FAKE_READY=1 LANG=C.UTF-8\nexec -a claude python3 {f}/fake.py --remote-control hoeng --model claude-opus-5-5 --effort max\n",
            h = sb.p("home").display(),
            s = sb.p("state").display(),
            f = sb.p("fake").display()
        ),
    )
    .unwrap();
    let st = sb
        .tmux_cmd()
        .args([
            "new-session",
            "-d",
            "-s",
            "hoeng",
            "-x",
            "200",
            "-y",
            "50",
            "-c",
        ])
        .arg(sb.p("ws"))
        .arg(format!("/bin/bash {}", sb.p("fake/run.sh").display()))
        .status()
        .unwrap();
    assert!(st.success());
    let cfg = cops_procscan::Config::for_dirs(&sb.p("home"), &sb.p("state"));
    let tmux = cops_tmux::Tmux::with_socket(sb.socket.clone()).tmpdir(sb.p("tmux"));
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let seen = cops_procscan::find_sessions(&cfg, cops_procscan::CpuMode::Skip)
            .sessions
            .iter()
            .any(|s| s.name == "hoeng");
        let ready = std::process::Command::new("tmux")
            .args(["-L", &sb.socket, "capture-pane", "-p", "-t", "=hoeng:"])
            .env("TMUX_TMPDIR", sb.p("tmux"))
            .env_remove("TMUX")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("shortcuts"))
            .unwrap_or(false);
        if seen && ready {
            break;
        }
        assert!(Instant::now() < until, "sahte claude görünmedi");
        std::thread::sleep(Duration::from_millis(300));
    }

    let wd: Arc<dyn WireData> = Arc::new(Wd);
    let (home, state) = (
        sb.p("home").to_string_lossy().to_string(),
        sb.p("state").to_string_lossy().to_string(),
    );
    let mk_hooks = {
        let (cfg, tmux, wd, home, state) = (
            cfg.clone(),
            tmux.clone(),
            wd.clone(),
            home.clone(),
            state.clone(),
        );
        move || {
            let env = HandoverEnv::new(cfg.clone(), &home, &state, tmux.clone(), "tr");
            sess_hooks(
                wd.clone(),
                Extra {
                    act_handover: act_handover_hook(act_handover_fn(env), Box::new(|| {})),
                    mark_card_stale: Box::new(|_| {}),
                    has_periodic_label: Box::new(|_| false),
                    brain_start_fresh: Box::new(|| json!({"ok": true})),
                    note_ho_pending: Box::new(|_| {}),
                    sleeper: Box::new(|_| {}),
                },
            )
        }
    };
    let (scan_cfg, tmux2) = (cfg.clone(), tmux.clone());
    let binder = RealEngineBinder {
        dir: sb.p("state"),
        sid: "default".into(),
        clock: Arc::new(|| 1.0e9),
        sess_ports: Box::new(move || {
            sess_ports(Arc::new(NoRun), scan_cfg.clone(), tmux2.clone(), &mk_hooks)
        }),
        remote_io: Box::new(|| Box::new(Noremote)),
        known_hosts: Box::new(Default::default),
        blueprints: Box::new(Default::default),
    };
    let out: Arc<Mutex<Option<Option<Value>>>> = Arc::default();
    let o2 = out.clone();
    binder.with_engine(&mut |c, p| {
        *o2.lock().unwrap() = Some(human_stop_with_ho(c, p, "hoeng"));
    });
    let res = out
        .lock()
        .unwrap()
        .clone()
        .expect("f çağrılmalı")
        .expect("human_stop_with_ho Some bekleniyordu");
    assert_eq!(res["ok"], json!(true), "yanıt: {res}");
    assert!(
        res["note"]
            .as_str()
            .unwrap_or("")
            .contains("devir gönderildi"),
        "{res}"
    );
    // devir mesajı oturuma yazıldı (öldürülmedi), eski ayarlar geri kondu, ho izi state'te
    let until = Instant::now() + Duration::from_secs(10);
    while !sb.fake_file("lines").contains("CLAUDE.md BÜYÜKLÜK") && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(300));
    }
    assert!(
        sb.fake_file("lines").contains("CLAUDE.md BÜYÜKLÜK"),
        "{}",
        sb.fake_file("lines")
    );
    assert_eq!(
        serde_json::from_str::<Value>(
            &std::fs::read_to_string(sb.p("home/.claude/settings.json")).unwrap()
        )
        .unwrap(),
        orig
    );
    let st: Value =
        serde_json::from_str(&std::fs::read_to_string(sb.p("state/steward/state.json")).unwrap())
            .unwrap();
    assert_eq!(st["ho_pending"]["hoeng"], json!(1.0e9), "{st}");
    assert_eq!(st["ho_close"]["hoeng"], json!("hoeng"), "{st}");
    assert!(
        cops_procscan::find_sessions(&cfg, cops_procscan::CpuMode::Skip)
            .sessions
            .iter()
            .any(|s| s.name == "hoeng"),
        "oturum öldürülmemeli"
    );
}
