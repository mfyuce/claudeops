//! `kill.rs` ve `trust.rs` testleri: sahte `Os`/`Env`/`TrustIo`. Gerçek oturum/tmux YOK; tek gerçek süreç testi KENDİ ürettiği `sleep` çocuğudur.
#![allow(clippy::field_reassign_with_default)]
use cops_ep_session::kill::{
    kill_scanned, kill_session, kill_session_and_parent, Env, LibcOs, Os, ProcErr,
};
use cops_ep_session::trust::{handle, is_trust_dialog, yes_moves, yes_option, Trust, TrustIo};
use cops_ep_session::KillResult;
use std::cell::RefCell;
use std::collections::HashMap;

// ---------- kill ----------
#[derive(Default)]
struct FakeOs {
    log: RefCell<Vec<String>>,
    ct: HashMap<u32, f64>,
    exits_on_term: bool,
    parent: Option<(u32, f64)>,
}
impl Os for FakeOs {
    fn create_time(&self, pid: u32) -> Result<f64, ProcErr> {
        self.ct.get(&pid).copied().ok_or(ProcErr::NoSuch)
    }
    fn term(&self, pid: u32, _ct: f64) -> Result<(), ProcErr> {
        self.log.borrow_mut().push(format!("term {pid}"));
        Ok(())
    }
    fn kill9(&self, pid: u32, _ct: f64) -> Result<(), ProcErr> {
        self.log.borrow_mut().push(format!("kill9 {pid}"));
        Ok(())
    }
    fn wait(&self, pid: u32, secs: f64) -> bool {
        self.log.borrow_mut().push(format!("wait {pid} {secs}"));
        self.exits_on_term && secs == 10.0
    }
    fn parent_bash(&self, _pid: u32) -> Option<(u32, f64)> {
        self.parent
    }
}
struct FakeEnv<'a> {
    log: &'a RefCell<Vec<String>>,
    bg: Option<u32>,
    tmux: bool,
    outer: Vec<(u32, f64)>,
}
impl Env for FakeEnv<'_> {
    fn bg_pid(&self, _: u32) -> Option<u32> {
        self.bg
    }
    fn tmux_backed(&self, _: u32) -> bool {
        self.tmux
    }
    fn outer_windows(&self, n: &str) -> Vec<(u32, f64)> {
        self.log.borrow_mut().push(format!("outer {n}"));
        self.outer.clone()
    }
    fn tmux_kill_session(&self, n: &str) {
        self.log.borrow_mut().push(format!("tmux_kill {n}"));
    }
    fn step(&self, _: &str, _: u32, _: &str) {}
}

#[test]
fn kill_session_temiz_ve_zorla() {
    let mut o = FakeOs::default();
    o.ct.insert(5, 1.0);
    o.exits_on_term = true;
    assert_eq!(kill_session(&o, 5, 10.0, None), KillResult::Clean);
    assert_eq!(*o.log.borrow(), ["term 5", "wait 5 10"]);
    o.exits_on_term = false;
    o.log.borrow_mut().clear();
    assert_eq!(kill_session(&o, 5, 10.0, None), KillResult::Forced);
    assert_eq!(
        *o.log.borrow(),
        ["term 5", "wait 5 10", "kill9 5", "wait 5 2"]
    );
}

#[test]
fn pid_yeniden_kullanimi_ve_olmayan_pid_sinyal_almaz() {
    let mut o = FakeOs::default();
    o.ct.insert(5, 2.0);
    assert_eq!(
        kill_session(&o, 5, 10.0, Some(1.0)),
        KillResult::AlreadyDead
    );
    assert_eq!(kill_session(&o, 9, 10.0, None), KillResult::AlreadyDead);
    assert!(o.log.borrow().is_empty());
}

#[test]
fn tmux_backed_dis_pencere_oldurmeden_once_yakalanir_ust_surece_dokunulmaz() {
    let mut o = FakeOs::default();
    o.exits_on_term = true;
    o.ct.extend([(5, 1.0), (50, 7.0), (51, 8.0)]);
    o.parent = Some((99, 1.0)); // tmux-backed yolda ASLA öldürülmemeli
    let env = FakeEnv {
        log: &o.log,
        bg: None,
        tmux: true,
        outer: vec![(50, 7.0), (51, 9.0)],
    };
    assert_eq!(
        kill_session_and_parent(&o, &env, 5, 10.0, "acik"),
        KillResult::Clean
    );
    // 51: create_time uyuşmuyor (yeniden kullanılmış pid) → öldürülmez
    assert_eq!(
        *o.log.borrow(),
        [
            "outer acik",
            "term 5",
            "wait 5 10",
            "tmux_kill acik",
            "kill9 50"
        ]
    );
}

/// Shell içinde elle açılan CLI (28 Ara): yalnız süreç; ne `kill-session` ne dış pencere ne üst kabuk.
#[test]
fn icerideki_cli_yalniz_surec_olur() {
    let mut o = FakeOs::default();
    o.exits_on_term = true;
    o.ct.extend([(5, 1.0), (50, 7.0), (99, 3.0)]);
    o.parent = Some((99, 3.0));
    struct Nested<'a>(FakeEnv<'a>);
    impl Env for Nested<'_> {
        fn bg_pid(&self, _: u32) -> Option<u32> {
            None
        }
        fn tmux_backed(&self, _: u32) -> bool {
            true
        }
        fn nested(&self, _: u32, name: &str) -> bool {
            name == "shell_x"
        }
        fn outer_windows(&self, n: &str) -> Vec<(u32, f64)> {
            self.0.outer_windows(n)
        }
        fn tmux_kill_session(&self, n: &str) {
            self.0.tmux_kill_session(n)
        }
        fn step(&self, _: &str, _: u32, _: &str) {}
    }
    let env = Nested(FakeEnv {
        log: &o.log,
        bg: None,
        tmux: true,
        outer: vec![(50, 7.0)],
    });
    assert_eq!(
        kill_session_and_parent(&o, &env, 5, 10.0, "shell_x"),
        KillResult::Clean
    );
    assert_eq!(*o.log.borrow(), ["term 5", "wait 5 10"]);
}

#[test]
fn tmux_disi_ust_bash_yalniz_ayni_create_time_ile_olur() {
    for (pct, expect) in [(3.0, true), (4.0, false)] {
        let mut o = FakeOs::default();
        o.exits_on_term = true;
        o.ct.extend([(5, 1.0), (99, 3.0)]);
        o.parent = Some((99, pct));
        let env = FakeEnv {
            log: &o.log,
            bg: None,
            tmux: false,
            outer: vec![],
        };
        kill_session_and_parent(&o, &env, 5, 10.0, "x");
        assert_eq!(
            o.log.borrow().contains(&"kill9 99".to_string()),
            expect == (pct == 3.0) && expect
        );
    }
}

#[test]
fn taranan_kimlik_tutmazsa_ne_surece_ne_ustune_ne_tmuxa_dokunulur() {
    for tmux in [false, true] {
        for (scanned, dead) in [(Some(1.0), false), (Some(9.0), true), (None, false)] {
            let mut o = FakeOs::default();
            o.exits_on_term = true;
            o.ct.extend([(5, 1.0), (99, 3.0)]);
            o.parent = Some((99, 3.0));
            let env = FakeEnv {
                log: &o.log,
                bg: None,
                tmux,
                outer: vec![],
            };
            let r = kill_scanned(&o, &env, 5, 10.0, "x", scanned);
            assert_eq!(r == KillResult::AlreadyDead, dead, "{tmux} {scanned:?}");
            assert_eq!(o.log.borrow().is_empty(), dead, "{:?}", o.log.borrow());
        }
    }
    // Süreç hiç yoksa da (taranmış, sonra çıkmış) sinyal yok.
    let o = FakeOs::default();
    let env = FakeEnv {
        log: &o.log,
        bg: None,
        tmux: false,
        outer: vec![],
    };
    assert_eq!(
        kill_scanned(&o, &env, 5, 10.0, "x", Some(1.0)),
        KillResult::AlreadyDead
    );
    assert!(o.log.borrow().is_empty());
}

#[test]
fn katlanmis_arka_plan_sureci_de_kapanir() {
    let mut o = FakeOs::default();
    o.exits_on_term = true;
    o.ct.extend([(5, 1.0), (6, 2.0)]);
    let env = FakeEnv {
        log: &o.log,
        bg: Some(6),
        tmux: false,
        outer: vec![],
    };
    kill_session_and_parent(&o, &env, 5, 10.0, "x");
    let l = o.log.borrow();
    assert!(l.contains(&"term 6".to_string()), "{l:?}");
    assert!(l.iter().position(|x| x == "term 5") < l.iter().position(|x| x == "term 6"));
}

#[test]
fn gercek_surec_sigterm_ile_temiz_kapanir() {
    // KENDİ ürettiğimiz çocuk; hiçbir oturuma dokunmaz.
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let pid = child.id();
    let ct = LibcOs.create_time(pid).unwrap();
    assert_eq!(
        kill_session(&LibcOs, pid, 10.0, Some(ct + 1.0)),
        KillResult::AlreadyDead,
        "yanlış create_time: sinyal yok"
    );
    assert!(child.try_wait().unwrap().is_none());
    assert_eq!(
        kill_session(&LibcOs, pid, 10.0, Some(ct)),
        KillResult::Clean
    );
    child.wait().unwrap();
}

// ---------- trust ----------
const DLG_NUM: &str =
    "Do you trust the files in this folder?\n ❯ 1. Yes, proceed\n   2. No, exit\n";
const DLG_PLAIN: &str =
    "Is this a project you created or one you trust?\n ❯ No, exit\n   Yes, I trust this folder\n";

#[test]
fn diyalog_tanima_ve_secenek() {
    assert!(is_trust_dialog(DLG_NUM));
    assert!(!is_trust_dialog("trust this folder\nblah\n? for shortcuts"));
    assert_eq!(yes_option(DLG_NUM), Some(("1".into(), true)));
    assert_eq!(yes_option("  2. Yes\n"), Some(("2".into(), false)));
    assert_eq!(yes_moves(DLG_PLAIN), Some(1));
    assert_eq!(yes_option(DLG_PLAIN), Some((String::new(), false)));
    assert_eq!(yes_moves("hello\n"), None);
}

struct Io {
    caps: RefCell<Vec<String>>,
    sent: RefCell<Vec<String>>,
}
impl TrustIo for Io {
    fn capture(&self, _: &str) -> Option<String> {
        let mut c = self.caps.borrow_mut();
        Some(if c.len() > 1 {
            c.remove(0)
        } else {
            c[0].clone()
        })
    }
    fn send_key(&self, n: &str, k: &str) -> bool {
        self.sent.borrow_mut().push(format!("key {n} {k}"));
        true
    }
    fn send_raw(&self, n: &str, t: &str) -> bool {
        self.sent.borrow_mut().push(format!("raw {n} {t}"));
        true
    }
    fn strip(&self, t: &str) -> String {
        t.to_string()
    }
    fn log(&self, e: &str, _: &str) {
        self.sent.borrow_mut().push(format!("log {e}"));
    }
    fn alive(&self) -> bool {
        true
    }
    fn sleep(&self, _: f64) {}
}
fn io(caps: &[&str]) -> Io {
    Io {
        caps: RefCell::new(caps.iter().map(|s| s.to_string()).collect()),
        sent: RefCell::new(vec![]),
    }
}

#[test]
fn kayitli_klasorde_yes_secilir_kayitsizda_dokunulmaz() {
    let i = io(&[DLG_NUM]);
    assert_eq!(handle(&i, "a", true, 20.0, 1.0, 3), Trust::Accepted);
    assert_eq!(
        *i.sent.borrow(),
        ["key a Enter", "log trust_dialog_accepted"]
    );
    let i = io(&[DLG_NUM]);
    assert_eq!(handle(&i, "a", false, 20.0, 1.0, 3), Trust::Unregistered);
    assert!(!i.sent.borrow().iter().any(|x| x.starts_with("key")));
}

#[test]
fn numarasiz_menude_ok_tusu_sonra_imlec_dogrulanir() {
    let moved = "Is this a project you created or one you trust?\n   No, exit\n ❯ Yes, I trust this folder\n";
    let i = io(&[DLG_PLAIN, moved]);
    assert_eq!(handle(&i, "a", true, 20.0, 1.0, 3), Trust::Accepted);
    assert_eq!(i.sent.borrow()[0], "key a Down");
    // imleç Yes'e gelmezse Enter BASILMAZ ("No, exit" oturumu kapatır)
    let i = io(&[DLG_PLAIN]);
    assert_eq!(handle(&i, "a", true, 20.0, 1.0, 3), Trust::Unregistered);
    assert!(!i.sent.borrow().contains(&"key a Enter".to_string()));
}

#[test]
fn hazir_istem_gorulunce_erken_cikis() {
    let i = io(&["welcome\n? for shortcuts"]);
    assert_eq!(handle(&i, "a", true, 20.0, 1.0, 3), Trust::None);
    assert!(i.sent.borrow().is_empty());
}
