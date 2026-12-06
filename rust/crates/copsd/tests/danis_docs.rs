//! B4 (TODO "cops-local docs okuması tekleşsin"): Danış `GET /api/steward/questions?all=1` verisini `store_backend`e
//! göre okur (`files`/`dual` kipte DOSYA doğruluk kaynağı; bayat `claudeops.db` değeri DÖNMEZ). İkili geçici dizinde koşar.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

mod common;
use common::{spawn_listening, CLOSED_PORT};

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn tmp(tag: &str) -> Tmp {
    let p = std::env::temp_dir().join(format!("copsd-danis-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    Tmp(p)
}

fn get(port: u16, path: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    let code = buf
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (code, buf.split("\r\n\r\n").nth(1).unwrap_or("").to_string())
}

const FILE_Q: &str =
    r#"[{"id":"f1","project":"p","text":"dosyadan","status":"open","created_at":10}]"#;
const STALE_Q: &str =
    r#"[{"id":"bayat","project":"p","text":"eski","status":"open","created_at":1}]"#;

fn setup(backend: &str, db_body: Option<&str>) -> Tmp {
    let st = tmp(&format!("{backend}-{}", db_body.is_some()));
    let t = st.0.join("web.token");
    std::fs::write(&t, "danis-token-NOT-REAL\n").unwrap();
    std::fs::set_permissions(&t, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(
        st.0.join("settings.json"),
        format!(r#"{{"store_backend": "{backend}"}}"#),
    )
    .unwrap();
    std::fs::create_dir_all(st.0.join("steward")).unwrap();
    std::fs::write(st.0.join("steward/questions.json"), FILE_Q).unwrap();
    if let Some(body) = db_body {
        let c = rusqlite::Connection::open(st.0.join("claudeops.db")).unwrap();
        c.execute("CREATE TABLE docs (name TEXT PRIMARY KEY, body TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1, updated REAL NOT NULL)", []).unwrap();
        c.pragma_update(None, "user_version", 2).unwrap();
        c.execute(
            "INSERT INTO docs VALUES ('steward/questions', ?1, 1, 0)",
            [body],
        )
        .unwrap();
    }
    st
}

fn run(state: &Path, home: &Path) -> (common::Proc, u16) {
    spawn_listening(|port| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_copsd"));
        c.args([
            "--listen",
            &format!("127.0.0.1:{port}"),
            "--upstream",
            &format!("127.0.0.1:{CLOSED_PORT}"),
        ])
        .env("HOME", home)
        .env("CLAUDEOPS_DIR", state)
        .env_remove("CLAUDEOPS_FRONT_SECRET")
        .stderr(Stdio::piped());
        c
    })
}

const Q: &str = "/api/steward/questions?all=1&token=danis-token-NOT-REAL";

#[test]
fn files_backend_reads_file_not_stale_db() {
    let (st, home) = (setup("files", Some(STALE_Q)), tmp("h1"));
    let (_p, port) = run(&st.0, &home.0);
    let (code, body) = get(port, Q);
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("\"f1\"") && !body.contains("bayat"), "{body}");
}

#[test]
fn files_backend_works_without_db() {
    let (st, home) = (setup("files", None), tmp("h2"));
    let (_p, port) = run(&st.0, &home.0);
    let (code, body) = get(port, Q);
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("\"f1\""), "{body}");
}

#[test]
fn dual_backend_reads_file() {
    let (st, home) = (setup("dual", Some(STALE_Q)), tmp("h3"));
    let (_p, port) = run(&st.0, &home.0);
    let (code, body) = get(port, Q);
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("\"f1\"") && !body.contains("bayat"), "{body}");
}

#[test]
fn db_backend_reads_db() {
    let (st, home) = (setup("db", Some(STALE_Q)), tmp("h4"));
    let (_p, port) = run(&st.0, &home.0);
    let (code, body) = get(port, Q);
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("bayat") && !body.contains("\"f1\""), "{body}");
}
