//! W76 uçtan uca: GERÇEK `copsd` ikilisi, `POST /api/diag/ask` (`session_hook::DiagAskHook`).
//! YALITIM `snapshot_resume_e2e.rs` ile aynı (canlı filoya/masaüstüne DOKUNULMAZ): geçici durum dizini/HOME/`TMUX_TMPDIR`, özel tmux
//! soketi `cops-test-<pid>`, `env_clear`, `PATH` yalnız `tmux`+`bash` bağları, sahte CLI (`cli=shell`: istemi YOK sayar, yalnız
//! `claudeops-shell` etiketli bash), `wmctrl`/`xdotool` nöbetçileri, loopback rastgele port, upstream kapalı port (Python'a giden istek 502).
//! Öldürme yalnız copsd'nin `/api/stop` (exact) yolu; kalan Drop'ta KENDİ soketimizin `tmux kill-server`ı. `pkill` YOK.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{spawn_listening, CLOSED_PORT};

const TOKEN: &str = "w76-e2e-tok-NOT-REAL";

struct Sandbox {
    root: PathBuf,
    socket: String,
}

impl Sandbox {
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
        let _ = self.tmux(&["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn which(bin: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join(bin))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{bin} PATH'te yok"))
}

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

fn post(port: u16, path: &str, body: &str) -> (u16, String, String) {
    post_t(port, path, true, body, 120)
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

#[test]
fn real_binary_diag_ask_headless_shell() {
    let id = std::process::id();
    let root = std::env::temp_dir().join(format!("copsd-w76-{id}"));
    let _ = std::fs::remove_dir_all(&root);
    let sb = Sandbox {
        root: root.clone(),
        socket: format!("cops-test-{id}"),
    };
    assert!(sb.socket.starts_with("cops-test-"));
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::create_dir_all(root.join("repo/py/webui/dist")).unwrap();
    std::fs::write(
        root.join("repo/py/webui/dist/index.html"),
        "<html>e2e</html>",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("repo/py/claudeops/data")).unwrap();
    std::fs::write(root.join("repo/py/claudeops/data/tmux.conf"), "").unwrap();
    let tok = root.join("web.token");
    std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    let bin = make_bin(&root);
    std::fs::write(root.join("roster.tsv"), "name\tcwd\tmodel\tcli\n").unwrap();
    std::fs::write(root.join("models.tsv"), "name\tmodel\n").unwrap();

    let launch = || {
        spawn_listening(|port| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_copsd"));
            c.args([
                "--listen",
                &format!("127.0.0.1:{port}"),
                "--upstream",
                &format!("127.0.0.1:{CLOSED_PORT}"),
                "--tmux-socket",
                &sb.socket,
            ])
            .arg("--state-dir")
            .arg(&root)
            .arg("--dist")
            .arg(root.join("repo/py/webui/dist"))
            .env_clear()
            .env("PATH", &bin)
            .env("HOME", root.join("home"))
            .env("TMUX_TMPDIR", &root)
            .stderr(Stdio::piped());
            c
        })
    };

    // ---- Aşama A: etkinleştirme dosyası YOK -> Python'a (kapalı upstream: 502), hiçbir oturum açılmaz ----
    {
        let (_p, port) = launch();
        let (st, head, _) = post(port, "/api/diag/ask", r#"{"cli":"shell"}"#);
        assert_eq!(st, 502, "dosya yok: {head}");
        assert!(sb.sessions().is_empty());
    }

    // ---- Aşama B: açık (+ kapatma kancası yalnız temizlik için) ----
    std::fs::write(root.join(copsd::session_hook::DIAG_ASK_ACTIVATION_FILE), "").unwrap();
    std::fs::write(root.join(copsd::session_hook::CLOSE_ACTIVATION_FILE), "").unwrap();
    let (p, port) = launch();
    let hup = || {
        assert!(Command::new("kill")
            .args(["-HUP", &p.0.id().to_string()])
            .status()
            .unwrap()
            .success());
    };

    // 1. kimliksiz 401
    let (st, _, _) = post_t(port, "/api/diag/ask", false, "{}", 20);
    assert_eq!(st, 401);
    assert!(sb.sessions().is_empty());
    // 2. bozuk gövde / nesne değil: Python'un 400 gövdeleri
    let (st, _, b) = post(port, "/api/diag/ask", "{bozuk");
    assert!(st == 400 && b.contains("invalid JSON"), "{st} {b}");
    let (st, _, b) = post(port, "/api/diag/ask", "[1]");
    assert!(st == 400 && b.contains("must be an object"), "{st} {b}");
    assert!(sb.sessions().is_empty());
    // 3. ucli Python'a bırakılır (502), oturum/kayıt YOK
    let (st, _, _) = post(port, "/api/diag/ask", r#"{"cli":"ucli"}"#);
    assert_eq!(st, 502, "ucli Python'da");
    assert!(sb.sessions().is_empty());
    assert!(!root.join("instances.json").exists(), "ucli kaydı yazıldı");

    // 4. başarılı açılış (cli=shell): `diag<gün>` adlı oturum + blueprint'siz instance (origin diag, cwd = repo kökü)
    let (st, head, b) = post(
        port,
        "/api/diag/ask",
        r#"{"cli":"shell","extra_question":"neden?"}"#,
    );
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    let j = json(&b);
    assert_eq!(j["ok"], true, "{b}");
    let name = j["name"].as_str().unwrap().to_string();
    assert!(name.starts_with("diag") && name.len() >= 12, "{b}");
    assert!(j["kind"].as_str().is_some(), "{b}");
    assert!(sb.sessions().contains(&name), "{name} açılmadı");
    let inst = json(&std::fs::read_to_string(root.join("instances.json")).unwrap());
    let rec = &inst["instances"][&name];
    assert_eq!(rec["origin"], "diag", "{inst}");
    assert_eq!(rec["blueprint"], serde_json::Value::Null, "{inst}");
    assert_eq!(rec["cli"], "shell", "{inst}");
    assert_eq!(
        rec["cwd"].as_str().unwrap(),
        root.join("repo").to_str().unwrap().to_string(),
        "{inst}"
    );
    // roster'a YAZILMAZ
    let roster = std::fs::read_to_string(root.join("roster.tsv")).unwrap();
    assert!(!roster.contains("diag"), "{roster}");

    // 5. ikinci istek: ad çakışması `_1` ile çözülür
    let (st, _, b) = post(port, "/api/diag/ask", r#"{"cli":"shell"}"#);
    assert_eq!(st, 200, "{b}");
    let name2 = json(&b)["name"].as_str().unwrap().to_string();
    assert_eq!(name2, format!("{name}_1"), "{b}");
    assert_eq!(sb.sessions().len(), 2, "{:?}", sb.sessions());

    // 6. geri dönüş: front_force_proxy + SIGHUP -> Python'a (502); liste silinince Rust
    let list = root.join("front_force_proxy");
    std::fs::write(&list, "/api/diag/ask\n").unwrap();
    hup();
    until("force_proxy uygulanmadı", 20, || {
        post_t(port, "/api/diag/ask", true, r#"{"cli":"shell"}"#, 30).0 == 502
    });
    assert_eq!(sb.sessions().len(), 2, "force_proxy iken oturum açılmamalı");
    std::fs::remove_file(&list).unwrap();
    hup();
    until("force_proxy geri alınmadı", 20, || {
        post_t(port, "/api/diag/ask", true, r#"{"cli":"shell"}"#, 120).0 == 200
    });
    assert_eq!(sb.sessions().len(), 3);

    for b in ["wmctrl", "xdotool"] {
        assert!(
            !root.join(format!("TRACE-{b}")).exists(),
            "{b} çağrıldı: pencere denemesi var"
        );
    }
    for n in sb.sessions() {
        let (st, _, _) = post(
            port,
            "/api/stop",
            &format!(r#"{{"name":"{n}","exact":true}}"#),
        );
        assert_eq!(st, 200);
    }
    until("kalıntı oturum", 30, || sb.sessions().is_empty());
}
