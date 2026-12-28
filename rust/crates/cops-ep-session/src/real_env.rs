//! `kill::Env` gerçek uygulaması: tmux ve süreç taraması mevcut parçalara dayanır (kopya yok): `cops_tmux::Tmux`
//! (`is_tmux_backed`, `find_outer_bash_pids`, `kill_session`: hedef hep TAM ad `=ad`) ve `cops_procscan::find_sessions`
//! (`Session.bg_pid`). Yalnız `$(whoami)` süzgeçli süreçler görülür (ikisi de gerçek uid'e bağlı); `pkill` ve süreç ağacıyla öldürme YOK:
//! bu uygulama hiçbir sinyal göndermez, yalnız sorgular ve `tmux kill-session -t =ad` çalıştırır.
use crate::kill::Env;
use cops_procscan::{find_sessions, Config, CpuMode};
use cops_tmux::Tmux;

/// `kill_step` işaretleri için kanca (`diag_log("kill_step", name=, pid=, step=)`): çağıran `DiagLog`a bağlar. Varsayılan: yok.
pub type StepSink = Box<dyn Fn(&str, u32, &str) + Send + Sync>;

pub struct RealEnv {
    tmux: Tmux,
    /// `None` = `HOME` yok: `bg_pid` her zaman `None` (Python `find_sessions` karşılığı çağıranda devredilir).
    cfg: Option<Config>,
    step: Option<StepSink>,
}

impl RealEnv {
    /// Canlı filo: `tmux -L cops`, `$HOME`/durum dizininden tarama yapılandırması.
    pub fn live() -> Self {
        Self::new(Tmux::cops(), Config::from_env())
    }

    pub fn new(tmux: Tmux, cfg: Option<Config>) -> Self {
        RealEnv {
            tmux,
            cfg,
            step: None,
        }
    }

    pub fn with_step_sink(mut self, sink: StepSink) -> Self {
        self.step = Some(sink);
        self
    }
}

impl Env for RealEnv {
    /// `Session.bg_pid`: taramada `pid` sahibi satırın katlanmış arka plan süreci (yoksa `None`).
    fn bg_pid(&self, pid: u32) -> Option<u32> {
        let cfg = self.cfg.as_ref()?;
        find_sessions(cfg, CpuMode::Skip)
            .sessions
            .into_iter()
            .find(|s| s.pid == pid)
            .and_then(|s| s.bg_pid)
    }

    fn tmux_backed(&self, pid: u32) -> bool {
        self.tmux.is_tmux_backed(pid)
    }

    fn nested(&self, pid: u32, name: &str) -> bool {
        self.tmux.host_pane(pid, name).is_some()
    }

    fn outer_windows(&self, name: &str) -> Vec<(u32, f64)> {
        self.tmux.find_outer_bash_pids(name)
    }

    fn tmux_kill_session(&self, name: &str) {
        // En iyi çaba, idempotent: hata (oturum yok, ad hedeflenemez) yutulur.
        let _ = self.tmux.kill_session(name);
    }

    fn step(&self, name: &str, pid: u32, step: &str) {
        if let Some(f) = &self.step {
            f(name, pid, step);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    /// Özel soket + geçici `TMUX_TMPDIR`: gerçek `cops` soketine dokunmaz. Düşerken kendi sunucusunu kapatır.
    struct Sandbox {
        dir: tempfile::TempDir,
        socket: String,
        kids: Vec<Child>,
    }

    impl Sandbox {
        fn new(tag: &str) -> Self {
            let socket = format!("rsenv-{tag}-{}", std::process::id());
            Sandbox {
                dir: tempfile::tempdir().unwrap(),
                socket,
                kids: vec![],
            }
        }
        fn tmux(&self) -> Tmux {
            Tmux::with_socket(self.socket.clone()).tmpdir(self.dir.path())
        }
        fn env(&self) -> RealEnv {
            RealEnv::new(self.tmux(), None)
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
        fn new_session(&self, name: &str) {
            let o = self.cli(&["new-session", "-d", "-s", name, "sleep 300"]);
            assert!(o.status.success(), "{o:?}");
        }
        fn has(&self, name: &str) -> bool {
            self.cli(&["has-session", "-t", &format!("={name}")])
                .status
                .success()
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            // Yalnız KENDİ özel soketimizin sunucusu (sinyal yok, tmux komutu).
            let _ = self.cli(&["kill-server"]);
            for k in &mut self.kids {
                // Sahte süreçler kısa ömürlü (`sleep 2`): öldürmeden beklenir.
                let _ = k.wait();
            }
        }
    }

    #[test]
    fn kill_session_is_exact_and_idempotent() {
        let sb = Sandbox::new("kill");
        sb.new_session("foo");
        sb.new_session("foobar");
        let env = sb.env();
        env.tmux_kill_session("foo");
        assert!(!sb.has("foo"));
        assert!(sb.has("foobar"), "ön ek eşleşmesi komşu oturumu öldürdü");
        env.tmux_kill_session("foo"); // yok: hata yutulur
        env.tmux_kill_session("");
        assert!(sb.has("foobar"));
    }

    #[test]
    fn tmux_backed_follows_ancestors() {
        let sb = Sandbox::new("anc");
        sb.new_session("s1");
        let out = sb.cli(&["list-panes", "-t", "=s1", "-F", "#{pane_pid}"]);
        let pane: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        let env = sb.env();
        // Pane kabuğunun atası bu soketin tmux sunucusu.
        let t0 = Instant::now();
        while !env.tmux_backed(pane) && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(env.tmux_backed(pane));
        // Bu test sürecinin atası başka soketin tmux'u olamaz; başka soketle sorgu da false.
        let other = RealEnv::new(
            Tmux::with_socket("rsenv-other-x").tmpdir(sb.dir.path()),
            None,
        );
        assert!(!other.tmux_backed(pane));
        assert!(!env.tmux_backed(u32::MAX - 1));
    }

    #[test]
    fn outer_windows_fallback_scan_matches_exact_name_only() {
        let mut sb = Sandbox::new("outer");
        // `sleep; true` iki komut: bash exec ile `sleep`e dönüşmez, cmdline `bash -c <betik>` kalır.
        let spawn = |script: &str| {
            Command::new("bash")
                .args(["-c", script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        };
        let mine = spawn("sleep 2; true # attach-session -t =rsenvwin:;");
        let other = spawn("sleep 2; true # attach-session -t =rsenvwin2:;");
        let (mine_pid, other_pid) = (mine.id(), other.id());
        sb.kids.push(mine);
        sb.kids.push(other);
        std::thread::sleep(Duration::from_millis(200));
        let got = sb.env().outer_windows("rsenvwin");
        assert!(
            got.iter().any(|(p, ct)| *p == mine_pid && *ct > 0.0),
            "{got:?}"
        );
        assert!(!got.iter().any(|(p, _)| *p == other_pid), "{got:?}");
        assert!(sb.env().outer_windows("").is_empty());
    }

    /// 22 Ara: Rust kapatma yolu dış pencereyi HİÇ kapatamıyordu (RealEnv epoch saniye, LibcOs ham starttime tick verdi,
    /// `kill_if_same` `==` ile karşılaştırınca hiç tutmadı). Sahte Env birim hatasını gizlerdi: GERÇEK RealEnv + LibcOs.
    #[test]
    fn real_kill_path_closes_the_outer_window() {
        use crate::kill::{kill_session_and_parent, LibcOs};
        let sb = Sandbox::new("closewin");
        sb.new_session("win");
        let out = sb.cli(&["list-panes", "-t", "=win", "-F", "#{pane_pid}"]);
        let pane: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        let mut window = Command::new("bash")
            .args(["-c", "sleep 60; true # attach-session -t =win:;"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let env = sb.env();
        assert!(env
            .outer_windows("win")
            .iter()
            .any(|(p, _)| *p == window.id()));
        kill_session_and_parent(&LibcOs, &env, pane, 3.0, "win");
        let t0 = Instant::now();
        let mut gone = false;
        while t0.elapsed() < Duration::from_secs(5) {
            if window.try_wait().unwrap().is_some() {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !gone {
            // yalniz testin kendi baslattigi cocuk
            #[allow(clippy::disallowed_methods)]
            let _ = window.kill();
        }
        let _ = window.wait();
        assert!(gone, "dış pencere (bash) kapatılmadı");
    }

    #[test]
    fn bg_pid_none_without_config_or_unknown_pid() {
        let sb = Sandbox::new("bg");
        assert_eq!(sb.env().bg_pid(std::process::id()), None);
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::for_dirs(dir.path(), dir.path());
        let env = RealEnv::new(sb.tmux(), Some(cfg));
        assert_eq!(env.bg_pid(u32::MAX - 1), None);
    }

    #[test]
    fn step_sink_receives_calls() {
        use std::sync::{Arc, Mutex};
        let log: Arc<Mutex<Vec<(String, u32, String)>>> = Arc::default();
        let l2 = log.clone();
        let sb = Sandbox::new("step");
        let env = sb.env().with_step_sink(Box::new(move |n, p, s| {
            l2.lock().unwrap().push((n.into(), p, s.into()))
        }));
        env.step("a", 7, "done");
        assert_eq!(
            *log.lock().unwrap(),
            vec![("a".to_string(), 7, "done".to_string())]
        );
        sb.env().step("a", 7, "done"); // kancasız: sessiz
    }
}
