//! `graphical_session.py` Rust karşılığı: kendi grafik oturumumuzu (X11/seat) öne al, kilitle, kilidini aç (`loginctl`).
//!
//! Güvenlik kuralları Python ile AYNI: oturum YALNIZ `whoami` hesabından çözülür; argv'ye istemciden gelen HİÇBİR değer girmez
//! (oturum no `loginctl` çıktısından okunur, yalnız rakam kabul edilir); `lock`/`unlock` açık onayla (`confirm`); `unlock`
//! `remote_desktop.unlock=off` ile tümden kapatılabilir; başka kullanıcı aktifse `activate` onaysız geçmez.
//! `confirm` (ve uçtaki `actor`) çağıranın beyanıdır, insan olduğunu kanıtlamaz: panel token'ını tutan herkes kilidi açabilir.
//!
//! Saf mantık: dış dünya ([`Env`]) enjekte edilir, testler gerçek `loginctl`e dokunmaz. Yanıt anahtar sırası Python sözlükleriyle
//! aynıdır (JSON bayt eşitliği).
use cops_state::{Json, Map};

/// `GRAPHICAL_TYPES`.
const GRAPHICAL_TYPES: [&str; 3] = ["x11", "wayland", "mir"];

/// Bir komutun sonucu (`subprocess.CompletedProcess`'in kullanılan alanları).
pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Dış dünya: komut çalıştırma, uyku, tek yönlü saat. `run` hatası = Python istisna sınıf adı (ör. `TimeoutExpired`).
pub trait Env {
    fn run(&self, argv: &[&str]) -> Result<Out, String>;
    fn sleep(&self, secs: f64);
    /// Tek yönlü saniye (Python `time.monotonic`).
    fn now(&self) -> f64;
}

/// Ayarlar (`settings.json`) ve hesap: [`status`]/[`activate`]/[`set_lock`] girdisi.
pub struct Cfg<'a> {
    pub user: &'a str,
    /// `session_auto_activate` açık mı (`auto_activate_enabled`).
    pub auto: bool,
    /// `remote_desktop.unlock` kapalı değil mi (`unlock_enabled`).
    pub unlock_enabled: bool,
}

/// `auto_activate_enabled`: yalnız açık "on" sözcükleri (Python `str(v if v is not None else "")`).
pub fn auto_activate_enabled(settings: &Json) -> bool {
    let v = settings.get("session_auto_activate");
    let s = match v {
        None | Some(Json::Null) => String::new(),
        Some(Json::Str(s)) => s.clone(),
        Some(other) => cops_state::pycompat::repr(other),
    };
    matches!(
        s.trim().to_lowercase().as_str(),
        "on" | "1" | "true" | "yes"
    )
}

/// `unlock_enabled`, kapalıya düşer: yok/null/boş ve açık "on" sözcükleri (JSON `true` dahil) = AÇIK; diğer HER değer (yazım
/// hatası, sayı) = KAPALI. Nesne olmayan `remote_desktop` bloğu = AÇIK.
pub fn unlock_enabled(settings: &Json) -> bool {
    let v = match settings.get("remote_desktop") {
        Some(Json::Object(m)) => m.get("unlock"),
        _ => None,
    };
    match v {
        None | Some(Json::Null) | Some(Json::Bool(true)) => true,
        Some(Json::Str(s)) => matches!(
            s.trim().to_lowercase().as_str(),
            "" | "on" | "1" | "true" | "yes"
        ),
        Some(_) => false,
    }
}

struct Row {
    id: String,
    user: String,
    seat: String,
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn sessions(env: &dyn Env) -> Result<Vec<Row>, String> {
    let r = env.run(&["loginctl", "--no-legend", "list-sessions"])?;
    let mut rows = Vec::new();
    if r.code != 0 {
        return Ok(rows);
    }
    for line in r.stdout.lines() {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() >= 3 && digits(p[0]) {
            let seat = p[3..]
                .iter()
                .find(|x| x.starts_with("seat"))
                .map_or("", |x| *x);
            rows.push(Row {
                id: p[0].into(),
                user: p[2].into(),
                seat: seat.into(),
            });
        }
    }
    Ok(rows)
}

fn props(env: &dyn Env, sid: &str) -> Result<Vec<(String, String)>, String> {
    let r = env.run(&[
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
    ])?;
    let mut out = Vec::new();
    if r.code == 0 {
        for line in r.stdout.lines() {
            let (k, _, v) = partition(line, '=');
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    Ok(out)
}

fn partition(s: &str, sep: char) -> (&str, bool, &str) {
    match s.split_once(sep) {
        Some((a, b)) => (a, true, b),
        None => (s, false, ""),
    }
}

fn prop<'a>(p: &'a [(String, String)], k: &str) -> Option<&'a str> {
    // Python sözlüğü: aynı anahtar tekrarlanırsa SONUNCU kazanır.
    p.iter()
        .rev()
        .find(|(a, _)| a == k)
        .map(|(_, v)| v.as_str())
}

/// `status()` sonucunun yapılandırılmış hâli (JSON'a [`Status::to_json`] ile çevrilir).
pub struct Status {
    pub ok: bool,
    pub own: Option<Own>,
    pub active_user: String,
    pub other_active: bool,
    pub auto: bool,
    pub unlock_enabled: bool,
    pub error: Option<String>,
}

pub struct Own {
    pub id: String,
    pub active: bool,
    pub typ: String,
    /// `True`/`False`/`None`.
    pub locked: Option<bool>,
}

fn opt_bool(b: Option<bool>) -> Json {
    b.map_or(Json::Null, Json::Bool)
}

impl Status {
    pub fn to_json(&self) -> Json {
        let mut m = Map::new();
        m.insert("ok".into(), Json::Bool(self.ok));
        m.insert(
            "own".into(),
            match &self.own {
                None => Json::Null,
                Some(o) => {
                    let mut om = Map::new();
                    om.insert("id".into(), Json::from(o.id.clone()));
                    om.insert("active".into(), Json::Bool(o.active));
                    om.insert("type".into(), Json::from(o.typ.clone()));
                    om.insert("locked".into(), opt_bool(o.locked));
                    Json::Object(om)
                }
            },
        );
        m.insert("active_user".into(), Json::from(self.active_user.clone()));
        m.insert("other_active".into(), Json::Bool(self.other_active));
        m.insert("auto".into(), Json::Bool(self.auto));
        m.insert("unlock_enabled".into(), Json::Bool(self.unlock_enabled));
        if let Some(e) = &self.error {
            m.insert("error".into(), Json::from(e.clone()));
        }
        Json::Object(m)
    }
}

/// `status()`: asla fırlatmaz.
pub fn status(env: &dyn Env, cfg: &Cfg) -> Status {
    let mut out = Status {
        ok: false,
        own: None,
        active_user: String::new(),
        other_active: false,
        auto: cfg.auto,
        unlock_enabled: cfg.unlock_enabled,
        error: None,
    };
    let res: Result<(), String> = (|| {
        let rows = sessions(env)?;
        // Hesabın İLK oturumu değil, SEAT'li GRAFİK oturumu (ssh/tty oturumu yanlış hedef olmasın).
        let mut mine: Option<usize> = None;
        for (i, s) in rows.iter().enumerate() {
            if s.user == cfg.user && !s.seat.is_empty() {
                let p = props(env, &s.id)?;
                if prop(&p, "Type").is_some_and(|t| GRAPHICAL_TYPES.contains(&t)) {
                    mine = Some(i);
                    break;
                }
            }
        }
        for (i, s) in rows.iter().enumerate() {
            let p = props(env, &s.id)?;
            let active = prop(&p, "Active") == Some("yes");
            if active && !s.seat.is_empty() {
                out.active_user = s.user.clone();
            }
            if Some(i) == mine {
                let locked = match prop(&p, "LockedHint") {
                    Some("yes") => Some(true),
                    Some("no") => Some(false),
                    _ => None,
                };
                out.own = Some(Own {
                    id: s.id.clone(),
                    active,
                    typ: prop(&p, "Type").unwrap_or("").to_string(),
                    locked,
                });
            }
        }
        out.other_active = !out.active_user.is_empty() && out.active_user != cfg.user;
        out.ok = out.own.is_some();
        if !out.ok {
            out.error = Some("no_own_session".into());
        }
        Ok(())
    })();
    if let Err(e) = res {
        out.error = Some(e);
    }
    out
}

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

fn tail200(r: &Out, fallback: &str) -> String {
    let t = if r.stderr.is_empty() {
        &r.stdout
    } else {
        &r.stderr
    };
    let t = t.trim();
    let chars: Vec<char> = t.chars().collect();
    let s: String = chars[chars.len().saturating_sub(200)..].iter().collect();
    if s.is_empty() {
        fallback.into()
    } else {
        s
    }
}

/// `activate(confirm)`: kendi oturumumuzu öne al; kilidi AÇMAZ.
pub fn activate(env: &dyn Env, cfg: &Cfg, confirm: bool) -> Json {
    let st = status(env, cfg);
    let Some(own) = st.own.as_ref().filter(|_| st.ok) else {
        return obj(vec![
            ("ok", Json::Bool(false)),
            (
                "error",
                Json::from(st.error.clone().unwrap_or_else(|| "no_own_session".into())),
            ),
        ]);
    };
    if own.active {
        return obj(vec![
            ("ok", Json::Bool(true)),
            ("already", Json::Bool(true)),
            ("locked", opt_bool(own.locked)),
        ]);
    }
    if st.other_active && !confirm {
        return obj(vec![
            ("ok", Json::Bool(false)),
            ("need_confirm", Json::Bool(true)),
            ("active_user", Json::from(st.active_user.clone())),
        ]);
    }
    if !digits(&own.id) {
        return obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from("bad_session_id")),
        ]);
    }
    match env.run(&["loginctl", "activate", &own.id]) {
        Err(e) => obj(vec![("ok", Json::Bool(false)), ("error", Json::from(e))]),
        Ok(r) if r.code != 0 => obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from(tail200(&r, "activate_failed"))),
        ]),
        Ok(_) => {
            let after = status(env, cfg);
            let (ok, locked) = match &after.own {
                Some(o) => (o.active, o.locked),
                None => (false, None),
            };
            obj(vec![("ok", Json::Bool(ok)), ("locked", opt_bool(locked))])
        }
    }
}

/// `set_lock(action, confirm)`: `lock` ya da `unlock`; `wait` saniye boyunca `LockedHint` izlenir.
pub fn set_lock(env: &dyn Env, cfg: &Cfg, action: &str, confirm: bool, wait: f64) -> Json {
    if action != "lock" && action != "unlock" {
        return obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from("bad_action")),
        ]);
    }
    if action == "unlock" && !cfg.unlock_enabled {
        return obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from("unlock_disabled")),
        ]);
    }
    let st = status(env, cfg);
    let Some(own) = st.own.as_ref().filter(|_| st.ok) else {
        return obj(vec![
            ("ok", Json::Bool(false)),
            (
                "error",
                Json::from(st.error.clone().unwrap_or_else(|| "no_own_session".into())),
            ),
        ]);
    };
    let want_locked = action == "lock";
    if own.locked == Some(want_locked) {
        return obj(vec![
            ("ok", Json::Bool(true)),
            ("action", Json::from(action)),
            ("already", Json::Bool(true)),
            ("locked", opt_bool(own.locked)),
        ]);
    }
    if !confirm {
        return obj(vec![
            ("ok", Json::Bool(false)),
            ("need_confirm", Json::Bool(true)),
            ("action", Json::from(action)),
        ]);
    }
    if !digits(&own.id) {
        return obj(vec![
            ("ok", Json::Bool(false)),
            ("error", Json::from("bad_session_id")),
        ]);
    }
    let sub = format!("{action}-session");
    match env.run(&["loginctl", &sub, &own.id]) {
        Err(e) => {
            // Python: istisna `set_lock` dışına çıkar (web.py 500). Rust: aynı kaba yanıt yerine hata alanı.
            return obj(vec![
                ("ok", Json::Bool(false)),
                ("action", Json::from(action)),
                ("error", Json::from(e)),
            ]);
        }
        Ok(r) if r.code != 0 => {
            return obj(vec![
                ("ok", Json::Bool(false)),
                ("action", Json::from(action)),
                (
                    "error",
                    Json::from(tail200(&r, &format!("{action}_failed"))),
                ),
            ]);
        }
        Ok(_) => {}
    }
    let deadline = env.now() + wait;
    let mut locked;
    loop {
        let after = status(env, cfg);
        locked = after.own.as_ref().and_then(|o| o.locked);
        if locked == Some(want_locked) || env.now() >= deadline {
            break;
        }
        env.sleep(0.25);
    }
    obj(vec![
        ("ok", Json::Bool(locked == Some(want_locked))),
        ("action", Json::from(action)),
        ("locked", opt_bool(locked)),
    ])
}

/// Python `getpass.getuser()`: LOGNAME, USER, LNAME, USERNAME ortam değişkenleri, yoksa parola veritabanı.
pub fn current_user() -> String {
    for k in ["LOGNAME", "USER", "LNAME", "USERNAME"] {
        if let Ok(v) = std::env::var(k) {
            if !v.is_empty() {
                return v;
            }
        }
    }
    // SAFETY: getpwuid dönüşü süreç içi statik; hemen kopyalanır, başka iş parçacığı çağrısı bu uçta yok.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() {
            return String::new();
        }
        std::ffi::CStr::from_ptr((*pw).pw_name)
            .to_string_lossy()
            .into_owned()
    }
}

/// Gerçek `loginctl` (Python `subprocess.run(..., timeout=5)`): zaman aşımında YALNIZ kendi çocuğu öldürülür.
pub struct RealEnv {
    start: std::time::Instant,
}

impl Default for RealEnv {
    fn default() -> Self {
        RealEnv {
            start: std::time::Instant::now(),
        }
    }
}

impl Env for RealEnv {
    fn run(&self, argv: &[&str]) -> Result<Out, String> {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let (prog, args) = argv.split_first().ok_or("ValueError")?;
        let mut child = Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => "FileNotFoundError".to_string(),
                std::io::ErrorKind::PermissionDenied => "PermissionError".to_string(),
                _ => "OSError".to_string(),
            })?;
        let mut so = child.stdout.take();
        let mut se = child.stderr.take();
        let h_out = std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(s) = so.as_mut() {
                let _ = s.read_to_end(&mut b);
            }
            b
        });
        let h_err = std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(s) = se.as_mut() {
                let _ = s.read_to_end(&mut b);
            }
            b
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let code = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st.code().unwrap_or(-1),
                Ok(None) if std::time::Instant::now() >= deadline => {
                    // yalnız kendi başlattığımız loginctl çocuğu
                    #[allow(clippy::disallowed_methods)]
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("TimeoutExpired".into());
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(_) => return Err("OSError".into()),
            }
        };
        let out = h_out.join().unwrap_or_default();
        let err = h_err.join().unwrap_or_default();
        Ok(Out {
            code,
            stdout: String::from_utf8_lossy(&out).into_owned(),
            stderr: String::from_utf8_lossy(&err).into_owned(),
        })
    }

    fn sleep(&self, secs: f64) {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs));
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Sahte `loginctl`: oturum tablosu + özellikler; `lock-session`/`activate` durumu değiştirir.
    struct Fake {
        list: String,
        // (id, Active, LockedHint, Type)
        props: RefCell<Vec<(String, String, String, String)>>,
        calls: RefCell<Vec<Vec<String>>>,
        t: RefCell<f64>,
        /// lock-session çağrısı LockedHint'i değiştirsin mi.
        apply: bool,
        fail: Option<i32>,
    }

    impl Fake {
        fn new(list: &str, props: &[(&str, &str, &str, &str)]) -> Fake {
            Fake {
                list: list.into(),
                props: RefCell::new(
                    props
                        .iter()
                        .map(|(a, b, c, d)| {
                            (a.to_string(), b.to_string(), c.to_string(), d.to_string())
                        })
                        .collect(),
                ),
                calls: RefCell::new(vec![]),
                t: RefCell::new(0.0),
                apply: true,
                fail: None,
            }
        }
    }

    impl Env for Fake {
        fn run(&self, argv: &[&str]) -> Result<Out, String> {
            self.calls
                .borrow_mut()
                .push(argv.iter().map(|s| s.to_string()).collect());
            let ok = |s: String| {
                Ok(Out {
                    code: 0,
                    stdout: s,
                    stderr: String::new(),
                })
            };
            match argv {
                ["loginctl", "--no-legend", "list-sessions"] => ok(self.list.clone()),
                ["loginctl", "show-session", id, ..] => {
                    let p = self.props.borrow();
                    let r = p.iter().find(|r| r.0 == *id).cloned().unwrap_or_default();
                    ok(format!(
                        "Active={}\nLockedHint={}\nType={}\nState=active\n",
                        r.1, r.2, r.3
                    ))
                }
                ["loginctl", sub, id] => {
                    if let Some(c) = self.fail {
                        return Ok(Out {
                            code: c,
                            stdout: String::new(),
                            stderr: "boom".into(),
                        });
                    }
                    let mut p = self.props.borrow_mut();
                    if let Some(r) = p.iter_mut().find(|r| r.0 == *id) {
                        match *sub {
                            "lock-session" if self.apply => r.2 = "yes".into(),
                            "unlock-session" if self.apply => r.2 = "no".into(),
                            "activate" => r.1 = "yes".into(),
                            _ => {}
                        }
                    }
                    ok(String::new())
                }
                _ => Err("FileNotFoundError".into()),
            }
        }
        fn sleep(&self, s: f64) {
            *self.t.borrow_mut() += s;
        }
        fn now(&self) -> f64 {
            *self.t.borrow()
        }
    }

    const LIST: &str = "1 1000 me seat0 -\n2 1001 other seat0 -\n3 1000 me - -\n";

    fn cfg(unlock: bool) -> Cfg<'static> {
        Cfg {
            user: "me",
            auto: false,
            unlock_enabled: unlock,
        }
    }

    #[test]
    fn status_picks_seated_graphical_session() {
        let f = Fake::new(
            LIST,
            &[
                ("1", "no", "no", "x11"),
                ("2", "yes", "no", "x11"),
                ("3", "yes", "no", "tty"),
            ],
        );
        let s = status(&f, &cfg(true));
        assert!(s.ok);
        let o = s.own.as_ref().unwrap();
        assert_eq!(o.id, "1");
        assert!(!o.active);
        assert_eq!(s.active_user, "other");
        assert!(s.other_active);
        assert_eq!(
            s.to_json().to_compact(),
            r#"{"ok": true, "own": {"id": "1", "active": false, "type": "x11", "locked": false}, "active_user": "other", "other_active": true, "auto": false, "unlock_enabled": true}"#
        );
    }

    #[test]
    fn status_without_graphical_session_errors() {
        let f = Fake::new("3 1000 me - -\n", &[("3", "yes", "no", "tty")]);
        let s = status(&f, &cfg(true));
        assert!(!s.ok);
        assert_eq!(s.error.as_deref(), Some("no_own_session"));
        // `loginctl` yoksa istisna sınıf adı döner, fırlatmaz.
        struct Broken;
        impl Env for Broken {
            fn run(&self, _: &[&str]) -> Result<Out, String> {
                Err("FileNotFoundError".into())
            }
            fn sleep(&self, _: f64) {}
            fn now(&self) -> f64 {
                0.0
            }
        }
        assert_eq!(
            status(&Broken, &cfg(true)).error.as_deref(),
            Some("FileNotFoundError")
        );
    }

    #[test]
    fn activate_needs_confirm_when_other_active() {
        let f = Fake::new(LIST, &[("1", "no", "no", "x11"), ("2", "yes", "no", "x11")]);
        let r = activate(&f, &cfg(true), false);
        assert_eq!(
            r.to_compact(),
            r#"{"ok": false, "need_confirm": true, "active_user": "other"}"#
        );
        assert!(!f.calls.borrow().iter().any(|c| c[1] == "activate"));
        let r = activate(&f, &cfg(true), true);
        assert_eq!(r.to_compact(), r#"{"ok": true, "locked": false}"#);
        assert!(f
            .calls
            .borrow()
            .iter()
            .any(|c| c == &["loginctl", "activate", "1"]));
    }

    #[test]
    fn activate_already_and_failure() {
        let f = Fake::new(LIST, &[("1", "yes", "yes", "x11")]);
        assert_eq!(
            activate(&f, &cfg(true), false).to_compact(),
            r#"{"ok": true, "already": true, "locked": true}"#
        );
        let mut g = Fake::new(LIST, &[("1", "no", "no", "x11")]);
        g.fail = Some(1);
        assert_eq!(
            activate(&g, &cfg(true), true).to_compact(),
            r#"{"ok": false, "error": "boom"}"#
        );
    }

    #[test]
    fn lock_flow_and_guards() {
        let f = Fake::new(LIST, &[("1", "yes", "no", "x11")]);
        // onay yok
        assert_eq!(
            set_lock(&f, &cfg(true), "lock", false, 2.0).to_compact(),
            r#"{"ok": false, "need_confirm": true, "action": "lock"}"#
        );
        assert!(!f.calls.borrow().iter().any(|c| c[1] == "lock-session"));
        // onaylı kilit
        assert_eq!(
            set_lock(&f, &cfg(true), "lock", true, 2.0).to_compact(),
            r#"{"ok": true, "action": "lock", "locked": true}"#
        );
        // zaten kilitli
        assert_eq!(
            set_lock(&f, &cfg(true), "lock", true, 2.0).to_compact(),
            r#"{"ok": true, "action": "lock", "already": true, "locked": true}"#
        );
        // unlock ayarı kapalıysa hiçbir komut gitmez
        let n = f.calls.borrow().len();
        assert_eq!(
            set_lock(&f, &cfg(false), "unlock", true, 2.0).to_compact(),
            r#"{"ok": false, "error": "unlock_disabled"}"#
        );
        assert_eq!(f.calls.borrow().len(), n);
        assert_eq!(
            set_lock(&f, &cfg(true), "reboot", true, 2.0).to_compact(),
            r#"{"ok": false, "error": "bad_action"}"#
        );
        assert_eq!(
            set_lock(&f, &cfg(true), "unlock", true, 2.0).to_compact(),
            r#"{"ok": true, "action": "unlock", "locked": false}"#
        );
    }

    #[test]
    fn lock_waits_then_gives_up_when_hint_never_changes() {
        let mut f = Fake::new(LIST, &[("1", "yes", "no", "x11")]);
        f.apply = false;
        let r = set_lock(&f, &cfg(true), "lock", true, 2.0);
        assert_eq!(
            r.to_compact(),
            r#"{"ok": false, "action": "lock", "locked": false}"#
        );
        // 2 sn / 0,25 sn aralık: sonsuz döngü yok.
        assert!(*f.t.borrow() >= 2.0 && *f.t.borrow() < 2.5);
    }

    #[test]
    fn settings_words_follow_python() {
        let j = |s: &str| Json::parse(s).unwrap();
        assert!(!auto_activate_enabled(&j("{}")));
        assert!(auto_activate_enabled(&j(
            r#"{"session_auto_activate": " On "}"#
        )));
        assert!(!auto_activate_enabled(&j(
            r#"{"session_auto_activate": "maybe"}"#
        )));
        // yok/null/boş = varsayılan AÇIK; nesne olmayan blok da (eski davranış) açık kalır
        for raw in [
            "{}",
            r#"{"remote_desktop": null}"#,
            r#"{"remote_desktop": "x"}"#,
            r#"{"remote_desktop": {}}"#,
            r#"{"remote_desktop": {"unlock": null}}"#,
            r#"{"remote_desktop": {"unlock": ""}}"#,
        ] {
            assert!(unlock_enabled(&j(raw)), "{raw}");
        }
        let with = |v: &str| j(&format!(r#"{{"remote_desktop": {{"unlock": {v}}}}}"#));
        for v in [
            r#""on""#,
            r#"" On ""#,
            r#""1""#,
            r#""true""#,
            r#""YES""#,
            "true",
        ] {
            assert!(unlock_enabled(&with(v)), "{v}");
        }
        // tanınmayan her değer KAPALI (yazım hatası açık bırakmasın)
        for v in [
            r#""off""#,
            r#""OFF""#,
            r#""0""#,
            r#""false""#,
            r#""no""#,
            "false",
            r#""garbage""#,
            r#""weird""#,
            r#""disabled""#,
            r#""kapalı""#,
            "0",
            "1",
            "1.0",
            "[]",
            "{}",
        ] {
            assert!(!unlock_enabled(&with(v)), "{v}");
        }
    }

    /// Python kehaneti: AYNI sahte `loginctl` senaryoları `py/claudeops/graphical_session.py`'ye verilir, JSON bayt eşit olmalı.
    #[test]
    fn python_oracle_parity() {
        let py = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../py");
        if !py.join("claudeops/graphical_session.py").is_file() {
            return;
        }
        // senaryo: (list, props, action, confirm, unlock_enabled, apply, fail)
        type Sc = (
            &'static str,
            Vec<(&'static str, &'static str, &'static str, &'static str)>,
            &'static str,
            bool,
            bool,
            bool,
            Option<i32>,
        );
        let scs: Vec<Sc> = vec![
            (
                LIST,
                vec![("1", "no", "no", "x11"), ("2", "yes", "no", "x11")],
                "status",
                false,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "no", "no", "x11"), ("2", "yes", "no", "x11")],
                "activate",
                false,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "no", "no", "x11"), ("2", "yes", "no", "x11")],
                "activate",
                true,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "yes", "yes", "wayland")],
                "activate",
                false,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "no", "no", "x11")],
                "activate",
                true,
                true,
                true,
                Some(1),
            ),
            (
                LIST,
                vec![("1", "yes", "no", "x11")],
                "lock",
                false,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "yes", "no", "x11")],
                "lock",
                true,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "yes", "no", "x11")],
                "lock",
                true,
                true,
                false,
                None,
            ),
            (
                LIST,
                vec![("1", "yes", "yes", "x11")],
                "lock",
                true,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "yes", "yes", "x11")],
                "unlock",
                true,
                false,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "yes", "yes", "x11")],
                "unlock",
                true,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "yes", "no", "x11")],
                "lock",
                true,
                true,
                true,
                Some(2),
            ),
            (
                "3 1000 me - -\n",
                vec![("3", "yes", "no", "tty")],
                "status",
                false,
                true,
                true,
                None,
            ),
            (
                LIST,
                vec![("1", "yes", "no", "x11")],
                "reboot",
                true,
                true,
                true,
                None,
            ),
        ];
        let script = r#"
import json, sys
sys.path.insert(0, sys.argv[1])
from claudeops import graphical_session as g
import subprocess
sc = json.load(sys.stdin)
out = []
for s in sc:
    props = {r[0]: list(r[1:]) for r in s["props"]}
    state = {"t": 0.0}
    def run(argv, props=props, s=s):
        cp = lambda code=0, o="", e="": subprocess.CompletedProcess(argv, code, o, e)
        if argv[:3] == ["loginctl", "--no-legend", "list-sessions"]:
            return cp(0, s["list"])
        if argv[1] == "show-session":
            r = props.get(argv[2], ["", "", ""])
            return cp(0, "Active=%s\nLockedHint=%s\nType=%s\nState=active\n" % (r[0], r[1], r[2]))
        if s["fail"] is not None:
            return cp(s["fail"], "", "boom")
        r = props.get(argv[2])
        if r is not None:
            if argv[1] == "lock-session" and s["apply"]: r[1] = "yes"
            elif argv[1] == "unlock-session" and s["apply"]: r[1] = "no"
            elif argv[1] == "activate": r[0] = "yes"
        return cp()
    g.unlock_enabled = lambda s=s: s["unlock"]
    g.auto_activate_enabled = lambda: False
    def sleep(x): state["t"] += x
    import time
    real_mono = time.monotonic
    time.monotonic = lambda: state["t"]
    try:
        if s["op"] == "status": res = g.status(run, "me")
        elif s["op"] == "activate": res = g.activate(s["confirm"], run, "me")
        else: res = g.set_lock(s["op"], s["confirm"], run, "me", 2.0, sleep)
    finally:
        time.monotonic = real_mono
    out.append(json.dumps(res, ensure_ascii=False))
print(json.dumps(out))
"#;
        let input: Vec<serde_json::Value> = scs
            .iter()
            .map(|(l, p, op, c, u, a, f)| {
                serde_json::json!({"list": l, "props": p, "op": op, "confirm": c, "unlock": u, "apply": a, "fail": f})
            })
            .collect();
        let mut child = std::process::Command::new("python3")
            .args(["-I", "-c", script, py.to_str().unwrap()])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(serde_json::to_string(&input).unwrap().as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success(), "python kehaneti çalışmadı");
        let want: Vec<String> = serde_json::from_slice(&o.stdout).unwrap();
        for (i, (l, p, op, c, u, a, f)) in scs.iter().enumerate() {
            let mut fk = Fake::new(l, p);
            fk.apply = *a;
            fk.fail = *f;
            let cfg = Cfg {
                user: "me",
                auto: false,
                unlock_enabled: *u,
            };
            let got = match *op {
                "status" => status(&fk, &cfg).to_json(),
                "activate" => activate(&fk, &cfg, *c),
                other => set_lock(&fk, &cfg, other, *c, 2.0),
            }
            .to_compact();
            // Python `status()` `auto` alanı sahte; yalnız `status` senaryosunda `unlock_enabled`/`auto` Python'da ayardan gelir:
            // bu yüzden iki tarafta da aynı değerler verildi (auto=false, unlock=u).
            assert_eq!(got, want[i], "senaryo {i}: {op}");
        }
    }
}
