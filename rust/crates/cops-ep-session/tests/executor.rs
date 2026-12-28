//! C5b/C5c UYGULAYICI kırmızı testleri (sahte `Host`, sahte saat; GERÇEK süreç/tmux/canlı dizin/8765/28765 YOK).
//! 6 Ara: uygulayıcı yazıldı, testler YEŞİL.
//! Sözleşme: docs/rs-ep-session.md §8. Python karşılığı: web.py `_start` (2214), `_stop` (2332), `_recheck_targets` (525).
use cops_ep_session::{
    apply_adopt, apply_lifecycle_kills, apply_reopen, apply_start, apply_stop, Call, Host,
    KillResult, Opened, Plan, Proc, SpawnErr, Undo,
};
use cops_state::Json;
use std::cell::RefCell;

struct Fake {
    log: RefCell<Vec<String>>,
    lock_err: Option<String>,
    spawn: RefCell<Result<String, SpawnErr>>,
    trust: String,
    open: Opened,
    /// `scan()` yanıtları sırayla (son eleman tekrarlanır): kilit içi yeniden çözümü taklit eder.
    scans: RefCell<Vec<Vec<Proc>>>,
    /// `host_session`: bu pid'ler verilen oturumun içinde.
    nested: Vec<(u32, &'static str)>,
    /// `diag` olayları (ayrı: `log` sırası testlerini bozmaz): `olay {json alanlar}`.
    diags: RefCell<Vec<String>>,
}

impl Fake {
    fn new() -> Fake {
        Fake {
            log: RefCell::new(vec![]),
            lock_err: None,
            spawn: RefCell::new(Ok("new".into())),
            trust: "none".into(),
            open: Opened::Yes,
            scans: RefCell::new(vec![vec![]]),
            nested: vec![],
            diags: RefCell::new(vec![]),
        }
    }
    fn l(&self, s: impl Into<String>) {
        self.log.borrow_mut().push(s.into());
    }
    fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }
}

impl Host for Fake {
    fn lock(&self, t: f64) -> Result<(), String> {
        match &self.lock_err {
            Some(e) => Err(e.clone()),
            None => {
                self.l(format!("lock {t}"));
                Ok(())
            }
        }
    }
    fn unlock(&self) {
        self.l("unlock");
    }
    fn scan(&self) -> Vec<Proc> {
        let mut s = self.scans.borrow_mut();
        if s.len() > 1 {
            s.remove(0)
        } else {
            s[0].clone()
        }
    }
    fn host_session(&self, pid: u32, _: &str) -> Option<String> {
        self.nested
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, s)| s.to_string())
    }
    fn spawn(&self, a: &[(String, String)]) -> Result<String, SpawnErr> {
        self.l(format!("spawn {}", a[0].1));
        self.spawn.borrow().clone()
    }
    fn trust(&self, n: &str, reg: bool) -> String {
        self.l(format!("trust {n} {reg}"));
        self.trust.clone()
    }
    fn wait_open(&self, n: &str) -> Opened {
        self.l(format!("wait {n}"));
        self.open
    }
    fn kill(&self, pid: u32, n: &str) -> KillResult {
        self.l(format!("kill {pid} {n}"));
        KillResult::Clean
    }
    fn parent_closed(&self, n: &str) {
        self.l(format!("parent_closed {n}"));
    }
    fn send_keys(&self, n: &str, t: &str) {
        self.l(format!("keys {n} {t}"));
    }
    fn release_quota(&self, n: &str) {
        self.l(format!("release {n}"));
    }
    fn mark_started(&self, n: &str, cli: &str, m: &str, mode: &str, e: &str) {
        self.l(format!("mark_started {n} {cli} {m} {mode} {e}"));
    }
    fn forget_instance(&self, n: &str) {
        self.l(format!("forget {n}"));
    }
    fn commit_record(&self, n: &str) {
        self.l(format!("commit {n}"));
    }
    fn log(&self, e: &str) {
        self.l(format!("diag {e}"));
    }
    fn diag(&self, e: &str, f: Vec<(&'static str, serde_json::Value)>) {
        let m: serde_json::Map<String, serde_json::Value> =
            f.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        self.diags
            .borrow_mut()
            .push(format!("{e} {}", serde_json::Value::Object(m)));
    }
    fn sleep(&self, secs: f64) {
        self.l(format!("sleep {secs}"));
    }
    fn forget_roster_rows(&self, n: &str) {
        self.l(format!("forget_rows {n}"));
    }
    fn registered(&self, _n: &str) -> bool {
        false
    }
}

fn kv(k: &str, v: &str) -> (String, String) {
    (k.into(), v.into())
}

fn spawn_plan(name: &str, cli: &str) -> Plan {
    Plan {
        calls: vec![Call::Spawn(vec![
            kv("name", name),
            kv("cwd", "/tmp"),
            kv("model", "m1"),
            kv("display", ":0"),
            kv("permission_mode", "auto"),
            kv("effort", "medium"),
            kv("force_new", "False"),
            kv("cli", cli),
            kv("hidden", "False"),
            kv("cli_opts", "None"),
        ])],
        reply: serde_json_ok(),
        implemented: true,
        undo: None,
    }
}

fn serde_json_ok() -> Json {
    Json::parse(r#"{"ok":true,"kind":"new"}"#).unwrap()
}

fn p(name: &str, pid: u32) -> Proc {
    Proc {
        name: name.into(),
        base: name.into(),
        pid,
        cwd: "/tmp".into(),
        cli: "claude".into(),
        ..Default::default()
    }
}

fn s(j: &Json, k: &str) -> String {
    match j.get(k) {
        Some(Json::Str(x)) => x.clone(),
        _ => String::new(),
    }
}

fn is_ok(j: &Json) -> bool {
    matches!(j.get("ok"), Some(Json::Bool(true)))
}

// ---- C5b start ----

#[test]
fn start_ok_sirasi_kilit_spawn_guven_bekle_mark_started_kilit_bosalir() {
    let h = Fake::new();
    let r = apply_start(&h, "tr", &spawn_plan("acik", "claude"), true).reply;
    assert!(is_ok(&r));
    assert_eq!(s(&r, "kind"), "new");
    assert_eq!(
        h.log(),
        [
            "lock 60",
            "spawn acik",
            "trust acik true",
            "wait acik",
            "unlock",
            // mark_started kilit DIŞINDA değil: Python'da kilit bloğundan SONRA (with çıkışı), bu yüzden unlock'tan sonra
            "mark_started acik claude m1 auto medium",
        ]
    );
}

#[test]
fn guven_diyalogu_yalniz_claude_icin() {
    let h = Fake::new();
    let _ = apply_start(&h, "tr", &spawn_plan("x", "codex"), false);
    assert!(!h.log().iter().any(|l| l.starts_with("trust")));
}

#[test]
fn blueprint_baslatmada_mark_started_yok() {
    let h = Fake::new();
    let _ = apply_start(&h, "tr", &spawn_plan("acik", "claude"), false);
    assert!(!h.log().iter().any(|l| l.starts_with("mark_started")));
}

#[test]
fn kilit_zaman_asimi_spawn_denenmez() {
    let mut h = Fake::new();
    h.lock_err = Some("guard lock timeout".into());
    let r = apply_start(&h, "tr", &spawn_plan("acik", "claude"), true).reply;
    assert!(!is_ok(&r));
    assert_eq!(s(&r, "error"), "guard lock timeout");
    assert!(h.log().is_empty());
}

#[test]
fn spawn_reddi_kota_geri_verilir_ve_kilit_birakilir() {
    let h = Fake::new();
    *h.spawn.borrow_mut() = Err(SpawnErr::Refused(
        Json::parse(r#"{"ok":false,"error":"tavan"}"#).unwrap(),
    ));
    let r = apply_start(&h, "tr", &spawn_plan("acik", "ucli"), true).reply;
    assert_eq!(s(&r, "error"), "tavan");
    let l = h.log();
    assert!(l.contains(&"diag start_refused".to_string()));
    assert!(l.contains(&"release acik".to_string()));
    let pos = |k: &str| l.iter().position(|x| x == k).unwrap();
    assert!(
        pos("unlock") < pos("diag start_refused"),
        "kilit hata yolunda da bırakılır, Python sırası (kilit dışında tanılama/kota): {l:?}"
    );
    assert!(!l.iter().any(|x| x.starts_with("mark_started")));
}

#[test]
fn belirmeyen_oturum_no_proc_kota_geri_mark_started_yok() {
    let mut h = Fake::new();
    h.open = Opened::NoProc;
    let r = apply_start(&h, "tr", &spawn_plan("acik", "claude"), true).reply;
    assert!(!is_ok(&r));
    assert!(s(&r, "error").contains("acik"));
    let l = h.log();
    assert!(l.contains(&"release acik".to_string()));
    assert!(!l.iter().any(|x| x.starts_with("mark_started")));
}

#[test]
fn erken_olum_ayri_hata_ve_kota_geri() {
    let mut h = Fake::new();
    h.open = Opened::DiedEarly;
    let no = {
        let mut g = Fake::new();
        g.open = Opened::NoProc;
        apply_start(&g, "tr", &spawn_plan("acik", "claude"), true).reply
    };
    let r = apply_start(&h, "tr", &spawn_plan("acik", "claude"), true).reply;
    assert!(!is_ok(&r));
    assert_ne!(
        s(&r, "error"),
        s(&no, "error"),
        "died_early metni no_proc'tan ayrı"
    );
    assert!(h.log().contains(&"release acik".to_string()));
}

#[test]
fn guven_kayitsiz_ozel_hata_kota_geri_verilir() {
    let mut h = Fake::new();
    h.trust = "unregistered".into();
    let r = apply_start(&h, "tr", &spawn_plan("acik", "claude"), true).reply;
    assert!(!is_ok(&r));
    // TBD#490 (sahip kararı): Python bu yolda `release` çağırmıyordu (hata); Rust çağırır, Python düzeltmesi copsdev'de.
    assert!(h.log().contains(&"release acik".to_string()));
    assert!(!h.log().iter().any(|x| x.starts_with("mark_started")));
}

// ---- C5c stop: kilit içi yeniden çözüm ----

fn stop_plan(pids: &[(&str, u32)]) -> Plan {
    let mut calls: Vec<Call> = pids
        .iter()
        .map(|(n, pid)| Call::Kill {
            pid: *pid,
            name: (*n).into(),
        })
        .collect();
    calls.extend(pids.iter().map(|(n, _)| Call::ParentClosed((*n).into())));
    Plan {
        calls,
        reply: Json::parse(r#"{"ok":true,"result":["clean"]}"#).unwrap(),
        implemented: true,
        undo: None,
    }
}

#[test]
fn stop_kilit_icinde_yeniden_cozer_ve_yalniz_cozulen_pid_olur() {
    let h = Fake::new();
    // planlama anında pid 100; kilit içinde AYNI adla pid 200 (yeniden kullanım): 100 ÖLDÜRÜLMEZ, 200 öldürülür
    *h.scans.borrow_mut() = vec![vec![p("acik", 200)]];
    let r = apply_stop(&h, "tr", &stop_plan(&[("acik", 100)]), "acik", false).reply;
    assert!(is_ok(&r));
    let l = h.log();
    assert!(l.contains(&"kill 200 acik".to_string()), "{l:?}");
    assert!(!l.contains(&"kill 100 acik".to_string()), "{l:?}");
    assert_eq!(l.last().unwrap(), "parent_closed acik");
    assert_eq!(l[0], "lock 60");
}

/// Aynı adda kabuk + içinde elle açılmış CLI: Durdur yalnız içeridekini kapatır.
#[test]
fn stop_barindiran_kabugu_oldurmez() {
    let mut h = Fake::new();
    h.nested = vec![(200, "shell_x")];
    *h.scans.borrow_mut() = vec![vec![p("shell_x", 100), p("shell_x", 200)]];
    let r = apply_stop(&h, "tr", &stop_plan(&[("shell_x", 100)]), "shell_x", false).reply;
    assert!(is_ok(&r));
    let l = h.log();
    assert!(l.contains(&"kill 200 shell_x".to_string()), "{l:?}");
    assert!(!l.contains(&"kill 100 shell_x".to_string()), "{l:?}");
}

#[test]
fn stop_hedef_gitmisse_kimse_olmez_ok_bos_sonuc() {
    let h = Fake::new(); // scan boş
    let r = apply_stop(&h, "tr", &stop_plan(&[("acik", 100)]), "acik", false).reply;
    assert!(is_ok(&r));
    assert!(!h.log().iter().any(|x| x.starts_with("kill")));
}

#[test]
fn stop_belirsizlesirse_hicbir_sey_olmez() {
    let h = Fake::new();
    // iki taban adaşı: ne tam ad ne tek taban => ambiguous
    *h.scans.borrow_mut() = vec![vec![
        {
            let mut a = p("acik20261206", 1);
            a.base = "acik".into();
            a
        },
        {
            let mut b = p("acik20261207", 2);
            b.base = "acik".into();
            b
        },
    ]];
    let r = apply_stop(&h, "tr", &stop_plan(&[("acik20261206", 1)]), "acik", false).reply;
    assert!(!is_ok(&r));
    assert!(!h.log().iter().any(|x| x.starts_with("kill")));
}

#[test]
fn stop_exact_tam_ad_degilse_kill_yok() {
    let h = Fake::new();
    *h.scans.borrow_mut() = vec![vec![{
        let mut a = p("acik20261206", 1);
        a.base = "acik".into();
        a
    }]];
    let r = apply_stop(&h, "tr", &stop_plan(&[("acik20261206", 1)]), "acik", true).reply;
    assert!(!is_ok(&r));
    assert!(!h.log().iter().any(|x| x.starts_with("kill")));
}

#[test]
fn stop_kilit_zaman_asimi_kill_yok() {
    let mut h = Fake::new();
    h.lock_err = Some("guard lock timeout".into());
    let r = apply_stop(&h, "tr", &stop_plan(&[("acik", 100)]), "acik", false).reply;
    assert_eq!(s(&r, "error"), "guard lock timeout");
    assert!(h.log().is_empty());
}

// ---- new-chat / adopt ----

#[test]
fn new_chat_acilmadi_kayit_kalir_newchat_start_failed() {
    // Python `_new_chat`: bekleme başarısızsa kayıt KALIR (Geçmiş'ten devam ettirilir); forget yalnız kilit/spawn hatasında
    let mut h = Fake::new();
    h.open = Opened::NoProc;
    let r = apply_reopen(&h, "tr", &spawn_plan("acik20261206", "claude"), false).reply;
    assert!(!is_ok(&r));
    assert_eq!(s(&r, "code"), "newchat_start_failed");
    assert!(!h.log().contains(&"forget acik20261206".to_string()));
}

#[test]
fn new_chat_spawn_reddi_forget_instance_guven_ve_kota_yok() {
    let h = Fake::new();
    *h.spawn.borrow_mut() = Err(SpawnErr::Refused(
        Json::parse(r#"{"ok":false,"error":"tavan"}"#).unwrap(),
    ));
    let r = apply_reopen(&h, "tr", &spawn_plan("acik20261206", "claude"), false).reply;
    assert_eq!(s(&r, "error"), "tavan");
    let l = h.log();
    assert!(l.contains(&"forget acik20261206".to_string()));
    assert!(
        !l.iter()
            .any(|x| x.starts_with("trust") || x.starts_with("release")),
        "{l:?}"
    );
}

fn adopt_plan(undo: Option<Undo>) -> Plan {
    let mut dry = match &spawn_plan("acik", "claude").calls[0] {
        Call::Spawn(a) => a.clone(),
        _ => unreachable!(),
    };
    let real = dry.clone();
    dry.push(kv("dry_run", "True"));
    Plan {
        calls: vec![
            Call::Spawn(dry),
            Call::Kill {
                pid: 100,
                name: "acik".into(),
            },
            Call::Spawn(real),
        ],
        reply: Json::parse(r#"{"ok":true,"kind":"new","new_name":"acik"}"#).unwrap(),
        implemented: true,
        undo,
    }
}

#[test]
fn adopt_ok_sirasi_kuru_kilit_recheck_oldur_6sn_ac_bekle_kayit() {
    let h = Fake::new();
    *h.scans.borrow_mut() = vec![vec![p("acik", 100)]];
    let r = apply_adopt(
        &h,
        "tr",
        &adopt_plan(Some(Undo::Instance("acik".into()))),
        "acik",
    )
    .reply;
    assert!(is_ok(&r));
    assert_eq!(s(&r, "new_name"), "acik");
    assert_eq!(
        h.log(),
        [
            "spawn acik",
            "release acik",
            "lock 60",
            "kill 100 acik",
            "sleep 6",
            "spawn acik",
            "wait acik",
            "unlock",
            "commit acik"
        ]
    );
}

#[test]
fn adopt_eski_oturum_gittiyse_hicbir_sey_olmaz_kayit_geri_alinir() {
    let h = Fake::new(); // scan boş
    let r = apply_adopt(
        &h,
        "tr",
        &adopt_plan(Some(Undo::Roster("acik".into()))),
        "acik",
    )
    .reply;
    assert!(!is_ok(&r));
    let l = h.log();
    assert!(
        !l.iter()
            .any(|x| x.starts_with("kill") || x.starts_with("sleep")),
        "{l:?}"
    );
    assert_eq!(
        l.iter().filter(|x| x.starts_with("spawn")).count(),
        1,
        "yalnız kuru çalıştırma: {l:?}"
    );
    assert!(l.contains(&"forget_rows acik".to_string()));
    assert!(l.contains(&"unlock".to_string()));
}

#[test]
fn adopt_kuru_calistirma_reddedilirse_eski_oturum_olmez() {
    let h = Fake::new();
    *h.spawn.borrow_mut() = Err(SpawnErr::Refused(
        Json::parse(r#"{"ok":false,"error":"tavan"}"#).unwrap(),
    ));
    let r = apply_adopt(&h, "tr", &adopt_plan(None), "acik").reply;
    assert_eq!(s(&r, "error"), "tavan");
    let l = h.log();
    assert!(
        !l.iter()
            .any(|x| x.starts_with("lock") || x.starts_with("kill")),
        "{l:?}"
    );
    assert!(l.contains(&"release acik".to_string()));
}

#[test]
fn adopt_acilmazsa_kayit_geri_alinir_commit_yok() {
    let mut h = Fake::new();
    h.open = Opened::NoProc;
    *h.scans.borrow_mut() = vec![vec![p("acik", 100)]];
    let r = apply_adopt(
        &h,
        "tr",
        &adopt_plan(Some(Undo::Instance("acik".into()))),
        "acik",
    )
    .reply;
    assert!(!is_ok(&r));
    let l = h.log();
    assert!(l.contains(&"forget acik".to_string()), "{l:?}");
    assert!(!l.iter().any(|x| x.starts_with("commit")));
    assert_eq!(l.iter().filter(|x| *x == "unlock").count(), 1);
}

#[test]
fn adopt_kilit_zaman_asimi_kill_yok() {
    let mut h = Fake::new();
    h.lock_err = Some("guard lock timeout".into());
    let r = apply_adopt(&h, "tr", &adopt_plan(None), "acik").reply;
    assert_eq!(s(&r, "error"), "guard lock timeout");
    assert!(!h.log().iter().any(|x| x.starts_with("kill")));
}

// ---- tanılama olayları (Python `diag_log`: start_begin/end, stop_begin/end) ----

#[test]
fn start_begin_end_olaylari_alanlariyla() {
    let h = Fake::new();
    let _ = apply_start(&h, "tr", &spawn_plan("acik", "claude"), false);
    let d = h.diags.borrow().clone();
    assert_eq!(d.len(), 2, "{d:?}");
    assert!(
        d[0].starts_with("start_begin ") && d[0].contains("\"name\":\"acik\""),
        "{d:?}"
    );
    assert!(
        d[0].contains("\"cli\":\"claude\"") && d[0].contains("\"fresh\":false"),
        "{d:?}"
    );
    assert!(
        d[1].starts_with("start_end ") && d[1].contains("\"opened\":true"),
        "{d:?}"
    );
    assert!(
        d[1].contains("\"kind\":\"new\"") && d[1].contains("\"trust\""),
        "{d:?}"
    );
}

#[test]
fn start_reddedilince_yalniz_begin_kalir() {
    let h = Fake::new();
    *h.spawn.borrow_mut() = Err(SpawnErr::Other("x".into()));
    let _ = apply_start(&h, "tr", &spawn_plan("acik", "claude"), false);
    let d = h.diags.borrow().clone();
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].starts_with("start_begin "));
}

#[test]
fn start_acilmadiysa_end_opened_false() {
    let mut h = Fake::new();
    h.open = Opened::NoProc;
    let _ = apply_start(&h, "tr", &spawn_plan("acik", "claude"), false);
    let d = h.diags.borrow().clone();
    assert!(d[1].contains("\"opened\":false"), "{d:?}");
}

#[test]
fn stop_begin_planlanan_pid_end_sonuclar() {
    let h = Fake::new();
    *h.scans.borrow_mut() = vec![vec![p("acik", 200)]];
    let _ = apply_stop(&h, "tr", &stop_plan(&[("acik", 100)]), "acik", false);
    let d = h.diags.borrow().clone();
    assert_eq!(d.len(), 2, "{d:?}");
    assert!(
        d[0].starts_with("stop_begin ") && d[0].contains("\"pids\":[100]"),
        "{d:?}"
    );
    assert!(
        d[1].starts_with("stop_end ") && d[1].contains("\"results\":["),
        "{d:?}"
    );
}

#[test]
fn stop_belirsizse_end_yok() {
    let h = Fake::new();
    *h.scans.borrow_mut() = vec![vec![]];
    // exact + tam ad yok: kimse ölmez, stop_end yazılmaz (Python erken döner)
    let _ = apply_stop(&h, "tr", &stop_plan(&[("acik", 100)]), "acik", true);
    let d = h.diags.borrow().clone();
    assert!(d.iter().all(|x| !x.starts_with("stop_end")), "{d:?}");
}

#[test]
fn lifecycle_kilit_zaman_asimi_hicbir_sey_olmaz_kayit_yazilmaz() {
    let mut h = Fake::new();
    h.lock_err = Some("zaman asimi".into());
    *h.scans.borrow_mut() = vec![vec![p("acik", 100)]];
    let r = apply_lifecycle_kills(&h, "tr", &stop_plan(&[("acik", 100)]), "acik");
    let e = r.expect_err("kilit alinamadi: Err");
    assert!(!is_ok(&e));
    assert!(
        !h.log().iter().any(|x| x.starts_with("kill")),
        "{:?}",
        h.log()
    );
}

#[test]
fn lifecycle_kilit_icinde_yeniden_cozer_diag_yazmaz_ve_parent_closed_cagrilir() {
    let h = Fake::new();
    *h.scans.borrow_mut() = vec![vec![p("acik", 200)]];
    apply_lifecycle_kills(&h, "tr", &stop_plan(&[("acik", 100)]), "acik").unwrap();
    let l = h.log();
    assert_eq!(
        l,
        ["lock 60", "kill 200 acik", "unlock", "parent_closed acik"],
        "{l:?}"
    );
    assert!(
        h.diags.borrow().is_empty(),
        "Python bu islevlerde stop_begin/end yazmaz"
    );
}

#[test]
fn lifecycle_instance_kolunda_parent_closed_yok_belirsizlikte_kayit_yok() {
    // instance kolu: yalniz Kill (ParentClosed YOK)
    let h = Fake::new();
    *h.scans.borrow_mut() = vec![vec![p("acik", 5)]];
    let mut plan = stop_plan(&[("acik", 5)]);
    plan.calls.retain(|c| matches!(c, Call::Kill { .. }));
    apply_lifecycle_kills(&h, "tr", &plan, "acik").unwrap();
    assert!(!h.log().iter().any(|x| x.starts_with("parent_closed")));
    // belirsiz: Err, kimse olmez
    let h = Fake::new();
    *h.scans.borrow_mut() = vec![vec![
        {
            let mut a = p("acik20261206", 1);
            a.base = "acik".into();
            a
        },
        {
            let mut b = p("acik20261207", 2);
            b.base = "acik".into();
            b
        },
    ]];
    let e =
        apply_lifecycle_kills(&h, "tr", &stop_plan(&[("acik20261206", 1)]), "acik").unwrap_err();
    assert!(!is_ok(&e));
    assert!(!h.log().iter().any(|x| x.starts_with("kill")));
}

#[test]
fn lifecycle_hedef_gitmisse_ok_kimse_olmez() {
    let h = Fake::new();
    apply_lifecycle_kills(&h, "tr", &stop_plan(&[("acik", 100)]), "acik").unwrap();
    assert!(!h.log().iter().any(|x| x.starts_with("kill")));
    // plan bos: kilide bile dokunulmaz
    let h = Fake::new();
    let mut plan = stop_plan(&[]);
    plan.calls.clear();
    apply_lifecycle_kills(&h, "tr", &plan, "acik").unwrap();
    assert!(h.log().is_empty());
}
