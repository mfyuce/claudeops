//! W99 uçtan uca: GERÇEK `copsd` ikilisi, `POST /api/snapshot/resume` (`session_hook::SnapshotResumeHook`).
//! YALITIM `c5bc_e2e.rs` ile aynı (canlı filoya/masaüstüne DOKUNULMAZ): geçici durum dizini/HOME/`TMUX_TMPDIR`, özel tmux soketi
//! `cops-test-<pid>`, `env_clear`, `PATH` yalnız `tmux`+`bash` bağları (gnome-terminal YOK), sahte CLI (`cli=shell`),
//! `wmctrl`/`xdotool` nöbetçileri, loopback rastgele port, upstream kapalı port (Python'a giden istek 502). Öldürme yalnız copsd'nin
//! `/api/stop` (exact) yolu; kalan Drop'ta KENDİ soketimizin `tmux kill-server`ı. `pkill`/elle PID öldürme YOK.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{spawn_listening, CLOSED_PORT};

const TOKEN: &str = "w99-e2e-tok-NOT-REAL";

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
    fn has_session(&self, name: &str) -> bool {
        self.tmux(&["has-session", "-t", &format!("={name}")])
            .status
            .success()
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

fn cmdline(pid: u32) -> Option<String> {
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .ok()
        .map(|b| String::from_utf8_lossy(&b).replace('\0', " "))
}

fn pane_pid(sb: &Sandbox, name: &str) -> Option<u32> {
    let o = sb.tmux(&["list-panes", "-t", &format!("={name}"), "-F", "#{pane_pid}"]);
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .next()
        .and_then(|l| l.trim().parse().ok())
}

#[test]
fn real_binary_snapshot_resume_headless_shell() {
    let id = std::process::id();
    let root = std::env::temp_dir().join(format!("copsd-w99-{id}"));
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
    let proj_dir = root.join("proj");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let tok = root.join("web.token");
    std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    let bin = make_bin(&root);

    let proj = format!("w99e2e{id}x");
    let derived = format!("w99e2e{id}x20261206");
    let cwd = proj_dir.display().to_string();
    // roster: tek aktif blueprint (cli=shell, sahte CLI); snapshot: blueprint + türev ad (instance kaydı) + kayıtsız yeni blueprint
    std::fs::write(
        root.join("roster.tsv"),
        format!("name\tcwd\tmodel\tcli\n{proj}\t{cwd}\tm1\tshell\n"),
    )
    .unwrap();
    std::fs::write(
        root.join("models.tsv"),
        format!("name\tmodel\n{proj}\tm1\n"),
    )
    .unwrap();
    let fresh = format!("w99e2e{id}new");
    let entry = |n: &str| {
        format!(
            r#"{{"name":"{n}","cwd":"{cwd}","model":"m1","permission_mode":"auto","effort":"","cli":"shell"}}"#
        )
    };
    let snaps = |extra: &str| {
        format!(
            r#"[{{"saved_at":100,"kind":"manual","sessions":[{}],"mirrors":[]}},{{"saved_at":200,"kind":"closing","sessions":[{}]{extra}}}]"#,
            entry(&proj),
            [entry(&proj), entry(&derived), entry(&fresh)].join(",")
        )
    };
    let write_snaps =
        |extra: &str| std::fs::write(root.join("snapshots.json"), snaps(extra)).unwrap();
    write_snaps("");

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
        let (st, head, _) = post(port, "/api/snapshot/resume", "{}");
        assert_eq!(st, 502, "dosya yok: {head}");
        assert!(sb.sessions().is_empty());
    }

    // ---- Aşama B: açık (+ kapatma kancası yalnız temizlik için) ----
    std::fs::write(root.join(copsd::session_hook::RESUME_ACTIVATION_FILE), "").unwrap();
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
    let (st, _, _) = post_t(port, "/api/snapshot/resume", false, "{}", 20);
    assert_eq!(st, 401);
    assert!(sb.sessions().is_empty());
    // 2. saved_at sayı değil: Python'un 400 gövdesi
    let (st, _, b) = post(port, "/api/snapshot/resume", r#"{"saved_at":"abc"}"#);
    assert!(
        st == 400 && b.contains("saved_at must be a number"),
        "{st} {b}"
    );
    // 3. olmayan kayıt: 200 + snapshot_not_found
    let (st, head, b) = post(port, "/api/snapshot/resume", r#"{"saved_at":999}"#);
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    assert_eq!(json(&b)["ok"], false, "{b}");
    assert!(sb.sessions().is_empty());

    // 4. en son kayıt (200): blueprint + türev instance + yeni blueprint, üçü de açılır
    let (st, head, b) = post(port, "/api/snapshot/resume", "{}");
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    let j = json(&b);
    assert_eq!(j["ok"], true, "{b}");
    assert_eq!(j["started"], 3, "{b}");
    assert_eq!(j["failed"], 0, "{b}");
    for n in [&proj, &derived, &fresh] {
        assert!(sb.has_session(n), "{n} açılmadı: {b}");
    }
    assert_eq!(sb.sessions().len(), 3, "{:?}", sb.sessions());
    let pane = pane_pid(&sb, &proj).expect("pane pid");
    until("pane süreci claudeops-shell olmalı", 10, || {
        cmdline(pane).is_some_and(|c| c.starts_with("claudeops-shell"))
    });
    // roster/instances dosyaları Python biçimiyle yazıldı
    let roster = std::fs::read_to_string(root.join("roster.tsv")).unwrap();
    assert!(
        roster.contains(&format!("{fresh}\t{cwd}\tm1\tshell")),
        "{roster}"
    );
    let inst = std::fs::read_to_string(root.join("instances.json")).unwrap();
    assert!(
        inst.contains(&derived) && inst.contains("\"origin\": \"snapshot\""),
        "{inst}"
    );

    // 5. aynı kayıt yeniden: hepsi already_running (yeni oturum yok)
    let (st, _, b) = post(port, "/api/snapshot/resume", "{}");
    assert!(st == 200, "{st} {b}");
    let j = json(&b);
    assert_eq!(j["already_running"], 3, "{b}");
    assert_eq!(j["started"], 0, "{b}");
    assert_eq!(sb.sessions().len(), 3);

    // 6. Python'a bırakılanlar (502, hiçbir şey açılmaz): önce hepsini kapat
    for n in [&proj, &derived, &fresh] {
        let (st, _, b) = post(
            port,
            "/api/stop",
            &format!(r#"{{"name":"{n}","exact":true}}"#),
        );
        assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    }
    until("oturumlar kapanmalı", 30, || sb.sessions().is_empty());
    // 6a. boş olmayan mirrors
    write_snaps(r#","mirrors":[{"host":"h","name":"n"}]"#);
    let (st, _, _) = post(port, "/api/snapshot/resume", "{}");
    assert_eq!(st, 502, "mirrors Python'da");
    // 6b. ucli satırı
    std::fs::write(
        root.join("snapshots.json"),
        format!(
            r#"[{{"saved_at":300,"sessions":[{},{{"name":"{proj}","cwd":"{cwd}","cli":"ucli"}}],"mirrors":[]}}]"#,
            entry(&fresh)
        ),
    )
    .unwrap();
    let (st, _, _) = post(port, "/api/snapshot/resume", "{}");
    assert_eq!(st, 502, "ucli Python'da");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        sb.sessions().is_empty(),
        "Python'a bırakılanlar oturum açmamalı"
    );

    // 7. geri dönüş: front_force_proxy + SIGHUP -> Python'a (502); liste silinince Rust
    write_snaps("");
    let list = root.join("front_force_proxy");
    std::fs::write(&list, "/api/snapshot/resume\n").unwrap();
    hup();
    // Yoklama yan etkisiz: geçersiz `saved_at` Rust'ta anında 400, Python'a verilince (kapalı upstream) 502. Gerçek bir
    // devam isteği yoklama olarak KULLANILMAZ: SIGHUP işleyicisi henüz çalışmadıysa oturum açar ve yüklü makinede tek
    // istek tüm süre sınırını yerdi (gözlem: 104 sn, "force_proxy uygulanmadı").
    let probe = || {
        post_t(
            port,
            "/api/snapshot/resume",
            true,
            r#"{"saved_at":"abc"}"#,
            30,
        )
        .0
    };
    until("force_proxy uygulanmadı", 30, || probe() == 502);
    assert!(
        sb.sessions().is_empty(),
        "force_proxy iken oturum açılmamalı"
    );
    std::fs::remove_file(&list).unwrap();
    hup();
    until("force_proxy geri alınmadı", 30, || probe() == 400);
    let (st, head, b) = post(port, "/api/snapshot/resume", "{}");
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    assert!(!sb.sessions().is_empty());

    // Pencere kanıtı: nöbetçi wmctrl/xdotool HİÇ çağrılmadı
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
