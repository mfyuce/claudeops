//! B2 canlıdan önce: `act_handover_fn` (`HandoverEnv`/`RealHandoverIo`) GERÇEK tmux + GERÇEK süreç taramasıyla, yalıtılmış ortamda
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
use cops_steward_engine::realports_handover::{act_handover_fn, HandoverEnv};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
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
    fn env(&self, name_cfg: cops_procscan::Config) -> HandoverEnv {
        HandoverEnv::new(
            name_cfg,
            self.p("home").to_str().unwrap(),
            self.p("state").to_str().unwrap(),
            self.tmux(),
            "tr",
        )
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

fn is_under(p: &Path, root: &Path) -> bool {
    p.starts_with(root)
}

#[test]
fn successful_handover_downgrades_sends_message_and_restores_defaults() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::in_own_process() {
        return;
    }
    let sb = Sandbox::new();
    assert!(is_under(&sb.p("home"), sb.dir.path()));
    let want = orig(&sb);
    let cfg = sb.open("hoisoa", true);
    let mut f = act_handover_fn(sb.env(cfg));
    let r = f("hoisoa", "");
    assert_eq!(r["ok"], json!(true), "yanıt: {r}");
    assert!(
        sb.wait_pane("hoisoa", "READY FOR HANDOVER", 10),
        "READY görünmedi:\n{}",
        sb.pane("hoisoa")
    );
    let lines = sb.fake_file("lines");
    let at = |s: &str| lines.find(s).unwrap_or_else(|| panic!("yok: {s}\n{lines}"));
    // sıra: önce model, sonra effort düşürmesi, sonra devir mesajı
    assert!(at("/model sonnet") < at("/effort high"));
    assert!(at("/effort high") < at("ÖNCE: CLAUDE.md BÜYÜKLÜK KONTROLÜ"));
    assert!(lines.contains("READY FOR HANDOVER (") || lines.contains("\"READY FOR HANDOVER\""));
    // sahte claude genel ayarı GERÇEKTEN değiştirdi, devir bitince eski değerler geri kondu
    let wrote = sb.fake_file("wrote");
    assert!(
        wrote.contains("model=sonnet") && wrote.contains("effortLevel=high"),
        "{wrote}"
    );
    assert_eq!(sb.settings(), want);
}

#[test]
fn handover_without_ready_reply_still_sends_and_restores_defaults() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::in_own_process() {
        return;
    }
    let sb = Sandbox::new();
    let want = orig(&sb);
    let cfg = sb.open("hoisob", false);
    let mut f = act_handover_fn(sb.env(cfg));
    let r = f("hoisob", "- [q1] açık soru");
    assert_eq!(r["ok"], json!(true), "yanıt: {r}");
    std::thread::sleep(Duration::from_secs(3));
    // mesaj (açık soru notu dahil) gitti, ama READY HİÇ gelmedi: act_handover beklemez, "bitti" iddia etmez (bekleme ho_stop'ta)
    let lines = sb.fake_file("lines");
    assert!(
        lines.contains("ÖNCE: CLAUDE.md") && lines.contains("- [q1] açık soru"),
        "{lines}"
    );
    assert!(!sb.pane("hoisob").contains("READY FOR HANDOVER ozet"));
    assert_eq!(sb.settings(), want);
}

#[test]
fn draft_in_input_box_blocks_switch_and_sends_nothing() {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::in_own_process() {
        return;
    }
    let sb = Sandbox::new();
    let want = orig(&sb);
    let cfg = sb.open("hoisoc", true);
    // sahibin yazdığı taslak: giriş kutusunda (Enter YOK)
    let k = sb
        .tmux_cmd()
        .args(["send-keys", "-t", "=hoisoc:", "-l", "taslak metin"])
        .status()
        .unwrap();
    assert!(k.success());
    assert!(sb.wait_pane("hoisoc", "taslak metin", 5));
    let mut f = act_handover_fn(sb.env(cfg));
    let r = f("hoisoc", "");
    assert_eq!(r["ok"], json!(false), "yanıt: {r}");
    assert_eq!(r["code"], json!("handover_switch_blocked"), "yanıt: {r}");
    // hiçbir komut/mesaj gönderilmedi, taslak yerinde, ayarlar dokunulmadı
    assert_eq!(sb.fake_file("lines"), "");
    assert!(sb.pane("hoisoc").contains("taslak metin"));
    assert_eq!(sb.settings(), want);
}
