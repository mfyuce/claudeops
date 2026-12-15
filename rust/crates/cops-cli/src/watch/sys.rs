//! `cops watch` dış dünyası: loginctl/wmctrl komut kapısı (`Exec`), ekran kilidi kapısı, pencere öne getirme ve
//! gerçek loopback paneli. Süreç ÖLDÜRME yok: zaman aşımında çocuk bırakılır (loginctl/wmctrl kısa komutlardır).
use super::size::{NetErr, Panel};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Bir komutun çıktısı.
#[derive(Debug, Clone, Default)]
pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Komut kapısı. `None` = çalışmadı/zaman aşımı (Python'da `OSError`/`SubprocessError`).
pub trait Exec {
    fn run(&self, argv: &[&str], display: Option<&str>) -> Option<Out>;
}

/// Gerçek komutlar (`subprocess.run(capture_output, timeout=…)`).
pub struct RealExec {
    pub timeout: Duration,
}

impl Exec for RealExec {
    fn run(&self, argv: &[&str], display: Option<&str>) -> Option<Out> {
        let mut c = Command::new(argv.first()?);
        c.args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(d) = display {
            c.env("DISPLAY", d);
        }
        let mut ch = c.spawn().ok()?;
        let t0 = Instant::now();
        loop {
            match ch.try_wait().ok()? {
                Some(_) => break,
                None if t0.elapsed() >= self.timeout => return None,
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        let o = ch.wait_with_output().ok()?;
        Some(Out {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        })
    }
}

/// `web._screen_locked`: bu kullanıcının İLK oturumu (`$3==kullanıcı`) için `LockedHint`. True=kilitli, False=açık, None=belirsiz.
/// Python bash boru hattı: oturum bulunamazsa `show-session` boş argümanla koşar, çıktı eşleşmez => None; burada doğrudan None.
pub fn screen_locked(ex: &dyn Exec, user: &str) -> Option<bool> {
    let ls = ex.run(&["loginctl", "--no-legend", "list-sessions"], None)?;
    let sid = ls.stdout.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.get(2) == Some(&user)).then(|| f[0].to_string())
    })?;
    let out = ex.run(
        &["loginctl", "show-session", &sid, "-p", "LockedHint"],
        None,
    )?;
    if out.stdout.contains("LockedHint=yes") {
        Some(true)
    } else if out.stdout.contains("LockedHint=no") {
        Some(false)
    } else {
        None
    }
}

const GRAPHICAL: [&str; 3] = ["x11", "wayland", "mir"];

/// `graphical_session.status` çekirdeği (ayar alanları hariç).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GraphStatus {
    pub ok: bool,
    pub own: Option<Own>,
    pub active_user: String,
    pub other_active: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Own {
    pub id: String,
    pub active: bool,
    pub typ: String,
    pub locked: Option<bool>,
}

struct Row {
    id: String,
    user: String,
    seat: String,
}

fn rows(ex: &dyn Exec) -> Vec<Row> {
    let Some(r) = ex.run(&["loginctl", "--no-legend", "list-sessions"], None) else {
        return vec![];
    };
    if r.code != 0 {
        return vec![];
    }
    r.stdout
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            (p.len() >= 3 && !p[0].is_empty() && p[0].bytes().all(|b| b.is_ascii_digit())).then(
                || Row {
                    id: p[0].into(),
                    user: p[2].into(),
                    seat: p[3..]
                        .iter()
                        .find(|x| x.starts_with("seat"))
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                },
            )
        })
        .collect()
}

fn props(ex: &dyn Exec, sid: &str) -> Vec<(String, String)> {
    let Some(r) = ex.run(
        &[
            "loginctl",
            "show-session",
            sid,
            "-p",
            "Active",
            "-p",
            "LockedHint",
            "-p",
            "Type",
            "-p",
            "State",
        ],
        None,
    ) else {
        return vec![];
    };
    if r.code != 0 {
        return vec![];
    }
    r.stdout
        .lines()
        .map(|l| {
            let (k, _, v) = l.partition_once();
            (k.trim().to_string(), v.trim().to_string())
        })
        .collect()
}

trait Part {
    fn partition_once(&self) -> (&str, &str, &str);
}
impl Part for str {
    fn partition_once(&self) -> (&str, &str, &str) {
        match self.split_once('=') {
            Some((a, b)) => (a, "=", b),
            None => (self, "", ""),
        }
    }
}

fn get<'a>(p: &'a [(String, String)], k: &str) -> Option<&'a str> {
    p.iter()
        .rev()
        .find(|(a, _)| a == k)
        .map(|(_, v)| v.as_str())
}

/// `graphical_session.status(run, user)`.
pub fn graph_status(ex: &dyn Exec, me: &str) -> GraphStatus {
    let mut out = GraphStatus::default();
    let rs = rows(ex);
    let mine = rs.iter().position(|s| {
        s.user == me
            && !s.seat.is_empty()
            && get(&props(ex, &s.id), "Type").is_some_and(|t| GRAPHICAL.contains(&t))
    });
    for (i, s) in rs.iter().enumerate() {
        let p = props(ex, &s.id);
        let active = get(&p, "Active") == Some("yes");
        if active && !s.seat.is_empty() {
            out.active_user = s.user.clone();
        }
        if Some(i) == mine {
            let lk = get(&p, "LockedHint");
            out.own = Some(Own {
                id: s.id.clone(),
                active,
                typ: get(&p, "Type").unwrap_or("").into(),
                locked: match lk {
                    Some("yes") => Some(true),
                    Some("no") => Some(false),
                    _ => None,
                },
            });
        }
    }
    out.other_active = !out.active_user.is_empty() && out.active_user != me;
    out.ok = out.own.is_some();
    if !out.ok {
        out.error = Some("no_own_session".into());
    }
    out
}

/// `mirrors.focus_window`: `wmctrl -F -a <host:ad>` (tam başlık eşleşmesi), en iyi çaba.
pub fn focus_window(ex: &dyn Exec, spec: &str, display: &str) -> bool {
    ex.run(&["wmctrl", "-F", "-a", spec], Some(display))
        .is_some_and(|o| o.code == 0)
}

/// Gerçek panel: yalnız 127.0.0.1, token dosyadan, `Authorization: Bearer`.
pub struct LoopbackPanel {
    pub port: u16,
    pub token_file: PathBuf,
    pub timeout: Duration,
}

impl Panel for LoopbackPanel {
    fn token(&self) -> Result<String, String> {
        match std::fs::read_to_string(&self.token_file) {
            Err(e) => Err(format!(
                "{}: okunamadı: {} (panel bu kullanıcıyla hiç çalıştı mı?)",
                self.token_file.display(),
                e
            )),
            Ok(t) if t.trim().is_empty() => Err(format!("{} boş", self.token_file.display())),
            Ok(t) => Ok(t.trim().to_string()),
        }
    }
    fn post_resize(&self, _token: &str, body: &str) -> Result<Vec<u8>, NetErr> {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut c = cops_loopback::Client::new(addr, &self.token_file);
        c.timeout = self.timeout;
        match c.request("POST", "/api/term/resize", Some(body.as_bytes())) {
            Ok(r) if (200..300).contains(&r.status) => Ok(r.body),
            Ok(r) => Err(NetErr::Http(r.status)),
            Err(e) => Err(NetErr::Other(format!("{e:?}"))),
        }
    }
}
