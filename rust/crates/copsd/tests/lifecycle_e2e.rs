//! Yaşam döngüsü uçları uçtan uca: GERÇEK `copsd` ikilisi, `POST /api/close|retire|reactivate` (`session_hook`, anahtar
//! `front_session_lifecycle`). Yalıtım `c5bc_e2e.rs` ile aynı: geçici durum dizini/HOME, özel tmux soketi (`cops-test-<pid>`),
//! penceresiz (gnome-terminal PATH'te YOK), nöbetçi wmctrl/xdotool, sahte CLI `shell`; öldürme yalnız copsd'nin kendi uçları,
//! kalanı Drop'ta KENDİ soketimizin `kill-server`ı. Canlı filoya, `-L cops` soketine, gerçek `~/.claude`a dokunulmaz.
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

fn tsv_line(root: &Path, file: &str, name: &str) -> String {
    std::fs::read_to_string(root.join(file))
        .unwrap_or_default()
        .lines()
        .find(|l| l.trim_start_matches('#').trim_start().starts_with(name))
        .unwrap_or("")
        .to_string()
}

#[test]
fn real_binary_close_retire_reactivate_headless_shell() {
    let id = std::process::id();
    let root = std::env::temp_dir().join(format!("copsd-life-{id}"));
    let _ = std::fs::remove_dir_all(&root);
    let sb = Sandbox {
        root: root.clone(),
        socket: format!("cops-test-{id}"),
    };
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::create_dir_all(root.join("repo/py/webui/dist")).unwrap();
    std::fs::write(
        root.join("repo/py/webui/dist/index.html"),
        "<html>e2e</html>",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("repo/py/claudeops/data")).unwrap();
    std::fs::write(root.join("repo/py/claudeops/data/tmux.conf"), "").unwrap();
    let proj_dir = root.join("proj");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let tok = root.join("web.token");
    std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(root.join(copsd::registry_hook::ACTIVATION_FILE), "").unwrap();
    let bin = make_bin(&root);
    let fx = Fx { sb, bin, proj_dir };
    let proj = format!("lifee2e{id}x");

    // ---- Aşama A: lifecycle dosyası YOK: close/retire/reactivate Python'a (502) ----
    {
        let (_p, port) = launch(&fx);
        let body = format!(
            r#"{{"name":"{proj}","cwd":"{}","cli":"shell","model":"m1"}}"#,
            fx.proj_dir.display()
        );
        let (st, _, b) = post(port, "/api/register", &body);
        assert!(st == 200 && b.contains(r#""ok": true"#), "{st} {b}");
        for path in ["/api/close", "/api/retire", "/api/reactivate"] {
            let (st, _, _) = post(port, path, &format!(r#"{{"name":"{proj}"}}"#));
            assert_eq!(st, 502, "anahtar yok: {path} Python'da");
        }
        assert!(
            !tsv_line(&root, "models.tsv", &proj).starts_with('#'),
            "kayıt değişmemeli"
        );
    }

    // ---- Aşama B: üç anahtar da var ----
    for f in [
        copsd::session_hook::OPEN_ACTIVATION_FILE,
        copsd::session_hook::CLOSE_ACTIVATION_FILE,
        copsd::session_hook::LIFECYCLE_ACTIVATION_FILE,
    ] {
        std::fs::write(root.join(f), "").unwrap();
    }
    let (_p, port) = launch(&fx);
    let served_by_rust = |head: &str| !head.contains("x-cops-served: python");

    // kimliksiz 401, ad yok 400, tanımsız ad, uzak host Python'a
    for path in ["/api/close", "/api/retire", "/api/reactivate"] {
        let (st, _, _) = post_t(port, path, false, &format!(r#"{{"name":"{proj}"}}"#), 20);
        assert_eq!(st, 401, "kimliksiz {path}");
        let (st, _, b) = post(port, path, r#"{"name":"  "}"#);
        assert!(st == 400 && b.contains("name_required"), "{path} {st} {b}");
        let (st, head, b) = post(port, path, r#"{"name":"yok-boyle-proje"}"#);
        assert!(st == 200 && served_by_rust(&head), "{path} {st} {head}");
        assert_eq!(json(&b)["ok"], false, "{path}: {b}");
        let (st, _, _) = post(port, path, &format!(r#"{{"name":"{proj}","host":"far"}}"#));
        assert_eq!(st, 502, "uzak host {path} Python'da");
    }

    // süreçsiz close: yalnız models.tsv `#`, roster aktif
    let (st, head, b) = post(port, "/api/close", &format!(r#"{{"name":"{proj}"}}"#));
    assert!(
        st == 200 && served_by_rust(&head) && json(&b)["ok"] == true,
        "{st} {head} {b}"
    );
    assert!(tsv_line(&root, "models.tsv", &proj).starts_with('#'));
    assert!(!tsv_line(&root, "roster.tsv", &proj).starts_with('#'));
    let (_, _, b) = post(port, "/api/close", &format!(r#"{{"name":"{proj}"}}"#));
    assert!(b.contains("already_closed"), "{b}");

    // reactivate: kapalı proje yeniden açılır (iki TSV `#` yok + oturum)
    let (st, head, b) = post(port, "/api/reactivate", &format!(r#"{{"name":"{proj}"}}"#));
    assert!(
        st == 200 && served_by_rust(&head) && json(&b)["ok"] == true,
        "{st} {head} {b}"
    );
    assert!(!tsv_line(&root, "models.tsv", &proj).starts_with('#'));
    assert!(fx.sb.has_session(&proj), "reactivate oturum açmalı: {b}");
    let pane = fx.sb.pane_pid(&proj).expect("pane pid");
    let (_, _, b) = post(port, "/api/reactivate", &format!(r#"{{"name":"{proj}"}}"#));
    assert!(b.contains("already_active"), "{b}");

    // çalışan oturumla close: süreç ölür, models.tsv `#`
    let (st, _, b) = post(port, "/api/close", &format!(r#"{{"name":"{proj}"}}"#));
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    until("close: tmux oturumu kapanmalı", 20, || {
        !fx.sb.has_session(&proj)
    });
    until("close: pane süreci ölmeli", 20, || {
        cmdline(pane).is_none_or(|c| !c.starts_with("claudeops-shell"))
    });
    assert!(tsv_line(&root, "models.tsv", &proj).starts_with('#'));
    // kapalı projede retire serbest: iki TSV `#`
    let (_, _, b) = post(port, "/api/reactivate", &format!(r#"{{"name":"{proj}"}}"#));
    assert_eq!(json(&b)["ok"], true, "{b}");
    assert!(fx.sb.has_session(&proj));

    // çalışan oturumla retire: süreç ölür, iki TSV `#`; tekrar retire already_retired; close retired_needs_reactivate
    let (st, head, b) = post(port, "/api/retire", &format!(r#"{{"name":"{proj}"}}"#));
    assert!(
        st == 200 && served_by_rust(&head) && json(&b)["ok"] == true,
        "{st} {head} {b}"
    );
    until("retire: tmux oturumu kapanmalı", 20, || {
        !fx.sb.has_session(&proj)
    });
    assert!(tsv_line(&root, "models.tsv", &proj).starts_with('#'));
    assert!(tsv_line(&root, "roster.tsv", &proj).starts_with('#'));
    let (_, _, b) = post(port, "/api/retire", &format!(r#"{{"name":"{proj}"}}"#));
    assert!(b.contains("already_retired"), "{b}");
    let (_, _, b) = post(port, "/api/close", &format!(r#"{{"name":"{proj}"}}"#));
    assert!(b.contains("retired_needs_reactivate"), "{b}");

    // reactivate emekliyi geri getirir ve açar; sonra temizlik (exact stop)
    let (_, _, b) = post(port, "/api/reactivate", &format!(r#"{{"name":"{proj}"}}"#));
    assert_eq!(json(&b)["ok"], true, "{b}");
    assert!(!tsv_line(&root, "roster.tsv", &proj).starts_with('#'));
    assert!(fx.sb.has_session(&proj));
    let (st, _, b) = post(
        port,
        "/api/stop",
        &format!(r#"{{"name":"{proj}","exact":true}}"#),
    );
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    until("temizlik: oturum kapanmalı", 20, || {
        !fx.sb.has_session(&proj)
    });

    for b in ["wmctrl", "xdotool"] {
        assert!(!root.join(format!("TRACE-{b}")).exists(), "{b} çağrıldı");
    }
    assert!(
        fx.sb.sessions().is_empty(),
        "kalıntı: {:?}",
        fx.sb.sessions()
    );
}
