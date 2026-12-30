//! Eksik ikiz uçlar (dilim twins-1) uçtan uca: GERÇEK `copsd` ikilisi; her uç kendi anahtar dosyasıyla. Yalıtım: geçici durum
//! dizini/HOME, özel tmux soketi, `PATH`te yalnız sahte `loginctl|gnome-terminal|wmctrl|xdotool` (gerçek pencere AÇILMAZ,
//! gerçek oturuma dokunulmaz). `restart-gt` bu dosyada HİÇ açılmaz ve çağrılmaz (gerçek `gnome-terminal-server`i öldürürdü).
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

mod common;
use common::{spawn_listening, Proc, CLOSED_PORT};

const TOKEN: &str = "twins-e2e-tok-NOT-REAL";

/// Geçici kök + özel tmux soketi. Düşerken yalnız KENDİ soketimizin sunucusu kapanır ve dizin silinir.
struct Sandbox {
    root: PathBuf,
    socket: String,
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let id = std::process::id();
        let root = std::env::temp_dir().join(format!("copsd-twins-{tag}-{id}"));
        let _ = std::fs::remove_dir_all(&root);
        for d in [
            "home",
            "bin",
            "repo/py/webui/dist",
            "repo/py/claudeops/data",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("repo/py/webui/dist/index.html"), "<html></html>").unwrap();
        std::fs::write(root.join("repo/py/claudeops/data/tmux.conf"), "").unwrap();
        let tok = root.join("web.token");
        std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
        std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
        for b in ["tmux", "bash"] {
            std::os::unix::fs::symlink(which(b), root.join("bin").join(b)).unwrap();
        }
        Sandbox {
            root,
            socket: format!("cops-test-twins-{tag}-{id}"),
        }
    }

    /// `bin/<ad>` sahte komutu (`/bin/sh` gövdesi).
    fn stub(&self, name: &str, body: &str) {
        let p = self.root.join("bin").join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn switch(&self, file: &str) {
        std::fs::write(self.root.join(file), "").unwrap();
    }

    fn launch(&self) -> (Proc, u16) {
        spawn_listening(|port| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_copsd"));
            c.args([
                "--listen",
                &format!("127.0.0.1:{port}"),
                "--upstream",
                &format!("127.0.0.1:{CLOSED_PORT}"),
                "--tmux-socket",
                &self.socket,
            ])
            .arg("--state-dir")
            .arg(&self.root)
            .arg("--dist")
            .arg(self.root.join("repo/py/webui/dist"))
            .env_clear()
            .env("PATH", self.root.join("bin"))
            .env("HOME", self.root.join("home"))
            // var olmayan ekran: X soketi sorgulanmaz, hiçbir araç gerçek masaüstüne bağlanamaz
            .env("DISPLAY", "invalid.test:0")
            .env("TMUX_TMPDIR", &self.root)
            .stderr(Stdio::piped());
            c
        })
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = Command::new("tmux")
            .args(["-L", &self.socket, "kill-server"])
            .env_remove("TMUX")
            .env("TMUX_TMPDIR", &self.root)
            .output();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn which(bin: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d: PathBuf| d.join(bin))
        .find(|p: &PathBuf| Path::is_file(p))
        .unwrap_or_else(|| panic!("{bin} PATH'te yok"))
}

/// `(durum, başlıklar küçük harf, gövde)`.
fn http(port: u16, method: &str, path: &str, auth: bool, body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let a = if auth {
        format!("Authorization: Bearer {TOKEN}\r\n")
    } else {
        String::new()
    };
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: x\r\n{a}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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

fn json(b: &str) -> serde_json::Value {
    serde_json::from_str(b).unwrap_or_else(|e| panic!("JSON değil ({e}): {b}"))
}

#[test]
fn session_graphical_get_is_switched_and_reads_only() {
    let sb = Sandbox::new("gfx");
    let user = cops_ep_session::graphical::current_user();
    let trace = sb.root.join("TRACE-loginctl");
    sb.stub(
        "loginctl",
        &format!(
            "echo \"$*\" >> '{}'\ncase \"$*\" in\n*list-sessions*) echo '7 1000 {user} seat0';;\n\
             *show-session*) printf 'Active=yes\\nLockedHint=no\\nType=x11\\nState=active\\n';;\nesac",
            trace.display()
        ),
    );
    const P: &str = "/api/session/graphical";
    {
        let (_p, port) = sb.launch();
        assert_eq!(http(port, "GET", P, true, "").0, 502, "anahtar yok: Python");
    }
    // POST anahtarı GET'i açmaz
    sb.switch(copsd::session_hook::GRAPHICAL_ACTIVATION_FILE);
    {
        let (_p, port) = sb.launch();
        assert_eq!(
            http(port, "GET", P, true, "").0,
            502,
            "POST anahtarı GET'i açmaz"
        );
    }
    assert!(!trace.exists());
    sb.switch(copsd::graphical_get::ACTIVATION_FILE);
    let (_p, port) = sb.launch();
    assert_eq!(http(port, "GET", P, false, "").0, 401);
    let (st, _, b) = http(port, "GET", P, true, "");
    assert_eq!(st, 200, "{b}");
    let v = json(&b);
    assert_eq!(v["ok"], true, "{b}");
    assert_eq!(v["own"]["id"], "7", "{b}");
    assert_eq!(v["own"]["locked"], false, "{b}");
    assert_eq!(
        http(port, "GET", &format!("{P}?host=uzak"), true, "").0,
        502
    );
    let calls = std::fs::read_to_string(&trace).unwrap();
    assert!(
        calls
            .lines()
            .all(|l| l.contains("list-sessions") || l.contains("show-session")),
        "yalnız okuma: {calls}"
    );
}

/// Sahte CLI `shell` oturumunu `/api/start` ile açar (pencere sahtesi henüz YOK: `tmux`e düşer), sonra sahte
/// `gnome-terminal` konur.
fn start_shell(sb: &Sandbox, port: u16, name: &str) {
    let proj = sb.root.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let body = format!(
        r#"{{"name":"{name}","cwd":"{}","cli":"shell","model":"m1"}}"#,
        proj.display()
    );
    let (st, _, b) = http(port, "POST", "/api/register", true, &body);
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    let (st, _, b) = http(
        port,
        "POST",
        "/api/start",
        true,
        &format!(r#"{{"name":"{name}"}}"#),
    );
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
}

fn until(what: &str, f: impl Fn() -> bool) {
    let t = std::time::Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn open_window_is_switched_and_launches_only_the_fake_terminal() {
    const P: &str = "/api/term/open-window";
    let sb = Sandbox::new("open");
    sb.switch(copsd::registry_hook::ACTIVATION_FILE);
    sb.switch(copsd::session_hook::OPEN_ACTIVATION_FILE);
    let name = format!("tw{}o", std::process::id());
    let body = format!(r#"{{"name":"{name}"}}"#);
    let (p, port) = sb.launch();
    start_shell(&sb, port, &name);
    assert_eq!(
        http(port, "POST", P, true, &body).0,
        502,
        "anahtar yok: Python"
    );
    drop(p);
    let trace = sb.root.join("TRACE-gt");
    sb.stub(
        "gnome-terminal",
        &format!("printf '%s\\n' \"$@\" >> '{}'", trace.display()),
    );
    sb.switch(cops_ep_term::window::ACTIVATION_FILE);
    let (_p, port) = sb.launch();
    assert!(!trace.exists(), "açılışta pencere yok");
    assert_eq!(http(port, "POST", P, false, &body).0, 401);
    let (st, _, b) = http(port, "POST", P, true, r#"{"name":"yok-boyle"}"#);
    assert!(st == 200 && json(&b)["code"] == "not_running", "{st} {b}");
    assert!(!trace.exists());
    let (st, _, b) = http(port, "POST", P, true, &body);
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    until("sahte terminal çağrılmalı", || {
        std::fs::read_to_string(&trace).is_ok_and(|t| t.contains("attach-session"))
    });
    let t = std::fs::read_to_string(&trace).unwrap();
    assert!(t.contains(&format!("={name}:")), "{t}");
    assert!(
        t.contains(&sb.root.join("proj").display().to_string()),
        "{t}"
    );
    assert!(t.contains(&sb.socket), "özel soket: {t}");
}

/// Uzak host yerine: her isteğe tek oturumlu `/api/status` gövdesi döndüren yerel sahte sunucu (test süreciyle ölür).
fn fake_remote() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                s.set_read_timeout(Some(Duration::from_secs(2))).ok();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let body = if String::from_utf8_lossy(&buf[..n]).starts_with("GET /api/status") {
                    r#"{"sessions":[{"name":"rs1","running":true,"tmux":true},{"name":"rs2","running":true,"tmux":false}],"closed":[],"retired":[]}"#
                } else {
                    "{}"
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

#[test]
fn mirror_window_is_switched_and_uses_the_rust_poller_cache() {
    const P: &str = "/api/term/mirror-window";
    let sb = Sandbox::new("mirror");
    let trace = sb.root.join("TRACE-gt");
    sb.stub(
        "gnome-terminal",
        &format!("printf '%s\\n' \"$@\" >> '{}'", trace.display()),
    );
    let host = format!("h{}", std::process::id());
    let rport = fake_remote();
    let write = |f: &str, v: String| std::fs::write(sb.root.join(f), v).unwrap();
    write(
        "hosts.json",
        format!(r#"[{{"name":"{host}","base_url":"http://127.0.0.1:{rport}","token":"t"}}]"#),
    );
    std::fs::set_permissions(
        sb.root.join("hosts.json"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    write(
        "settings.json",
        format!(r#"{{"host_loopback_ports":[{rport}]}}"#),
    );
    let body = |name: &str| format!(r#"{{"name":"{name}","host":"{host}"}}"#);
    {
        let (_p, port) = sb.launch();
        assert_eq!(
            http(port, "POST", P, true, &body("rs1")).0,
            502,
            "anahtar yok"
        );
    }
    sb.switch(cops_ep_term::mirror::ACTIVATION_FILE);
    {
        let (_p, port) = sb.launch();
        assert_eq!(
            http(port, "POST", P, true, &body("rs1")).0,
            502,
            "poller önbelleği yokken Python"
        );
    }
    sb.switch(cops_ep_hosts::shadow::SHADOW_FILE);
    let (_p, port) = sb.launch();
    until("uzak host yoklanmalı", || {
        http(port, "POST", P, true, &body("yok")).0 == 200
    });
    let code = |b: &str| json(b)["code"].as_str().unwrap_or("").to_string();
    let post = |b: &str| http(port, "POST", P, true, b).2;
    until("oturum satırları gelmeli", || {
        code(&post(&body("rs2"))) == "not_tmux_backed"
    });
    assert_eq!(code(&post(&body("yok"))), "not_running");
    assert_eq!(code(&post(r#"{"name":"rs1"}"#)), "mirror_local");
    assert_eq!(
        code(&post(r#"{"name":"rs1","host":"kayitsiz"}"#)),
        "unknown_host"
    );
    assert!(!trace.exists(), "hata yollarında pencere yok");
    let b = post(&body("rs1"));
    assert_eq!(json(&b)["ok"], true, "{b}");
    until("sahte terminal çağrılmalı", || {
        std::fs::read_to_string(&trace).is_ok_and(|t| t.contains("watch"))
    });
    let t = std::fs::read_to_string(&trace).unwrap();
    assert!(
        t.contains(&format!("watch {host}:rs1 --port {port}")),
        "{t}"
    );
}
