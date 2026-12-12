//! Ortak test ortamı: yalıtık HOME + CLAUDEOPS_DIR, eklenti kapalı, `PATH` başında sahte `systemctl` (çağrıları günlüğe
//! yazar, `FAKE_SC_FAIL` içindeki komutta 1 döner; `is-active`/`is-enabled` `FAKE_SC_STATE`, varsayılan 3 = durmuş). Gerçek `systemctl`e ulaşılamaz: sahte olan PATH'te ilk sıradadır ve
//! testler yalnız salt okuma yollarında Python'u koşar.
#![allow(dead_code)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

pub fn py_cops() -> PathBuf {
    repo().join("py/cops")
}

pub fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_cops-rs"))
}

/// Gerçek kullanıcının Python site tabanı (sahte HOME altında `websockets` vb. bulunsun; yalnız okunur).
pub fn user_base() -> String {
    static B: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    B.get_or_init(|| {
        let o = Command::new("/usr/bin/python3")
            .args(["-c", "import site; print(site.getuserbase())"])
            .output()
            .unwrap();
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    })
    .clone()
}

pub struct Sandbox {
    pub t: tempfile::TempDir,
}

impl Sandbox {
    pub fn new() -> Sandbox {
        let t = tempfile::tempdir().unwrap();
        for d in ["home/.config/systemd/user", "state", "fakebin"] {
            std::fs::create_dir_all(t.path().join(d)).unwrap();
        }
        let sc = t.path().join("fakebin/systemctl");
        write_exe(
            &sc,
            "#!/bin/sh\necho \"$*\" >> \"$FAKE_SC_LOG\"\ncase \"$2\" in is-active|is-enabled) exit \"${FAKE_SC_STATE:-3}\";; esac\ncase \" $FAKE_SC_FAIL \" in *\" $2 \"*) exit 1;; esac\nexit 0\n",
        );
        Sandbox { t }
    }

    pub fn home(&self) -> PathBuf {
        self.t.path().join("home")
    }
    pub fn state(&self) -> PathBuf {
        self.t.path().join("state")
    }
    pub fn unit_dir(&self) -> PathBuf {
        self.home().join(".config/systemd/user")
    }
    pub fn sc_log(&self) -> PathBuf {
        self.t.path().join("sc.log")
    }

    /// Salt okuma `show` dışındaki systemctl çağrıları.
    pub fn sc_changes(&self) -> String {
        std::fs::read_to_string(self.sc_log())
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.starts_with("--user show "))
            .collect()
    }

    pub fn cmd(&self, prog: &Path) -> Command {
        let mut c = Command::new(prog);
        c.env_clear()
            .env("HOME", self.home())
            .env("CLAUDEOPS_DIR", self.state())
            .env("CLAUDEOPS_EXTENSIONS", "off")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.t.path().join("fakebin").display()),
            )
            .env("LANG", "C.UTF-8")
            .env("FAKE_SC_LOG", self.sc_log())
            .env("COPS_PY", py_cops())
            .env("PYTHONUSERBASE", user_base())
            .current_dir(self.t.path());
        c
    }

    pub fn run<I, S>(&self, prog: &Path, args: I) -> Output
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.cmd(prog).args(args).output().unwrap()
    }

    pub fn exe(&self, p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        write_exe(p, "#!/bin/sh\n");
    }
}

/// Çalıştırılacak betik: yazma tanıtıcısı test sürecinde HİÇ açılmasın diye ayrı süreçle yazılır (paralel bir test iş
/// parçacığının `fork`u açık tanıtıcıyı kopyalarsa `exec` "Text file busy" ile düşer).
pub fn write_exe(path: &Path, body: &str) {
    let mut c = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut c.stdin.take().unwrap(), body.as_bytes()).unwrap();
    assert!(
        c.wait().unwrap().success(),
        "betik yazılamadı: {}",
        path.display()
    );
}

pub fn same(a: &Output, b: &Output, what: &str) {
    assert_eq!(
        (
            a.status.code(),
            String::from_utf8_lossy(&a.stdout),
            String::from_utf8_lossy(&a.stderr)
        ),
        (
            b.status.code(),
            String::from_utf8_lossy(&b.stdout),
            String::from_utf8_lossy(&b.stderr)
        ),
        "{what}"
    );
}

/// Bağlı (dolu) ve boş iki loopback portu.
pub fn ports() -> (std::net::TcpListener, String, String) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy = l.local_addr().unwrap().to_string();
    let free = {
        let x = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        x.local_addr().unwrap().to_string()
    };
    (l, busy, free)
}

/// Sahte panel: YALNIZ 127.0.0.1:0 (test içinde); gelen her isteği (istek satırı, seçili başlıklar, gövde) kaydeder, yanıtı `handler` üretir.
pub mod fake {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// `(yöntem+yol, [(başlık adı küçük harf, değer)] yalnız authorization/content-type/content-length/host, gövde)`.
    pub type Seen = (String, Vec<(String, String)>, Vec<u8>);
    type Handler = Box<dyn Fn(&str, &[u8]) -> Vec<u8> + Send>;

    pub struct Fake {
        pub port: u16,
        log: Arc<Mutex<Vec<Seen>>>,
        handler: Arc<Mutex<Handler>>,
    }

    impl Fake {
        pub fn new() -> Fake {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            let log: Arc<Mutex<Vec<Seen>>> = Arc::new(Mutex::new(Vec::new()));
            let handler: Arc<Mutex<Handler>> =
                Arc::new(Mutex::new(Box::new(|_, _| http(200, b"{}"))));
            let (lg, h) = (log.clone(), handler.clone());
            std::thread::spawn(move || {
                for s in l.incoming() {
                    let Ok(mut s) = s else { break };
                    let mut buf = Vec::new();
                    let mut t = [0u8; 8192];
                    let end = loop {
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break p;
                        }
                        match s.read(&mut t) {
                            Ok(0) | Err(_) => break buf.len(),
                            Ok(n) => buf.extend_from_slice(&t[..n]),
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..end.min(buf.len())]).into_owned();
                    let mut lines = head.split("\r\n");
                    let first: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
                    let req = format!(
                        "{} {}",
                        first.first().unwrap_or(&""),
                        first.get(1).unwrap_or(&"")
                    );
                    let mut hs = Vec::new();
                    for l in lines {
                        if let Some((k, v)) = l.split_once(':') {
                            let k = k.trim().to_ascii_lowercase();
                            if ["authorization", "content-type", "content-length", "host"]
                                .contains(&k.as_str())
                            {
                                hs.push((k, v.trim().to_string()));
                            }
                        }
                    }
                    hs.sort();
                    let clen: usize = hs
                        .iter()
                        .find(|(k, _)| k == "content-length")
                        .and_then(|(_, v)| v.parse().ok())
                        .unwrap_or(0);
                    let mut body = buf.get(end + 4..).unwrap_or(&[]).to_vec();
                    while body.len() < clen {
                        match s.read(&mut t) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => body.extend_from_slice(&t[..n]),
                        }
                    }
                    let reply = (h.lock().unwrap())(&req, &body);
                    lg.lock().unwrap().push((req, hs, body));
                    let _ = s.write_all(&reply);
                }
            });
            Fake { port, log, handler }
        }

        pub fn set(&self, f: impl Fn(&str, &[u8]) -> Vec<u8> + Send + 'static) {
            *self.handler.lock().unwrap() = Box::new(f);
        }

        pub fn take(&self) -> Vec<Seen> {
            std::mem::take(&mut *self.log.lock().unwrap())
        }
    }

    pub fn http_ct(status: u16, ctype: &str, body: &[u8]) -> Vec<u8> {
        let mut v = format!("HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
        v.extend_from_slice(body);
        v
    }

    pub fn http(status: u16, body: &[u8]) -> Vec<u8> {
        http_ct(status, "application/json", body)
    }

    /// Dinleyicisi olmayan bir port.
    pub fn free_port() -> u16 {
        let x = TcpListener::bind("127.0.0.1:0").unwrap();
        x.local_addr().unwrap().port()
    }
}
