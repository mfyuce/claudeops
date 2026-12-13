//! C5b/C5c uçtan uca: GERÇEK `copsd` ikilisi, `POST /api/start|new-chat|adopt|stop` (`session_hook`).
//!
//! YALITIM (canlı filoya ve masaüstüne DOKUNULMAZ):
//! - durum dizini, HOME, tmux soket dizini (`TMUX_TMPDIR`) geçici ve süreç kimlikli; tmux soketi `cops-test-<pid>`
//!   (canlı `-L cops` değil), loopback portu rastgele, upstream kapalı port (Python'a giden istek 502 olur);
//! - copsd `env_clear` ile başlar: `DISPLAY`, `TMUX`, `CLAUDEOPS_*` hiç geçmez;
//! - copsd'nin `PATH`i yalnız geçici `bin/` dizinidir: içinde `tmux` ve `bash` bağları var, `gnome-terminal` YOK. Bu
//!   yüzden spawn `gnome-terminal`ı bulamaz ve doğrudan penceresiz tmux'a düşer (`spawn_no_gnome_terminal`); hiçbir
//!   pencere açılamaz. `wmctrl`/`xdotool` yerine, çağrılırsa bir dosyaya iz bırakan ve başarısız dönen nöbetçi betikler
//!   konur; testin sonunda iz dosyalarının YOKLUĞU denetlenir;
//! - sahte CLI: proje `cli=shell` ile kaydedilir; çalışan şey gerçek `claude`/`codex`/`agy` değil, `exec -a
//!   claudeops-shell bash` (procscan bunu `COPS_NAME` ortamından adlandırır);
//! - öldürme yalnız copsd'nin `/api/stop` (exact) yolu; kalanı Drop'ta KENDİ özel soketimizin `tmux kill-server`ı
//!   ve geçici dizinin silinmesi. `pkill`/`killall`/elle PID öldürme YOK.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{spawn_listening, Proc, CLOSED_PORT};

const TOKEN: &str = "c5bc-e2e-tok-NOT-REAL";

/// Geçici kök + özel tmux soketi. Düşerken (test panik etse de) yalnız KENDİ soketimizin sunucusunu kapatır ve dizini siler.
struct Sandbox {
    root: PathBuf,
    socket: String,
}

impl Sandbox {
    /// `tmux -L <özel soket> ...` (TMUX_TMPDIR geçici; canlı sokete ulaşamaz).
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

    fn has_session(&self, name: &str) -> bool {
        self.tmux(&["has-session", "-t", &format!("={name}")])
            .status
            .success()
    }

    /// Oturumun pane kabuğunun pid'i (yoksa None).
    fn pane_pid(&self, name: &str) -> Option<u32> {
        let o = self.tmux(&["list-panes", "-t", &format!("={name}"), "-F", "#{pane_pid}"]);
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .and_then(|l| l.trim().parse().ok())
    }

    fn sessions(&self) -> Vec<String> {
        let o = self.tmux(&["list-sessions", "-F", "#{session_name}"]);
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(String::from)
            .collect()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Yalnız özel soketimizin sunucusu (sinyal yok); sonra geçici dizin.
        let _ = self.tmux(&["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `PATH`ten tam yolu çözer (bağ hedefi için).
fn which(bin: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{bin} PATH'te yok"))
}

/// Geçici `bin/`: `tmux` + `bash` bağları ve (çağrılırsa iz bırakan, başarısız dönen) `wmctrl`/`xdotool` nöbetçileri.
/// `gnome-terminal` bilerek YOK.
fn make_bin(root: &Path) -> PathBuf {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for b in ["tmux", "bash"] {
        std::os::unix::fs::symlink(which(b), bin.join(b)).unwrap();
    }
    for b in ["wmctrl", "xdotool"] {
        let p = bin.join(b);
        let trace = root.join(format!("TRACE-{b}"));
        std::fs::write(
            &p,
            format!(
                "#!/bin/sh\necho \"$0 $*\" >> '{}'\nexit 1\n",
                trace.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

fn post_t(port: u16, path: &str, auth: bool, body: &str, secs: u64) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(secs))).unwrap();
    let a = if auth {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    write!(
        s,
        "POST {path} HTTP/1.1\r\nHost: x\r\n{a}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let status = out
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let (head, rest) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    (status, head.to_lowercase(), rest.to_string())
}

/// Kimlikli POST; start/stop birkaç on sn sürebilir (açılış beklemesi, SIGTERM + 10 sn).
fn post(port: u16, path: &str, body: &str) -> (u16, String, String) {
    post_t(port, path, true, body, 90)
}

fn json(b: &str) -> serde_json::Value {
    serde_json::from_str(b).unwrap_or_else(|e| panic!("JSON değil ({e}): {b}"))
}

fn until(what: &str, secs: u64, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(secs), "{what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Pid'in komut satırı (yoksa None).
fn cmdline(pid: u32) -> Option<String> {
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .ok()
        .map(|b| String::from_utf8_lossy(&b).replace('\0', " "))
}

struct Fx {
    sb: Sandbox,
    bin: PathBuf,
    proj_dir: PathBuf,
}

/// copsd'yi başlatır (önceki varsa çağıran düşürmüş olmalı). `env_clear`: DISPLAY/TMUX/CLAUDEOPS_* geçmez.
fn launch(fx: &Fx) -> (Proc, u16) {
    spawn_listening(|port| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_copsd"));
        c.args([
            "--listen",
            &format!("127.0.0.1:{port}"),
            "--upstream",
            &format!("127.0.0.1:{CLOSED_PORT}"),
            "--tmux-socket",
            &fx.sb.socket,
        ])
        .arg("--state-dir")
        .arg(&fx.sb.root)
        .arg("--dist")
        .arg(fx.sb.root.join("repo/py/webui/dist"))
        .env_clear()
        .env("PATH", &fx.bin)
        .env("HOME", fx.sb.root.join("home"))
        .env("TMUX_TMPDIR", &fx.sb.root)
        .stderr(Stdio::piped());
        c
    })
}

#[test]
fn real_binary_start_newchat_adopt_stop_headless_shell() {
    let id = std::process::id();
    let root = std::env::temp_dir().join(format!("copsd-c5bc-{id}"));
    let _ = std::fs::remove_dir_all(&root);
    let sb = Sandbox {
        root: root.clone(),
        socket: format!("cops-test-{id}"),
    };
    // kökün Drop'u (tmux kill-server + silme) her çıkışta çalışsın
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::create_dir_all(root.join("repo/py/webui/dist")).unwrap();
    std::fs::write(
        root.join("repo/py/webui/dist/index.html"),
        "<html>e2e</html>",
    )
    .unwrap();
    // tmux -f dosyası (boş; gerçek tmux.conf kullanılmaz)
    std::fs::create_dir_all(root.join("repo/py/claudeops/data")).unwrap();
    std::fs::write(root.join("repo/py/claudeops/data/tmux.conf"), "").unwrap();
    let proj_dir = root.join("proj");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let tok = root.join("web.token");
    std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    // kayıt ucu Rust'ta olsun (roster'a proje yazmak için); oturum uçları HENÜZ kapalı
    std::fs::write(root.join(copsd::registry_hook::ACTIVATION_FILE), "").unwrap();
    let bin = make_bin(&root);
    let fx = Fx { sb, bin, proj_dir };
    assert!(
        !fx.bin.join("gnome-terminal").exists(),
        "gnome-terminal PATH'te olmamalı"
    );

    let proj = format!("c5bce2e{id}x");
    // gerçek bir oturumla çakışmama (ad süreç kimlikli; yine de canlı soketsiz denetim yalnız özel soketimizde)
    assert!(fx.sb.sessions().is_empty());

    // ---- Aşama A: oturum etkinleştirme dosyaları YOK ----
    {
        let (_p, port) = launch(&fx);
        // Rust'ın kaydetmediği yol: kimlik denetimini Python yapar, vekil olduğu gibi iletir (kapalı upstream: 502)
        let (st, _, _) = post_t(port, "/api/start", false, r#"{"name":"x"}"#, 20);
        assert_eq!(st, 502, "kayıtsız yol kimliksiz de Python'a gider");
        let body = format!(
            r#"{{"name":"{proj}","cwd":"{}","cli":"shell","model":"m1"}}"#,
            fx.proj_dir.display()
        );
        let (st, head, b) = post(port, "/api/register", &body);
        assert!(
            st == 200 && !head.contains("x-cops-served: python") && b.contains(r#""ok": true"#),
            "{st} {head} {b}"
        );
        // dosya yokken /api/start Python'a gider (kapalı upstream: 502), süreç AÇILMAZ
        let (st, head, _) = post(port, "/api/start", &format!(r#"{{"name":"{proj}"}}"#));
        assert_eq!(st, 502, "etkinleştirme dosyası yok: {head}");
        std::thread::sleep(Duration::from_millis(500));
        assert!(!fx.sb.has_session(&proj), "oturum açılmamalıydı");
        assert!(fx.sb.sessions().is_empty());
    } // copsd düşer (Proc::drop yalnız kendi çocuğunu sonlandırır)

    // ---- Aşama B: iki dosya da var ----
    std::fs::write(root.join(copsd::session_hook::OPEN_ACTIVATION_FILE), "").unwrap();
    std::fs::write(root.join(copsd::session_hook::CLOSE_ACTIVATION_FILE), "").unwrap();
    let (mut p, port) = launch(&fx);
    let hup = || {
        assert!(Command::new("kill")
            .args(["-HUP", &p.0.id().to_string()])
            .status()
            .unwrap()
            .success());
    };

    // 1. kimliksiz: Rust'ın kayıtlı yollarında 401, hiçbir şey açılmaz
    for path in ["/api/start", "/api/new-chat", "/api/adopt", "/api/stop"] {
        let (st, _, _) = post_t(
            port,
            path,
            false,
            &format!(r#"{{"name":"{proj}","base":"{proj}","exact":true}}"#),
            20,
        );
        assert_eq!(st, 401, "kimliksiz {path}");
    }
    assert!(fx.sb.sessions().is_empty());

    // 2. start: Rust cevaplar, tmux oturumu özel soketimizde
    let start = |extra: &str| {
        post(
            port,
            "/api/start",
            &format!(r#"{{"name":"{proj}"{extra}}}"#),
        )
    };
    let (st, head, b) = start("");
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    assert_eq!(json(&b)["ok"], true, "{b}");
    assert!(fx.sb.has_session(&proj), "tmux oturumu yok: {b}");
    let pane = fx.sb.pane_pid(&proj).expect("pane pid");
    assert!(
        fx.sb.sessions() == vec![proj.clone()],
        "yalnız bizim oturum: {:?}",
        fx.sb.sessions()
    );
    // gerçekten sahte CLI (gerçek claude/codex/agy değil): argv[0] claudeops-shell
    until("pane süreci claudeops-shell olmalı", 10, || {
        cmdline(pane).is_some_and(|c| c.starts_with("claudeops-shell"))
    });

    // 3. aynı adı yeniden start
    let (st, _, b) = start("");
    assert!(st == 200 && b.contains("already_running"), "{st} {b}");

    // 4a. exact/force olmayan stop, ho:true, uzak host: Python'a (502), oturum yaşar
    let (st, _, b) = post(port, "/api/stop", &format!(r#"{{"name":"{proj}"}}"#));
    assert_eq!(st, 502, "düz stop Python'da: {b}");
    let (st, _, _) = post(
        port,
        "/api/stop",
        &format!(r#"{{"name":"{proj}","exact":true,"ho":true}}"#),
    );
    assert_eq!(st, 502, "ho:true Python'da");
    let (st, _, _) = post(
        port,
        "/api/stop",
        &format!(r#"{{"name":"{proj}","exact":true,"host":"far"}}"#),
    );
    assert_eq!(st, 502, "uzak host Python'da");
    assert!(fx.sb.has_session(&proj), "502 yollarında oturum ölmemeli");
    assert!(cmdline(pane).is_some());

    // 4b. exact stop: Rust, süreç ve tmux oturumu gider
    let (st, head, b) = post(
        port,
        "/api/stop",
        &format!(r#"{{"name":"{proj}","exact":true}}"#),
    );
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    assert_eq!(json(&b)["ok"], true, "{b}");
    until("tmux oturumu kapanmalı", 20, || !fx.sb.has_session(&proj));
    until("pane süreci ölmeli", 20, || {
        cmdline(pane).is_none_or(|c| !c.starts_with("claudeops-shell"))
    });

    // 4c. ucli ve dolu cli_opts: Python'a (502), hiçbir şey açılmaz
    let (st, _, _) = start(r#","cli":"ucli""#);
    assert_eq!(st, 502, "ucli Python'da");
    let (st, _, _) = start(r#","cli_opts":{"service":"a"}"#);
    assert_eq!(st, 502, "dolu cli_opts Python'da");
    std::thread::sleep(Duration::from_millis(500));
    assert!(!fx.sb.has_session(&proj));
    assert!(fx.sb.sessions().is_empty());

    // 5. new-chat: base boş -> 400 base_required
    let (st, _, b) = post(port, "/api/new-chat", r#"{"base":""}"#);
    assert!(st == 400 && b.contains("base_required"), "{st} {b}");
    // base ile: yeni oturum açılır
    let (st, head, b) = post(port, "/api/new-chat", &format!(r#"{{"base":"{proj}"}}"#));
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    let j = json(&b);
    assert_eq!(j["ok"], true, "{b}");
    let chat = j["name"].as_str().expect("name alanı").to_string();
    assert!(chat != proj && chat.starts_with("c5bce2e"), "{chat}");
    assert!(fx.sb.has_session(&chat), "new-chat oturumu yok: {b}");
    // kapat (exact)
    let (st, _, b) = post(
        port,
        "/api/stop",
        &format!(r#"{{"name":"{chat}","exact":true}}"#),
    );
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    until("new-chat oturumu kapanmalı", 20, || {
        !fx.sb.has_session(&chat)
    });

    // 6. adopt: çalışan oturumu başka adla devral
    let (st, _, b) = start("");
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    let new_name = format!("c5bce2e{id}adopted");
    let (st, head, b) = post(
        port,
        "/api/adopt",
        &format!(r#"{{"name":"{proj}","new_name":"{new_name}"}}"#),
    );
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "adopt {st} {head} {b}"
    );
    assert_eq!(json(&b)["ok"], true, "adopt: {b}");
    assert!(!fx.sb.has_session(&proj), "eski oturum ölmeliydi");
    assert!(fx.sb.has_session(&new_name), "yeni oturum açılmalıydı: {b}");
    let (st, _, b) = post(
        port,
        "/api/stop",
        &format!(r#"{{"name":"{new_name}","exact":true}}"#),
    );
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    until("devralınan oturum kapanmalı", 20, || {
        !fx.sb.has_session(&new_name)
    });

    // 7. geri dönüş: front_force_proxy + SIGHUP -> start/stop Python'a (502); liste silinince Rust
    let list = root.join("front_force_proxy");
    std::fs::write(&list, "/api/start\n/api/stop\n").unwrap();
    hup();
    until("force_proxy uygulanmadı", 20, || {
        post_t(
            port,
            "/api/start",
            true,
            &format!(r#"{{"name":"{proj}"}}"#),
            30,
        )
        .0 == 502
    });
    let (st, _, _) = post(
        port,
        "/api/stop",
        &format!(r#"{{"name":"{proj}","exact":true}}"#),
    );
    assert_eq!(st, 502);
    assert!(
        fx.sb.sessions().is_empty(),
        "force_proxy iken oturum açılmamalı"
    );
    std::fs::remove_file(&list).unwrap();
    hup();
    until("force_proxy geri alınmadı", 20, || {
        post(
            port,
            "/api/stop",
            &format!(r#"{{"name":"{proj}","exact":true}}"#),
        )
        .0 == 200
    });
    assert!(
        p.0.try_wait().is_ok_and(|s| s.is_none()),
        "SIGHUP süreci öldürmemeli"
    );

    // Pencere kanıtı: nöbetçi wmctrl/xdotool HİÇ çağrılmadı; gnome-terminal PATH'te zaten yok
    for b in ["wmctrl", "xdotool"] {
        assert!(
            !root.join(format!("TRACE-{b}")).exists(),
            "{b} çağrıldı: pencere denemesi var"
        );
    }
    assert!(
        fx.sb.sessions().is_empty(),
        "kalıntı oturum: {:?}",
        fx.sb.sessions()
    );
}
