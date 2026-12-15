//! W92 uçtan uca: GERÇEK `copsd` ikilisi, `POST /api/snapshot/save` (`session_hook::SnapshotSaveHook`).
//! YALITIM `snapshot_resume_e2e.rs` ile aynı: geçici durum dizini/HOME/`TMUX_TMPDIR`, `env_clear`, `PATH` yalnız `tmux`+`bash` bağları,
//! `wmctrl`/`xdotool`/`xwininfo` nöbetçileri, loopback rastgele port, upstream kapalı port (Python'a giden istek 502). Oturum AÇMAZ,
//! öldürmez; tek yan etki geçici durum dizinindeki `snapshots.json`. Tarama gerçek `/proc` okur (salt okuma; bu kullanıcının
//! süreçleri), bu yüzden kayıt sayısı sabit varsayılmaz: yanıt ile dosya birbirini doğrulamalı.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{spawn_listening, CLOSED_PORT};

const TOKEN: &str = "w92-e2e-tok-NOT-REAL";

struct Sandbox {
    root: PathBuf,
    socket: String,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = Command::new("tmux")
            .arg("-L")
            .arg(&self.socket)
            .arg("kill-server")
            .env_remove("TMUX")
            .env("TMUX_TMPDIR", &self.root)
            .output();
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
    for b in ["wmctrl", "xdotool", "xwininfo"] {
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

fn post(port: u16, body: &str) -> (u16, String, String) {
    post_t(port, "/api/snapshot/save", true, body, 60)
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

fn history(n: usize) -> String {
    let items: Vec<String> = (1..=n)
        .map(|i| format!(r#"{{"saved_at":{i}.5,"kind":"manual","sessions":[],"mirrors":[]}}"#))
        .collect();
    format!("[{}]", items.join(","))
}

#[test]
fn real_binary_snapshot_save() {
    let id = std::process::id();
    let root = std::env::temp_dir().join(format!("copsd-w92-{id}"));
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
    let tok = root.join("web.token");
    std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    let bin = make_bin(&root);
    let snaps_path = root.join("snapshots.json");
    let read_snaps =
        || -> serde_json::Value { json(&std::fs::read_to_string(&snaps_path).unwrap()) };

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

    // ---- Aşama A: etkinleştirme dosyası YOK -> Python'a (kapalı upstream: 502), hiçbir şey yazılmaz ----
    {
        let (_p, port) = launch();
        let (st, head, _) = post(port, "{}");
        assert_eq!(st, 502, "dosya yok: {head}");
        assert!(!snaps_path.exists());
    }

    // ---- Aşama B: açık ----
    std::fs::write(root.join(copsd::session_hook::SAVE_ACTIVATION_FILE), "").unwrap();
    let (p, port) = launch();
    let hup = || {
        assert!(Command::new("kill")
            .args(["-HUP", &p.0.id().to_string()])
            .status()
            .unwrap()
            .success());
    };

    // 1. kimliksiz 401, hiçbir şey yazılmaz
    let (st, _, _) = post_t(port, "/api/snapshot/save", false, "{}", 20);
    assert_eq!(st, 401);
    assert!(!snaps_path.exists());
    // 2. geçersiz gövde: Python'un 400 gövdeleri, hiçbir şey yazılmaz
    let (st, _, b) = post(port, "{bozuk");
    assert!(st == 400 && b.contains("JSON"), "{st} {b}");
    let (st, _, b) = post(port, "[1]");
    assert!(st == 400 && b.contains("nesne"), "{st} {b}");
    assert!(!snaps_path.exists());

    // 3. ilk kayıt (200, Rust'ta): yanıt dosyayla uyuşur
    let (st, head, b) = post(port, "{}");
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    let j = json(&b);
    assert_eq!(j["ok"], true, "{b}");
    let all = read_snaps();
    let list = all.as_array().unwrap();
    assert_eq!(list.len(), 1, "{all}");
    let last = &list[0];
    assert_eq!(last["kind"], "manual");
    assert_eq!(last["saved_at"], j["saved_at"], "{b}");
    assert_eq!(
        last["sessions"].as_array().unwrap().len() as u64,
        j["count"].as_u64().unwrap()
    );
    assert_eq!(
        last["mirrors"].as_array().unwrap().len() as u64,
        j["mirrors"].as_u64().unwrap()
    );
    for s in last["sessions"].as_array().unwrap() {
        // serde_json anahtarları sıralı verir (kayıt sırası bayt paritesi `parity_save`te sınanır): burada yalnız küme
        // `--workspace` derlemesinde serde_json `preserve_order` copsd'ye de yayilir (docs/rs-b0.md R1): sirayi degil kumeyi sinariz
        let mut keys: Vec<&str> = s.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["cli", "cwd", "effort", "model", "name", "permission_mode"],
            "{s}"
        );
    }
    // dosya izni: Python gibi umask varsayılanı (yalnız normal dosya)
    assert!(std::fs::metadata(&snaps_path).unwrap().is_file());

    // 4. ikinci kayıt geçmişe eklenir (aynı fleet olsa bile "manual" HER ZAMAN yeni girdi)
    let (st, _, b) = post(port, "");
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    assert_eq!(read_snaps().as_array().unwrap().len(), 2);

    // 5. budama: 50 kayıtlı geçmişe ekleme en eskisini düşürür
    std::fs::write(&snaps_path, history(50)).unwrap();
    let (st, _, b) = post(port, "{}");
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    let all = read_snaps();
    let list = all.as_array().unwrap();
    assert_eq!(list.len(), 50);
    assert_eq!(list[0]["saved_at"], 2.5, "en eski düşmeli: {}", list[0]);
    assert_eq!(list[49]["kind"], "manual");

    // 6. bozuk geçmiş: ham kopya `.corrupt-<sha8>`, yeni liste tek kayıt
    std::fs::write(&snaps_path, "{bozuk").unwrap();
    let (st, _, b) = post(port, "{}");
    assert!(st == 200 && json(&b)["ok"] == true, "{st} {b}");
    assert_eq!(read_snaps().as_array().unwrap().len(), 1);
    let copies: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("snapshots.json.corrupt-"))
        .collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!(
        std::fs::read_to_string(root.join(&copies[0])).unwrap(),
        "{bozuk"
    );

    // 7. geri dönüş: front_force_proxy + SIGHUP -> Python'a (502), dosya DEĞİŞMEZ; liste silinince yine Rust
    let before = std::fs::read_to_string(&snaps_path).unwrap();
    let list_file = root.join("front_force_proxy");
    std::fs::write(&list_file, "/api/snapshot/save\n").unwrap();
    hup();
    until("force_proxy uygulanmadı", 20, || post(port, "{}").0 == 502);
    assert_eq!(std::fs::read_to_string(&snaps_path).unwrap(), before);
    std::fs::remove_file(&list_file).unwrap();
    hup();
    until("force_proxy geri alınmadı", 20, || {
        post(port, "{}").0 == 200
    });

    // Pencere kanıtı: nöbetçi wmctrl/xdotool/xwininfo HİÇ çağrılmadı; tmux oturumu açılmadı
    for b in ["wmctrl", "xdotool", "xwininfo"] {
        assert!(
            !root.join(format!("TRACE-{b}")).exists(),
            "{b} çağrıldı: pencere denemesi var"
        );
    }
    let o = Command::new("tmux")
        .args(["-L", &sb.socket, "list-sessions"])
        .env_remove("TMUX")
        .env("TMUX_TMPDIR", &root)
        .output()
        .unwrap();
    assert!(!o.status.success(), "tmux oturumu açılmamalıydı");
}
