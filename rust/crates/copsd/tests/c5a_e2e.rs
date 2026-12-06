//! C5a uçtan uca: GERÇEK `copsd` ikilisi, yalıtılmış geçici durum dizini (canlı dizin ve 8765/28765 portları kullanılmaz:
//! rastgele loopback portu, upstream kapalı port), `POST /api/register|edit|labels` HTTP üzerinden.
//! Python birlikte çalışması: Rust'ın yazdığı `roster.tsv` Python `_fleet_status` ile okunur (aynı geçici `CLAUDEOPS_DIR`).
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{spawn_listening, CLOSED_PORT};

const TOKEN: &str = "c5a-e2e-tok-NOT-REAL";

struct TmpDir(PathBuf);
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn post(port: u16, path: &str, auth: bool, body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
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

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Python'un gerçek `_fleet_status`ı (yalıtılmış `CLAUDEOPS_DIR`/`HOME`).
fn python_fleet(dir: &std::path::Path) -> String {
    let py = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
    let o = Command::new("python3")
        .args(["-B", "-c"])
        .arg("import sys,json;sys.path.insert(0,sys.argv[1]);from claudeops.commands import web as w;print(json.dumps(w._fleet_status(),sort_keys=True))")
        .arg(py)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir.join("home"))
        .env("CLAUDEOPS_DIR", dir)
        .env("CLAUDEOPS_EXTENSIONS", "")
        .env(
            "PYTHONUSERBASE",
            std::env::var_os("PYTHONUSERBASE").unwrap_or_else(|| {
                std::path::Path::new(&std::env::var_os("HOME").unwrap_or_default())
                    .join(".local")
                    .into()
            }),
        )
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn real_binary_register_edit_labels_force_proxy_and_switch() {
    let dir = TmpDir(std::env::temp_dir().join(format!("copsd-c5a-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(dir.0.join("home")).unwrap();
    std::fs::create_dir_all(dir.0.join("repo/py/webui/dist")).unwrap();
    std::fs::write(
        dir.0.join("repo/py/webui/dist/index.html"),
        "<html>e2e</html>",
    )
    .unwrap();
    let proj = dir.0.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let tok = dir.0.join("web.token");
    std::fs::write(&tok, format!("{TOKEN}\n")).unwrap();
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600)).unwrap();
    let act = dir.0.join(copsd::registry_hook::ACTIVATION_FILE);
    std::fs::write(&act, "").unwrap();
    let (mut p, port) = spawn_listening(|port| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_copsd"));
        c.args([
            "--listen",
            &format!("127.0.0.1:{port}"),
            "--upstream",
            &format!("127.0.0.1:{CLOSED_PORT}"),
            "--tmux-socket",
            &format!("cxc5a-{}", std::process::id()),
        ])
        .arg("--state-dir")
        .arg(&dir.0)
        .arg("--dist")
        .arg(dir.0.join("repo/py/webui/dist"))
        .env("HOME", dir.0.join("home"))
        .env("TMUX_TMPDIR", &dir.0)
        .env_remove("TMUX")
        .env_remove("CLAUDEOPS_DIR")
        .env_remove("CLAUDEOPS_DB_URL")
        .env_remove("CLAUDEOPS_FRONT_SECRET")
        .stderr(Stdio::piped());
        c
    });
    let hup = || {
        assert!(Command::new("kill")
            .args(["-HUP", &p.0.id().to_string()])
            .status()
            .unwrap()
            .success());
    };
    let roster = || std::fs::read_to_string(dir.0.join("roster.tsv")).unwrap_or_default();

    // kimliksiz: 401, yazım yok
    let (st, _, _) = post(port, "/api/register", false, r#"{"name":"nop"}"#);
    assert_eq!(st, 401);
    assert!(!roster().contains("nop"));

    // kayıt: Rust cevaplar ve yazar
    let body = format!(
        r#"{{"name":"e2eproj","cwd":"{}","cli":"shell","model":"m1"}}"#,
        proj.display()
    );
    let (st, head, b) = post(port, "/api/register", true, &body);
    assert!(
        st == 200 && !head.contains("x-cops-served: python"),
        "{st} {head} {b}"
    );
    assert!(b.contains(r#""ok": true"#), "{b}");
    assert!(roster().contains("e2eproj\t"), "{}", roster());
    // Python aynı dosyayı okur
    let fleet = python_fleet(&dir.0);
    assert!(
        fleet.contains("e2eproj") && fleet.contains(r#""state": "active""#),
        "{fleet}"
    );

    // aynı ad: Python gibi 200 + ok:false + code
    let (st, _, b) = post(port, "/api/register", true, &body);
    assert!(st == 200 && b.contains("already_registered"), "{st} {b}");

    // edit (ad değişir), Python okur
    let eb = format!(
        r#"{{"name":"e2eproj","new_name":"e2eproj2","new_cwd":"{}"}}"#,
        proj.display()
    );
    let (st, head, b) = post(port, "/api/edit", true, &eb);
    assert!(
        st == 200 && !head.contains("x-cops-served: python") && b.contains(r#""ok": true"#),
        "{st} {b}"
    );
    assert!(python_fleet(&dir.0).contains("e2eproj2"));

    // labels: yerel depo
    let (st, head, b) = post(
        port,
        "/api/labels",
        true,
        r#"{"action":"define","name":"e2e"}"#,
    );
    assert!(!head.contains("x-cops-served: python"), "{st} {head} {b}");
    assert!(st == 200 || st == 400, "{st}");

    // bozuk JSON / uzak host
    let (st, _, b) = post(port, "/api/edit", true, "{bozuk");
    assert!(st == 400 && b.contains("invalid JSON"), "{st} {b}");
    let (st, head, _) = post(
        port,
        "/api/register",
        true,
        r#"{"name":"uzak","host":"far"}"#,
    );
    assert_eq!(st, 502, "uzak host Python'a: {head}");
    assert!(!roster().contains("uzak"));

    // geri dönüş: force_proxy + SIGHUP -> Python (kapalı upstream: 502), yazım yok; liste silinince Rust
    let list = dir.0.join("front_force_proxy");
    std::fs::write(&list, "/api/register\n/api/edit\n/api/labels\n").unwrap();
    hup();
    until("force_proxy uygulanmadı", || {
        post(port, "/api/register", true, r#"{"name":"forced"}"#).0 == 502
    });
    assert!(!roster().contains("forced"));
    std::fs::remove_file(&list).unwrap();
    hup();
    until("force_proxy geri alınmadı", || {
        post(port, "/api/register", true, r#"{"name":"!"}"#).0 == 200
    });
    // etkinleştirme dosyası silinince restart'sız kapanmaz (yalnız açılışta bakılır): kayıt kalır
    assert!(
        p.0.try_wait().is_ok_and(|s| s.is_none()),
        "SIGHUP süreci öldürmemeli"
    );
    std::fs::remove_file(&act).unwrap();
    assert!(roster().contains("e2eproj2"), "veri kaybı yok");
}
