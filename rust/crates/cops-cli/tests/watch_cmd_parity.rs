//! `watch.py` `register`/`history_warn_at`/`run_once`/`run`: Rust <-> Python (GERÇEK işlevler).
use cops_cli::watch::cmd::*;
use cops_cli::watch::net::LoopbackHttp;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

fn oracle(spec: &Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_cmd_oracle.py")
            .to_str()
            .unwrap(),
    ])
    .env_clear()
    .env("PYTHONPATH", root.join("py"))
    .env("PYTHONHASHSEED", "0")
    .env("HOME", std::env::var("HOME").unwrap_or_default())
    .env("PATH", "/usr/bin:/bin")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    if let Ok(u) = std::env::var("PYTHONUSERBASE") {
        c.env("PYTHONUSERBASE", u);
    }
    let mut ch = c.spawn().unwrap();
    ch.stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "oracle: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

const POOL: &[&str] = &[
    "node_b:x",
    "x",
    "--port",
    "9000",
    "abc",
    "0",
    "--transport",
    "ws",
    "rest",
    "auto",
    "bogus",
    "--once",
    "--plain",
    "--no-resize",
    "--no-follow-size",
    "--read-only",
    "--port=1",
    "--po",
    "--tr",
    "rest",
    "-h",
    "--",
    "-",
    "-5",
    "--transport=ws",
    "--help",
    "--read",
    "",
];

#[test]
fn argparse_parity_over_all_combinations() {
    let mut cases: Vec<Vec<String>> = vec![vec![]];
    let n = POOL.len();
    for len in 1..=3usize {
        for k in 0..n.pow(len as u32) {
            let mut v = vec![];
            let mut x = k;
            for _ in 0..len {
                v.push(POOL[x % n].to_string());
                x /= n;
            }
            cases.push(v);
        }
    }
    let py = oracle(&json!({"kind": "argparse", "cases": cases}));
    let (mut handled, mut delegated) = (0, 0);
    for (c, p) in cases.iter().zip(py.as_array().unwrap()) {
        let args: Vec<OsString> = c.iter().map(OsString::from).collect();
        match parse_watch(&args) {
            Parsed::Watch(a) => {
                handled += 1;
                assert_eq!(p["ok"], true, "{c:?}: Rust işledi, Python reddetti");
                assert_eq!(p["target"], a.target, "{c:?}");
                assert_eq!(p["port"], a.port, "{c:?}");
                assert_eq!(p["transport"], a.transport, "{c:?}");
                assert_eq!(p["once"], a.once, "{c:?}");
                assert_eq!(p["plain"], a.plain, "{c:?}");
                assert_eq!(p["no_resize"], a.no_resize, "{c:?}");
                assert_eq!(p["no_follow_size"], a.no_follow_size, "{c:?}");
                assert_eq!(p["read_only"], a.read_only, "{c:?}");
            }
            Parsed::Delegate(_) => delegated += 1,
        }
    }
    assert!(handled > 500, "çok az işlendi: {handled}/{delegated}");
}

#[test]
fn history_warn_at_parity() {
    for (i, body) in [
        None,
        Some("{"),
        Some("{}"),
        Some(r#"{"history_warn_at": 1234}"#),
        Some(r#"{"history_warn_at": true}"#),
        Some(r#"{"history_warn_at": 0}"#),
        Some(r#"{"history_warn_at": -3}"#),
        Some(r#"{"history_warn_at": 12.5}"#),
        Some(r#"{"history_warn_at": "5"}"#),
        Some("[1]"),
        Some(r#"{"history_warn_at": null}"#),
        Some(r#"{"history_warn_at": 7}"#),
    ]
    .iter()
    .enumerate()
    {
        let d = tempfile::tempdir().unwrap();
        if let Some(b) = body {
            std::fs::write(d.path().join("settings.json"), b).unwrap();
        }
        let py = oracle(&json!({"kind": "warn", "dir": d.path()}));
        assert_eq!(
            json!(history_warn_at(&d.path().join("settings.json"))),
            py,
            "{i} {body:?}"
        );
    }
}

fn serve_once(status: u16, body: String) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut b = [0u8; 4096];
        let _ = s.read(&mut b);
        let _ = write!(
            s,
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    port
}

#[test]
fn run_once_parity() {
    let live = json!({"ok": true, "text": "\u{1b}[31mmerhaba\u{1b}[0m\nikinci", "cols": 20, "rows": 5, "lite": false}).to_string();
    let lite = json!({"ok": true, "text": "a\nb\n", "lite": true}).to_string();
    let waiting =
        json!({"ok": false, "error": "x: not running", "code": "not_running"}).to_string();
    let cases: Vec<(u16, String, bool)> = vec![
        (200, live.clone(), false),
        (200, live, true),
        (200, lite, false),
        (200, waiting, false),
        (401, "x".into(), false),
        (500, "x".into(), false),
        (200, "nojson".into(), false),
        (200, "[1]".into(), false),
    ];
    for (i, (st, body, plain)) in cases.into_iter().enumerate() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("web.token"), "tok\n").unwrap();
        let p1 = serve_once(st, body.clone());
        let py = oracle(
            &json!({"kind": "once", "dir": d.path(), "host": "h", "name": "s", "port": p1, "plain": plain}),
        );
        let p2 = serve_once(st, body);
        let (mut out, mut err) = (vec![], vec![]);
        let rc = run_once(
            "h",
            "s",
            p2 as u32,
            plain,
            &LoopbackHttp::system(),
            &d.path().join("web.token"),
            &mut out,
            &mut err,
        );
        let norm = |s: String, p: u16| s.replace(&p.to_string(), "PORT");
        assert_eq!(rc as i64, py["rc"].as_i64().unwrap(), "{i}");
        assert_eq!(
            norm(String::from_utf8(out).unwrap(), p2),
            norm(py["out"].as_str().unwrap().into(), p1),
            "{i} out"
        );
        assert_eq!(
            norm(String::from_utf8(err).unwrap(), p2),
            norm(py["err"].as_str().unwrap().into(), p1),
            "{i} err"
        );
    }
    // token yok
    let d = tempfile::tempdir().unwrap();
    let p = closed_port();
    let py = oracle(
        &json!({"kind": "once", "dir": d.path(), "host": "h", "name": "s", "port": p, "plain": false}),
    );
    let (mut out, mut err) = (vec![], vec![]);
    let rc = run_once(
        "h",
        "s",
        p as u32,
        false,
        &LoopbackHttp::system(),
        &d.path().join("web.token"),
        &mut out,
        &mut err,
    );
    assert_eq!(
        (rc as i64, String::from_utf8(err).unwrap()),
        (
            py["rc"].as_i64().unwrap(),
            py["err"].as_str().unwrap().to_string()
        )
    );
    // reddedilen bağlantı
    std::fs::write(d.path().join("web.token"), "tok").unwrap();
    let py = oracle(
        &json!({"kind": "once", "dir": d.path(), "host": "h", "name": "s", "port": p, "plain": false}),
    );
    let (mut out, mut err) = (vec![], vec![]);
    let rc = run_once(
        "h",
        "s",
        p as u32,
        false,
        &LoopbackHttp::system(),
        &d.path().join("web.token"),
        &mut out,
        &mut err,
    );
    assert_eq!(
        (rc as i64, String::from_utf8(err).unwrap()),
        (
            py["rc"].as_i64().unwrap(),
            py["err"].as_str().unwrap().to_string()
        )
    );
}

fn closed_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

// ÖN KOŞUL: `cargo build -p cops-cli --example watch_smoke` (`cargo test --test` örnekleri derlemez).
// ── run: gerçek pty altında uçtan uca (Rust `run` örnek ikilisi ve Python `run`), canlı sahte panel ──

fn panel_server(stop: std::sync::Arc<std::sync::atomic::AtomicBool>) -> u16 {
    use std::sync::atomic::Ordering;
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            match l.accept() {
                Ok((mut s, _)) => {
                    s.set_nonblocking(false).unwrap();
                    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut buf = [0u8; 8192];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let body = if req.starts_with("GET /api/term/output") {
                        json!({"ok": true, "text": "MERHABA-DUNYA\nikinci satir", "cols": 40, "rows": 6, "lite": false}).to_string()
                    } else {
                        "{}".to_string()
                    };
                    let _ = write!(
                        s,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
                Err(_) => thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
    });
    port
}

/// Alt süreci pty'nin bağımlı ucuna bağlar, ana uçtan okur/yazar. (çıktı, çıkış kodu)
fn run_in_pty(mut cmd: Command, send_after: &str, send: &str) -> (String, i32) {
    use std::os::fd::FromRawFd;
    use std::os::unix::process::CommandExt;
    let (mut m, mut s): (libc::c_int, libc::c_int) = (0, 0);
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut m,
                &mut s,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        },
        0
    );
    let ws = libc::winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    unsafe { libc::ioctl(s, libc::TIOCSWINSZ, &ws) };
    let dup = |fd| unsafe { Stdio::from_raw_fd(libc::dup(fd)) };
    cmd.stdin(dup(s)).stdout(dup(s)).stderr(dup(s));
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    unsafe { libc::close(s) };
    let mut master = unsafe { std::fs::File::from_raw_fd(m) };
    let mut out = Vec::new();
    let mut sent = false;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(25);
    loop {
        let mut p = libc::pollfd {
            fd: m,
            events: libc::POLLIN,
            revents: 0,
        };
        let r = unsafe { libc::poll(&mut p, 1, 100) };
        if r > 0 && p.revents & libc::POLLIN != 0 {
            let mut b = [0u8; 4096];
            match master.read(&mut b) {
                Ok(0) | Err(_) => {}
                Ok(n) => out.extend_from_slice(&b[..n]),
            }
        }
        if !sent && String::from_utf8_lossy(&out).contains(send_after) {
            master.write_all(send.as_bytes()).unwrap();
            sent = true;
        }
        if let Some(st) = child.try_wait().unwrap() {
            // kalanı oku
            loop {
                let mut p = libc::pollfd {
                    fd: m,
                    events: libc::POLLIN,
                    revents: 0,
                };
                if unsafe { libc::poll(&mut p, 1, 50) } <= 0 {
                    break;
                }
                let mut b = [0u8; 4096];
                match master.read(&mut b) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => out.extend_from_slice(&b[..n]),
                }
            }
            return (
                String::from_utf8_lossy(&out).to_string(),
                st.code().unwrap_or(-1),
            );
        }
        if std::time::Instant::now() > end {
            #[allow(clippy::disallowed_methods)] // kendi başlattığımız test çocuğu, zaman aşımında
            let _ = child.kill();
            panic!("zaman aşımı; çıktı: {}", String::from_utf8_lossy(&out));
        }
    }
}

fn smoke_example() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples/watch_smoke")
}

#[test]
fn run_in_pty_enters_draws_quits_and_restores() {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let port = panel_server(stop.clone());
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("web.token"), "tok\n").unwrap();
    let diag = d.path().join("diag.log");
    let port_s = port.to_string();
    for (read_only, quit_key) in [(false, "q"), (true, "q"), (false, "\u{3}")] {
        // Rust
        let mut rc = Command::new(smoke_example());
        rc.arg(d.path())
            .args(["h:s", "--transport", "rest", "--port", &port_s]);
        if read_only {
            rc.arg("--read-only");
        }
        rc.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("CLAUDEOPS_DIAG_LOG", &diag)
            .env("COLUMNS", "80")
            .env("LINES", "24");
        let (rout, rcode) = run_in_pty(rc, "MERHABA-DUNYA", quit_key);
        // Python
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut pc = Command::new("python3");
        let ro = if read_only { "True" } else { "False" };
        pc.args(["-B", "-c", &format!(
            "import argparse,sys\nfrom claudeops.commands import watch as w\nsys.exit(w.run(argparse.Namespace(target='h:s',port={port},transport='rest',once=False,plain=False,no_resize=False,no_follow_size=False,read_only={ro})))"
        )])
        .env_clear()
        .env("PYTHONPATH", root.join("py"))
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .env("CLAUDEOPS_DIR", d.path())
        .env("CLAUDEOPS_DIAG_LOG", &diag);
        if let Ok(u) = std::env::var("PYTHONUSERBASE") {
            pc.env("PYTHONUSERBASE", u);
        }
        let (pout, pcode) = run_in_pty(pc, "MERHABA-DUNYA", quit_key);
        for (who, out, code) in [("rust", &rout, rcode), ("python", &pout, pcode)] {
            assert_eq!(code, 0, "{who} ro={read_only}: {out:?}");
            assert!(
                out.starts_with("\u{1b}[?1049h"),
                "{who}: alt ekrana girmedi: {out:?}"
            );
            assert!(out.contains("MERHABA-DUNYA"), "{who}: kare çizilmedi");
            assert!(out.contains("ikinci satir"), "{who}");
            assert!(
                out.contains("\u{1b}[?25l") && out.contains("\u{1b}[?7l"),
                "{who}"
            );
            assert!(
                out.trim_end().ends_with("\u{1b}[?1049l"),
                "{who}: ekran geri alınmadı: {:?}",
                &out[out.len().saturating_sub(60)..]
            );
            assert_eq!(
                out.contains("\u{1b}[?2004h"),
                !read_only,
                "{who}: bracketed paste"
            );
            assert_eq!(out.contains("\u{1b}[?2004l"), !read_only, "{who}");
            assert!(out.contains("canlı"), "{who}: durum çubuğu 'canlı' demiyor");
            assert_eq!(out.contains("i yaz"), !read_only, "{who}: girdi ipucu");
        }
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[test]
fn route_watch_dispatches_known_forms_and_delegates_the_rest() {
    use cops_cli::{route, Route};
    let a = |v: &[&str]| -> Vec<OsString> { v.iter().map(OsString::from).collect() };
    match route(&a(&["watch", "acme:s1", "--port", "28765", "--once"])) {
        Route::Watch(w) => {
            assert_eq!(w.target, "acme:s1");
            assert_eq!(w.port, 28765);
            assert!(w.once);
        }
        r => panic!("beklenen Route::Watch: {r:?}"),
    }
    match route(&a(&["watch", "s1"])) {
        Route::Watch(w) => assert_eq!(w.port, DEFAULT_PORT),
        r => panic!("{r:?}"),
    }
    assert!(matches!(
        route(&a(&["watch", "--yok-boyle-bayrak", "s1"])),
        Route::Delegate(_)
    ));
    assert!(matches!(route(&a(&["watch"])), Route::Delegate(_)));
}

// ── Route::Watch anahtar kapısı + derlenmiş `cops-rs` ikilisi üzerinden uçtan uca (yalıtık durum dizini, sahte panel;
//    `watch` tmux'a değil panel REST/WS'ine konuşur, bu yüzden tmux soketi gerekmez) ──

/// COPS_PY olarak verilen sahte Python CLI'ı: çağrıldığını işaret dosyasına yazar.
fn fake_py(d: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = d.join("fake_cops_py");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\necho \"$@\" > {}/py_called\necho PY-DELEGATED\n",
            d.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn cops_rs_cmd(d: &Path, py: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_cops-rs"));
    c.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", d)
        .env("CLAUDEOPS_DIR", d)
        .env("COPS_PY", py)
        .env("CLAUDEOPS_DIAG_LOG", d.join("diag.log"))
        .env("COLUMNS", "80")
        .env("LINES", "24");
    c
}

#[test]
fn watch_gate_closed_delegates_to_python_and_open_runs_rust() {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let port = panel_server(stop.clone());
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("web.token"), "tok\n").unwrap();
    let py = fake_py(d.path());
    let port_s = port.to_string();
    let args = [
        "watch",
        "h:s",
        "--once",
        "--plain",
        "--transport",
        "rest",
        "--port",
        &port_s,
    ];

    // anahtar KAPALI (dosya yok): Python'a devir
    let o = cops_rs_cmd(d.path(), &py).args(args).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("PY-DELEGATED"),
        "devredilmedi: {out:?} {:?}",
        o.stderr
    );
    assert!(!out.contains("MERHABA-DUNYA"), "Rust koştu: {out:?}");
    let called = std::fs::read_to_string(d.path().join("py_called")).unwrap();
    assert!(called.starts_with("watch h:s --once"), "{called:?}");
    std::fs::remove_file(d.path().join("py_called")).unwrap();

    // anahtar AÇIK (dosya var): Rust koşar, Python çağrılmaz
    std::fs::write(d.path().join("front_cli_watch"), "").unwrap();
    let o = cops_rs_cmd(d.path(), &py).args(args).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(o.status.code(), Some(0), "{out:?} {:?}", o.stderr);
    assert!(
        out.contains("MERHABA-DUNYA") && out.contains("ikinci satir"),
        "{out:?}"
    );
    assert!(!out.contains("PY-DELEGATED"));
    assert!(!d.path().join("py_called").exists(), "Python çağrıldı");

    // anahtar açık, tanınmayan biçim: yine Python'a
    let o = cops_rs_cmd(d.path(), &py)
        .args(["watch", "--yok-boyle-bayrak", "h:s"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("PY-DELEGATED"));

    // anahtar açık, etkileşimli: gerçek pty altında ikili çizer ve çıkar
    let _ = std::fs::remove_file(d.path().join("py_called"));
    let mut c = cops_rs_cmd(d.path(), &py);
    c.args(["watch", "h:s", "--transport", "rest", "--port", &port_s]);
    let (out, code) = run_in_pty(c, "MERHABA-DUNYA", "q");
    assert_eq!(code, 0, "{out:?}");
    assert!(out.starts_with("\u{1b}[?1049h"), "{out:?}");
    assert!(
        out.contains("MERHABA-DUNYA") && out.trim_end().ends_with("\u{1b}[?1049l"),
        "{out:?}"
    );
    assert!(!d.path().join("py_called").exists());
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
}
