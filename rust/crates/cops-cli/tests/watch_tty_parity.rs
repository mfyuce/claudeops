//! `watch.py` `Keys`: Rust <-> Python (GERÇEK sınıf), gerçek pty: nitelik durumları, ham geçiş, UTF-8 bölünmesi, geri yükleme.
use cops_cli::watch::tty::Keys;
use serde_json::{json, Value};
use std::os::fd::RawFd;
use std::path::Path;
use std::process::{Command, Stdio};

fn oracle(steps: Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_tty_oracle.py")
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
    use std::io::Write;
    ch.stdin
        .take()
        .unwrap()
        .write_all(json!({"steps": steps}).to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "oracle: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn st(fd: RawFd) -> Value {
    let mut t: libc::termios = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::tcgetattr(fd, &mut t) }, 0);
    json!([
        t.c_iflag as u64,
        t.c_lflag as u64,
        t.c_cc[libc::VMIN] as u64,
        t.c_cc[libc::VTIME] as u64
    ])
}

fn hex(b: &str) -> Vec<u8> {
    (0..b.len() / 2)
        .map(|i| u8::from_str_radix(&b[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn rust(steps: &Value) -> Value {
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
    let mut before: libc::termios = unsafe { std::mem::zeroed() };
    unsafe { libc::tcgetattr(s, &mut before) };
    let mut keys = Some(Keys::enter(s));
    let mut out = vec![];
    for step in steps.as_array().unwrap() {
        let a = step.as_array().unwrap();
        match a[0].as_str().unwrap() {
            "state" => out.push(st(s)),
            "pt" => {
                keys.as_mut()
                    .unwrap()
                    .set_passthrough(a[1].as_bool().unwrap());
                out.push(st(s));
            }
            "write" => {
                let b = hex(a[1].as_str().unwrap());
                assert_eq!(
                    unsafe { libc::write(m, b.as_ptr().cast(), b.len()) },
                    b.len() as isize
                );
                out.push(Value::Null);
            }
            "read" => {
                let want = a[1].as_u64().unwrap() as usize;
                let (mut got, end) = (
                    String::new(),
                    std::time::Instant::now() + std::time::Duration::from_secs(1),
                );
                while got.chars().count() < want && std::time::Instant::now() < end {
                    got += &keys.as_mut().unwrap().poll();
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                out.push(json!(got));
            }
            "exit" => {
                keys = None;
                let mut now: libc::termios = unsafe { std::mem::zeroed() };
                unsafe { libc::tcgetattr(s, &mut now) };
                let same = now.c_iflag == before.c_iflag
                    && now.c_oflag == before.c_oflag
                    && now.c_cflag == before.c_cflag
                    && now.c_lflag == before.c_lflag
                    && now.c_cc == before.c_cc;
                out.push(json!(same));
            }
            x => panic!("{x}"),
        }
    }
    drop(keys);
    unsafe {
        libc::close(m);
        libc::close(s);
    }
    Value::Array(out)
}

fn same(steps: Value) {
    assert_eq!(rust(&steps), oracle(steps.clone()), "{steps}");
}

#[test]
fn cbreak_passthrough_and_restore() {
    same(json!([
        ["state"],
        ["pt", true],
        ["pt", false],
        ["pt", true],
        ["exit"]
    ]));
}

#[test]
fn utf8_enter_and_signals_bytes() {
    same(json!([
        ["write", "c59fc49f"],
        ["read", 2],
        ["write", "0d"],
        ["read", 1],
        ["pt", true],
        ["write", "0d0313"],
        ["read", 3],
        ["pt", false],
        ["exit"]
    ]));
}

#[test]
fn split_multibyte_and_invalid_bytes() {
    same(json!([
        ["write", "c5"],
        ["read", 0],
        ["write", "9f"],
        ["read", 1],
        ["write", "ff41"],
        ["read", 1],
        ["exit"]
    ]));
}

#[test]
fn not_a_tty_is_inert() {
    let mut k = Keys::enter(-1);
    assert!(!k.active());
    k.set_passthrough(true);
    assert_eq!(k.poll(), "");
    let (r, w_) = {
        let mut p = [0; 2];
        assert_eq!(unsafe { libc::pipe(p.as_mut_ptr()) }, 0);
        (p[0], p[1])
    };
    let mut k = Keys::enter(r);
    assert!(!k.active());
    assert_eq!(k.poll(), "");
    unsafe {
        libc::close(r);
        libc::close(w_);
    }
}
