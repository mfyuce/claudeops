//! B3a-3: uzak host POST vekilinin copsd kaydı (`front_post_remote`). Dosya yokken tablo birebir aynı; varken her yol TEK kayıt
//! (yerel kanca sarılır), çok kullanıcıda hiç yok. İkili: sahte uzak (loopback) + kapalı Python portu; anahtar yokken uzak POST
//! Python'a (502) gider ve uzağa bir şey ulaşmaz, varken ulaşır; günlükte token ve yazılan metin yok.
use cops_ep_hosts::post_forward::{ACTIVATION_FILE, PATHS};
use cops_proxy::routes::RouteTable;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod common;
use common::{spawn_listening, CLOSED_PORT};

const TOKEN: &str = "rpost-tok-NOT-REAL";

fn routes(env: &cops_state::TestEnv, multi_user: bool) -> Vec<(&'static str, &'static str)> {
    let root = env.dir().root().to_path_buf();
    let mut ctx = copsd::routes::RouteCtx::new(root, env.dir().db(), env.dir().instances_json());
    let home = env.root().join("home");
    std::fs::create_dir_all(&home).unwrap();
    ctx.env.home = Some(home.to_string_lossy().into_owned());
    ctx.tmux =
        cops_tmux::Tmux::with_socket(format!("cxrpost-{}", std::process::id())).tmpdir(env.root());
    ctx.multi_user = multi_user;
    let mut t = RouteTable::new();
    copsd::routes::register(&mut t, &ctx);
    t.routes().collect()
}

#[test]
fn switch_registers_each_path_once_and_only_for_single_user() {
    let env = cops_state::TestEnv::new().unwrap();
    let root = env.dir().root().to_path_buf();
    std::fs::write(root.join("web.token"), TOKEN).unwrap();
    let count = |t: &[(&str, &str)], path: &str| {
        t.iter().filter(|(m, p)| *m == "POST" && *p == path).count()
    };
    for validate_local in [false, true] {
        if validate_local {
            std::fs::write(
                root.join(cops_ep_files::browse::VALIDATE_ACTIVATION_FILE),
                "",
            )
            .unwrap();
        }
        let (off, mu_off) = (routes(&env, false), routes(&env, true));
        std::fs::write(root.join(ACTIVATION_FILE), "").unwrap();
        let on = routes(&env, false);
        for p in PATHS {
            assert_eq!(count(&on, p), 1, "{p}: {on:?}");
        }
        let missing = PATHS.iter().filter(|p| count(&off, p) == 0).count();
        assert_eq!(missing, if validate_local { 1 } else { 2 });
        assert_eq!(on.len(), off.len() + missing);
        assert_eq!(routes(&env, true), mu_off, "çok kullanıcıda kayıt yok");
        std::fs::remove_file(root.join(ACTIVATION_FILE)).unwrap();
        assert_eq!(routes(&env, false), off);
    }
}

/// Sahte uzak panel: gelen isteklerin ham metnini kaydeder, `{"ok": true}` döner.
fn fake_remote() -> (u16, Arc<Mutex<Vec<String>>>) {
    let ln = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = ln.local_addr().unwrap().port();
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let l = log.clone();
    std::thread::spawn(move || {
        for mut c in ln.incoming().flatten() {
            c.set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            while !buf.ends_with(b"}") {
                match c.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                }
            }
            l.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf).to_string());
            let _ = c.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"ok\": true}",
            );
        }
    });
    (port, log)
}

fn post(port: u16, path: &str, body: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(
        s,
        "POST {path} HTTP/1.1\r\nHost: x\r\nX-Cops-Parity: 1\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

#[test]
fn binary_forwards_only_with_switch_and_logs_nothing_secret() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::create_dir_all(d.join("home")).unwrap();
    let (rp, seen) = fake_remote();
    for (f, text) in [
        ("web.token", format!("{TOKEN}\n")),
        (
            "hosts.json",
            format!(
                r#"[{{"name": "far", "base_url": "http://127.0.0.1:{rp}", "token": "rtok-NOT-REAL"}},
                    {{"name": "down", "base_url": "http://127.0.0.1:1", "token": "dtok-NOT-REAL"}}]"#
            ),
        ),
    ] {
        std::fs::write(d.join(f), text).unwrap();
        std::fs::set_permissions(d.join(f), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let log = d.join("stderr.log");
    let start = || {
        spawn_listening(|port| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_copsd"));
            c.args([
                "--listen",
                &format!("127.0.0.1:{port}"),
                "--upstream",
                &format!("127.0.0.1:{CLOSED_PORT}"),
                "--tmux-socket",
                &format!("cxrpost-{}", std::process::id()),
            ])
            .arg("--state-dir")
            .arg(d)
            .env("HOME", d.join("home"))
            .env("TMUX_TMPDIR", d)
            .env_remove("TMUX")
            .env_remove("CLAUDEOPS_DIR")
            .env_remove("CLAUDEOPS_DB_URL")
            .env_remove("CLAUDEOPS_FRONT_SECRET")
            .stderr(
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log)
                    .unwrap(),
            );
            c
        })
    };
    let body = |host: &str| format!(r#"{{"host": "{host}", "name": "s", "text": "cok-gizli"}}"#);

    let (p, port) = start();
    let r = post(port, "/api/term/input", &body("far"));
    assert!(
        r.starts_with("HTTP/1.1 502") && r.contains("x-cops-served: python"),
        "{r}"
    );
    assert!(seen.lock().unwrap().is_empty());
    drop(p);

    std::fs::write(d.join(ACTIVATION_FILE), "").unwrap();
    let (_p, port) = start();
    for path in PATHS {
        let r = post(port, path, &body("far"));
        assert!(
            r.starts_with("HTTP/1.1 200")
                && r.contains("x-cops-served: local")
                && r.ends_with("{\"ok\": true}"),
            "{path}: {r}"
        );
        let got = seen.lock().unwrap().pop().unwrap();
        assert!(got.starts_with(&format!("POST {path} HTTP/1.1")), "{got}");
        assert!(got.contains("Bearer rtok-NOT-REAL") && !got.contains(TOKEN));
        assert!(got.contains(r#""host":"local""#), "{got}");
    }
    let r = post(port, "/api/term/raw", &body("down"));
    assert!(
        r.contains("host_unreachable") && r.contains("x-cops-served: local"),
        "{r}"
    );
    let r = post(port, "/api/term/raw", &body("yok"));
    assert!(r.contains("unknown_host"), "{r}");
    // yerel istek yine yerel kancada
    let r = post(port, "/api/term/input", r#"{"name": " "}"#);
    assert!(
        r.starts_with("HTTP/1.1 400") && r.contains("x-cops-served: local"),
        "{r}"
    );
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("B3a-3"), "{text}");
    for secret in ["cok-gizli", "tok-NOT-REAL"] {
        assert!(!text.contains(secret), "{text}");
    }
}
