//! `RealAgentOps` gerçek tmux sınaması: ÖZEL soket + geçici `TMUX_TMPDIR` (gerçek `cops` soketine/oturumlarına DOKUNMAZ);
//! düşerken kendi tmux sunucusunu kapatır. Host: sahte `scan` + GERÇEK `kill_session_and_parent` (LibcOs + RealEnv).
//! Doğrulananlar: `stop` yalnız TAM adlı oturumu kapatır (`foo` ölür, `foobar` kalır); ön ek/olmayan/belirsiz/yarışta
//! kaybolan hedefte kill YOK; `send` maskeli pane'e GİTMEZ, olmayan/ön ek adda reddedilir.
use cops_ep_agents::real_ops::RealAgentOps;
use cops_ep_agents::{AgentOps, StopErr};
use cops_ep_session::kill::{kill_session_and_parent, LibcOs};
use cops_ep_session::real_env::RealEnv;
use cops_ep_session::{Host, KillResult, Opened, Proc, SpawnErr};
use cops_tmux::Tmux;
use std::cell::RefCell;
use std::process::Command;
use std::time::{Duration, Instant};

struct Sandbox {
    dir: tempfile::TempDir,
    socket: String,
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        Sandbox {
            dir: tempfile::tempdir().unwrap(),
            socket: format!("rsagents-{tag}-{}", std::process::id()),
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
        String::from_utf8_lossy(&o.stdout).trim().parse().unwrap()
    }
    fn capture(&self, name: &str) -> String {
        let o = self.cli(&["capture-pane", "-p", "-t", &format!("={name}:")]);
        String::from_utf8_lossy(&o.stdout).into_owned()
    }
    /// Kabuk istemi/komut ekrana gelene dek bekler.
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

/// Sahte `scan` (özel soketin oturumları) + gerçek kill. `scans`: her çağrıda sıradaki liste (sonuncusu kalır);
/// `None` = canlı tarama.
struct TestHost<'a> {
    sb: &'a Sandbox,
    scripted: RefCell<Vec<Vec<Proc>>>,
    kills: RefCell<Vec<String>>,
    closed: RefCell<Vec<String>>,
}

impl<'a> TestHost<'a> {
    fn live(sb: &'a Sandbox) -> TestHost<'a> {
        TestHost {
            sb,
            scripted: RefCell::new(vec![]),
            kills: RefCell::new(vec![]),
            closed: RefCell::new(vec![]),
        }
    }
    fn scripted(sb: &'a Sandbox, lists: Vec<Vec<Proc>>) -> TestHost<'a> {
        let h = TestHost::live(sb);
        *h.scripted.borrow_mut() = lists;
        h
    }
}

fn proc_of(name: &str, pid: u32) -> Proc {
    Proc {
        name: name.into(),
        base: name.into(),
        pid,
        cwd: "/tmp".into(),
        cli: "ucli".into(),
        ..Default::default()
    }
}

impl Host for TestHost<'_> {
    fn lock(&self, _: f64) -> Result<(), String> {
        Ok(())
    }
    fn unlock(&self) {}
    fn scan(&self) -> Vec<Proc> {
        let mut s = self.scripted.borrow_mut();
        if !s.is_empty() {
            return if s.len() > 1 {
                s.remove(0)
            } else {
                s[0].clone()
            };
        }
        let o = self.sb.cli(&["list-sessions", "-F", "#{session_name}"]);
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|n| proc_of(n, self.sb.pane_pid(n)))
            .collect()
    }
    fn spawn(&self, _: &[(String, String)]) -> Result<String, SpawnErr> {
        panic!("spawn çağrılmamalı")
    }
    fn trust(&self, _: &str, _: bool) -> String {
        "none".into()
    }
    fn wait_open(&self, _: &str) -> Opened {
        Opened::Yes
    }
    fn kill(&self, pid: u32, name: &str) -> KillResult {
        self.kills.borrow_mut().push(name.to_string());
        let env = RealEnv::new(self.sb.tmux(), None);
        kill_session_and_parent(&LibcOs, &env, pid, 3.0, name)
    }
    fn parent_closed(&self, name: &str) {
        self.closed.borrow_mut().push(name.to_string());
    }
    fn send_keys(&self, _: &str, _: &str) {
        panic!("send_keys çağrılmamalı")
    }
    fn release_quota(&self, _: &str) {}
    fn mark_started(&self, _: &str, _: &str, _: &str, _: &str, _: &str) {}
    fn forget_instance(&self, _: &str) {}
    fn commit_record(&self, _: &str) {}
    fn log(&self, _: &str) {}
    fn forget_roster_rows(&self, _: &str) {}
    fn sleep(&self, _: f64) {}
    fn registered(&self, _: &str) -> bool {
        false
    }
}

/// `_term_input` ret metni (Python `_err("tr", key, name=..)["error"]`).
fn said(key: &str, name: &str) -> String {
    let e = cops_ep_session::err_in("tr", key, &[("name", name)]);
    e.get("error").and_then(|v| v.as_str()).unwrap().to_string()
}

#[test]
fn stop_kills_only_the_exact_session() {
    let sb = Sandbox::new("stop");
    sb.new_session("foo", "sleep 300");
    sb.new_session("foobar", "sleep 300");
    let host = TestHost::live(&sb);
    let ops = RealAgentOps::new(&host, sb.tmux());
    assert_eq!(ops.stop("foo"), Ok(()));
    assert!(!sb.has("foo"), "tam adlı oturum kapanmalı");
    assert!(sb.has("foobar"), "ön ek komşusu YAŞAMALI");
    assert_eq!(*host.kills.borrow(), vec!["foo".to_string()]);
    assert_eq!(*host.closed.borrow(), vec!["foo".to_string()]);
}

#[test]
fn stop_without_exact_match_kills_nothing() {
    let sb = Sandbox::new("noexact");
    sb.new_session("foo", "sleep 300");
    sb.new_session("foobar", "sleep 300");
    let host = TestHost::live(&sb);
    let ops = RealAgentOps::new(&host, sb.tmux());
    // ön ek ve olmayan ad: tam eşleşme yok
    assert_eq!(
        ops.stop("fo"),
        Err(StopErr::Failed("no_exact_match".into()))
    );
    assert_eq!(
        ops.stop("fooba"),
        Err(StopErr::Failed("no_exact_match".into()))
    );
    assert_eq!(
        ops.stop("yok"),
        Err(StopErr::Failed("no_exact_match".into()))
    );
    assert_eq!(ops.stop(""), Err(StopErr::NotRunning));
    assert!(sb.has("foo") && sb.has("foobar"));
    assert!(host.kills.borrow().is_empty());
    assert!(host.closed.borrow().is_empty());
}

#[test]
fn stop_ambiguous_scan_kills_nothing() {
    let sb = Sandbox::new("ambig");
    sb.new_session("foo", "sleep 300");
    let pid = sb.pane_pid("foo");
    // aynı ad iki süreç: belirsiz, HİÇBİR şey öldürülmez
    let two = vec![proc_of("foo", pid), proc_of("foo", pid + 1)];
    let host = TestHost::scripted(&sb, vec![two]);
    let ops = RealAgentOps::new(&host, sb.tmux());
    assert_eq!(
        ops.stop("foo"),
        Err(StopErr::Failed("ambiguous_name".into()))
    );
    assert!(sb.has("foo"));
    assert!(host.kills.borrow().is_empty());
}

#[test]
fn stop_recheck_race_target_gone_kills_nothing() {
    let sb = Sandbox::new("race");
    sb.new_session("foo", "sleep 300");
    let pid = sb.pane_pid("foo");
    // ilk tarama hedefi görür; kilit içi yeniden çözümde hedef yok (yarış): kill YOK
    let host = TestHost::scripted(&sb, vec![vec![proc_of("foo", pid)], vec![]]);
    let ops = RealAgentOps::new(&host, sb.tmux());
    // `apply_stop` belirsizlik hatası (Python `_stop` gibi yerelleştirilmiş metin); kill YOK
    assert!(matches!(ops.stop("foo"), Err(StopErr::Failed(m)) if m.contains("foo")));
    assert!(sb.has("foo"), "yeniden çözülemeyen hedef öldürülmemeli");
    assert!(host.kills.borrow().is_empty());
    assert!(host.closed.borrow().is_empty());
}

#[test]
fn send_goes_to_exact_session_only_and_masked_pane_is_refused() {
    let sb = Sandbox::new("send");
    sb.new_session("open", "cat");
    sb.new_session("openbar", "cat");
    sb.new_session("secret", "sh -c 'stty -echo; echo ready-secret; sleep 300'");
    assert!(sb.wait_for("secret", |c| c.contains("ready-secret")));
    let host = TestHost::live(&sb);
    let ops = RealAgentOps::new(&host, sb.tmux());

    // normal pane: gider; yalnız tam adlı oturuma
    assert_eq!(ops.send("open", "merhaba-ajan"), Ok(()));
    assert!(sb.wait_for("open", |c| c.contains("merhaba-ajan")));
    assert!(!sb.capture("openbar").contains("merhaba-ajan"));

    // maskeli (parola istemi gibi: echo kapalı) pane: GÖNDERME
    assert_eq!(
        ops.send("secret", "parola-sizmamali"),
        Err(said("term_mask_blocked", "secret"))
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(!sb.capture("secret").contains("parola-sizmamali"));

    // olmayan ve ön ek adlar: reddedilir, hiçbir pane'e gitmez
    assert_eq!(ops.send("ope", "x-onek"), Err("no_exact_match".to_string()));
    assert_eq!(ops.send("yok", "x-yok"), Err("no_exact_match".to_string()));
    assert_eq!(ops.send("", "x-bos"), Err("no_exact_match".to_string()));
    std::thread::sleep(Duration::from_millis(300));
    for s in ["open", "openbar", "secret"] {
        let c = sb.capture(s);
        assert!(
            !c.contains("x-onek") && !c.contains("x-yok") && !c.contains("x-bos"),
            "{s}"
        );
    }
}

#[test]
fn send_refuses_open_dialog_and_non_tmux_pid() {
    let sb = Sandbox::new("dialog");
    sb.new_session("open", "cat");
    let host = TestHost::live(&sb);
    let ops = RealAgentOps::new(&host, sb.tmux()).with_open_dialog(|_| "question".into());
    assert_eq!(ops.send("open", "x-diyalog"), Err(said("question_open", "open")));
    // tmux dışı pid (bu test süreci): not_tmux_backed
    let me = TestHost::scripted(&sb, vec![vec![proc_of("open", std::process::id())]]);
    let ops2 = RealAgentOps::new(&me, sb.tmux());
    assert_eq!(ops2.send("open", "x-dis"), Err(said("not_tmux_backed", "open")));
    std::thread::sleep(Duration::from_millis(300));
    let c = sb.capture("open");
    assert!(!c.contains("x-diyalog") && !c.contains("x-dis"));
}
