//! B2 gerçek portlar (`realports_sess`): çalıştırıcı ve tarama sahte (`SessRunner`/`ScanFn`), kancalar sahte; gerçek `/proc` yalnız
//! geçici kök (`proc_born`). Python karşılığı `web_steward._live_sessions/_stop_exact_and_wait/_ensure_running/_proc_born/_live_ho_done`.
use cops_session_svc::Kind;
use cops_state::Json;
use cops_steward_engine::localsess::LocalSess;
use cops_steward_engine::realfx::{DirectivePorts, SessOps};
use cops_steward_engine::realports_sess::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<(String, Value)>>,
    stop_reply: Mutex<Option<(u16, Value)>>,
    start_reply: Mutex<Option<(u16, Value)>>,
    /// Durdurma sonrası taramanın boşalması için kalan "hâlâ canlı" sayısı.
    live_after_stop: Mutex<usize>,
}

impl SessRunner for Fake {
    fn run(&self, kind: Kind, body: &Json) -> Option<(u16, Json)> {
        let b: Value = serde_json::from_str(&body.to_compact()).unwrap();
        let k = if kind == Kind::Stop { "stop" } else { "start" };
        self.calls.lock().unwrap().push((k.into(), b));
        let r = if kind == Kind::Stop {
            self.stop_reply.lock().unwrap().clone()
        } else {
            self.start_reply.lock().unwrap().clone()
        };
        r.map(|(c, v)| (c, Json::parse(&v.to_string()).unwrap()))
    }
}

fn sess(name: &str, cli: &str, pid: u32) -> LocalSess {
    LocalSess {
        name: name.into(),
        cli: cli.into(),
        cwd: "/w".into(),
        sid: None,
        pid,
    }
}

fn hooks(sleeps: Arc<Mutex<Vec<f64>>>) -> SessHooks {
    SessHooks {
        // proje "alfa" oturumları: tarihli ad "alfa2026..." ya da tam proje adı
        same_project: Box::new(|target, name| name.starts_with(target)),
        jsonl_of: Box::new(|_| None),
        background_active: Box::new(|_| false),
        start_refusal: Box::new(|_, _| None),
        note_start: Box::new(|_, _| {}),
        main_model_effort: Box::new(|p, n| (format!("m-{p}"), format!("e-{n}"))),
        resume_policy: Box::new(|_, fresh| ResumePolicy {
            fresh,
            ho_on_open: false,
            big_context: 0,
        }),
        start_body: Box::new(|n, m, e, f| json!({"name": n, "model": m, "effort": e, "fresh": f})),
        act_handover: Box::new(|n, x| json!({"ok": true, "handover": [n, x]})),
        note_ho_pending: Box::new(|_| {}),
        mark_card_stale: Box::new(|_| {}),
        has_periodic_label: Box::new(|p| p == "per"),
        brain_start_fresh: Box::new(|| json!({"ok": true, "started": true})),
        sleeper: Box::new(move |s| sleeps.lock().unwrap().push(s)),
    }
}

fn mk(
    scan: Arc<Mutex<Vec<LocalSess>>>,
    fake: Arc<Fake>,
    sleeps: Arc<Mutex<Vec<f64>>>,
) -> (RealDirectivePorts, RealSessOps) {
    let d = tempfile::tempdir().unwrap();
    let cfg = cops_procscan::Config::for_dirs(d.path(), d.path());
    let tmux = cops_tmux::Tmux::with_socket("cops-test-none");
    let s1 = scan.clone();
    let f1 = fake.clone();
    // her çağrıda "durdurma sonrası canlı" sayacı düşer (stop_exact_and_wait döngüsü)
    let scan_fn = move || -> Vec<LocalSess> {
        let mut n = fake.live_after_stop.lock().unwrap();
        if *n > 0 {
            *n -= 1;
        } else if fake.calls.lock().unwrap().iter().any(|c| c.0 == "stop") {
            s1.lock().unwrap().clear();
        }
        s1.lock().unwrap().clone()
    };
    let sf = scan.clone();
    let scan_fn2 = move || -> Vec<LocalSess> { sf.lock().unwrap().clone() };
    (
        RealDirectivePorts::with_runner(
            f1.clone(),
            Box::new(scan_fn),
            cfg.clone(),
            tmux.clone(),
            hooks(sleeps.clone()),
        ),
        RealSessOps::with_runner(f1, Box::new(scan_fn2), cfg, tmux, hooks(sleeps)),
    )
}

#[test]
fn live_sessions_prefers_exact_name_then_project_family() {
    let scan = Arc::new(Mutex::new(vec![
        sess("alfa", "claude", 1),
        sess("alfa20261215", "claude", 2),
        sess("beta", "claude", 3),
    ]));
    let (mut d, mut o) = mk(scan.clone(), Arc::new(Fake::default()), Arc::default());
    let names = |v: Vec<LocalSess>| v.into_iter().map(|s| s.name).collect::<Vec<_>>();
    assert_eq!(names(d.live_sessions("alfa")), ["alfa"]);
    scan.lock().unwrap().remove(0);
    assert_eq!(names(d.live_sessions("alfa")), ["alfa20261215"]);
    assert!(d.live_sessions("gama").is_empty());
    assert_eq!(o.resolved_local_name("alfa"), "alfa20261215");
    assert_eq!(o.resolved_local_name("gama"), "gama");
    scan.lock().unwrap().push(sess("alfa20261216", "claude", 4));
    assert_eq!(
        o.resolved_local_name("alfa"),
        "alfa",
        "iki canli oturum: ad oldugu gibi"
    );
    assert_eq!(o.running("beta").map(|s| s.pid), Some(3));
    assert!(o.running("alf").is_none(), "yalniz TAM ad");
}

#[test]
fn stop_maps_exact_and_force_and_python_only_is_an_explicit_error() {
    let fake = Arc::new(Fake::default());
    *fake.stop_reply.lock().unwrap() = Some((200, json!({"ok": true})));
    let scan = Arc::new(Mutex::new(vec![]));
    let (_d, mut o) = mk(scan, fake.clone(), Arc::default());
    assert_eq!(o.act_stop("alfa2026", true)["ok"], true);
    assert_eq!(o.act_stop("alfa", false)["ok"], true);
    let c = fake.calls.lock().unwrap().clone();
    assert_eq!(
        c[0].1,
        json!({"name": "alfa2026", "lang": "tr", "exact": true})
    );
    assert_eq!(c[1].1, json!({"name": "alfa", "lang": "tr", "force": true}));
    *fake.stop_reply.lock().unwrap() = None; // Python'a bırakılan kol
    let r = o.act_stop("x", true);
    assert_eq!(
        (r["ok"].clone(), r["code"].clone()),
        (json!(false), json!("stop_python_only"))
    );
}

#[test]
fn stop_exact_and_wait_waits_until_gone_or_gives_up() {
    let fake = Arc::new(Fake::default());
    *fake.stop_reply.lock().unwrap() = Some((200, json!({"ok": true})));
    let scan = Arc::new(Mutex::new(vec![sess("alfa20261215", "claude", 2)]));
    let sleeps: Arc<Mutex<Vec<f64>>> = Arc::default();
    // iki tarama boyunca hâlâ canlı, sonra çıkar
    *fake.live_after_stop.lock().unwrap() = 2;
    let (mut d, _o) = mk(scan.clone(), fake.clone(), sleeps.clone());
    assert_eq!(d.stop_exact_and_wait("alfa20261215", "alfa"), None);
    // her `live_sessions` bir ya da iki tarama okur: sayaç tükenince çıkar; en az bir 0.5 sn bekleme, 15 sn sınırından çok uzak
    let waited = sleeps.lock().unwrap().iter().sum::<f64>();
    assert!(waited > 0.0 && waited < STOP_GONE_SECONDS, "{waited}");
    // durdurma reddi: aynen döner, bekleme yok
    *fake.stop_reply.lock().unwrap() = Some((200, json!({"ok": false, "error": "red"})));
    let r = d.stop_exact_and_wait("alfa20261215", "alfa").unwrap();
    assert_eq!(r["error"], "red");
    // çıkmayan süreç: 15 sn sonra stop_not_gone
    *fake.stop_reply.lock().unwrap() = Some((200, json!({"ok": true})));
    let stuck = Arc::new(Mutex::new(vec![sess("alfa20261215", "claude", 2)]));
    let fake2 = Arc::new(Fake::default());
    *fake2.stop_reply.lock().unwrap() = Some((200, json!({"ok": true})));
    *fake2.live_after_stop.lock().unwrap() = usize::MAX;
    let sl2: Arc<Mutex<Vec<f64>>> = Arc::default();
    let (mut d2, _) = mk(stuck, fake2, sl2.clone());
    let r = d2.stop_exact_and_wait("alfa20261215", "alfa").unwrap();
    assert_eq!(r["code"], "stop_not_gone");
    assert_eq!(sl2.lock().unwrap().iter().sum::<f64>(), STOP_GONE_SECONDS);
}

#[test]
fn ensure_running_touches_nothing_when_live_and_reports_python_only() {
    let fake = Arc::new(Fake::default());
    let scan = Arc::new(Mutex::new(vec![sess("alfa20261215", "codex", 2)]));
    let (mut d, mut o) = mk(scan.clone(), fake.clone(), Arc::default());
    let r = d.ensure_running("alfa", "m", "e", false);
    assert_eq!(r, json!({"ok": true, "started": false, "cli": "codex"}));
    assert!(
        fake.calls.lock().unwrap().is_empty(),
        "canlıyken başlatma YOK"
    );
    // exact: yalnız TAM ad (proje ailesi sayılmaz) -> başlatma denenir; Python'a bırakılan kol açık hata
    let r = o.ensure_running_fresh_exact("alfa", "m", "e");
    assert_eq!(r["code"], "start_python_only");
    assert_eq!(
        fake.calls.lock().unwrap()[0].1,
        json!({"name": "alfa", "model": "m", "effort": "e", "fresh": true})
    );
}

#[test]
fn ensure_running_start_result_and_failure_pass_through() {
    let fake = Arc::new(Fake::default());
    *fake.start_reply.lock().unwrap() = Some((200, json!({"ok": false, "error": "boom"})));
    let (mut d, _o) = mk(Arc::new(Mutex::new(vec![])), fake.clone(), Arc::default());
    assert_eq!(d.ensure_running("alfa", "", "", false)["error"], "boom");
    // başarılı açılış: tmux oturumu yok -> ekran okunamaz -> hazır DEĞİL (sanal saat 60 sn sonra bırakır); gerçek uyku YOK
    *fake.start_reply.lock().unwrap() = Some((
        200,
        json!({"ok": true, "name": "alfa20261215", "cli": "claude"}),
    ));
    let sleeps: Arc<Mutex<Vec<f64>>> = Arc::default();
    let (mut d, _o) = mk(Arc::new(Mutex::new(vec![])), fake, sleeps.clone());
    let r = d.ensure_running("alfa", "m", "e", false);
    assert_eq!(r["ok"], true);
    assert_eq!(r["started"], true);
    assert_eq!(r["ready"], false);
    assert_eq!(r["name"], "alfa20261215");
    assert!(sleeps.lock().unwrap().iter().sum::<f64>() >= 60.0);
}

#[test]
fn proc_born_matches_psutil_formula_and_unknown_is_zero() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("proc/42")).unwrap();
    std::fs::write(d.path().join("proc/stat"), "cpu 1 2 3\nbtime 1000\n").unwrap();
    let zeros = vec!["0"; 18].join(" ");
    std::fs::write(
        d.path().join("proc/42/stat"),
        format!("42 (cops x) S {zeros} 550 0 0\n"),
    )
    .unwrap();
    let mut cfg = cops_procscan::Config::for_dirs(d.path(), d.path());
    std::fs::write(
        d.path().join("proc/42/status"),
        format!("Name:\tcops\nUid:\t{0}\t{0}\t{0}\t{0}\n", cfg.uid),
    )
    .unwrap();
    cfg.proc_root = d.path().join("proc");
    cfg.clk_tck = 100;
    let tmux = cops_tmux::Tmux::with_socket("cops-test-none");
    let fake = Arc::new(Fake::default());
    let mut p =
        RealDirectivePorts::with_runner(fake, Box::new(Vec::new), cfg, tmux, hooks(Arc::default()));
    assert_eq!(p.proc_born(42), 1005.5);
    assert_eq!(p.proc_born(43), 0.0);
}

#[test]
fn live_ho_done_is_false_for_non_claude_missing_or_fresh_files() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("c.jsonl");
    std::fs::write(&f, "{}\n").unwrap();
    let cfg = cops_procscan::Config::for_dirs(d.path(), d.path());
    let tmux = cops_tmux::Tmux::with_socket("cops-test-none");
    let fake = Arc::new(Fake::default());
    let mut h = hooks(Arc::default());
    let fp = f.clone();
    h.jsonl_of = Box::new(move |_| Some(fp.clone()));
    let mut p = RealDirectivePorts::with_runner(fake, Box::new(Vec::new), cfg, tmux, h);
    assert!(!p.live_ho_done(&sess("a", "codex", 1)), "claude değil");
    assert!(
        !p.live_ho_done(&sess("a", "claude", 1)),
        "dosya taze (<5 dk)"
    );
}

/// F11-1/F11-2: konuşma RFH ile bitmiş ve eski olsa da arka plan işi süren oturum "devri bitmiş" sayılmaz.
#[test]
fn live_ho_done_needs_a_finished_conversation_and_no_background_work() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("c.jsonl");
    let done = |busy: bool, last: &str| {
        let rows = [
            json!({"type": "user", "message": {"role": "user", "content": "işi ilerlet"}}),
            json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": last}]}}),
        ];
        std::fs::write(&f, rows.map(|r| r.to_string() + "\n").concat()).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let mut h = hooks(Arc::default());
        let fp = f.clone();
        h.jsonl_of = Box::new(move |_| Some(fp.clone()));
        h.background_active = Box::new(move |_| busy);
        let cfg = cops_procscan::Config::for_dirs(d.path(), d.path());
        let tmux = cops_tmux::Tmux::with_socket("cops-test-none");
        let fake = Arc::new(Fake::default());
        RealDirectivePorts::with_runner(fake, Box::new(Vec::new), cfg, tmux, h)
            .live_ho_done(&sess("a", "claude", 1))
    };
    assert!(done(false, "READY FOR HANDOVER"));
    assert!(!done(true, "READY FOR HANDOVER"));
    assert!(!done(false, "çalışıyorum"));
}

/// F11-3: ret belgesi varken başlatma denenmez; canlı oturum görülünce ve her başlatmadan sonra geri çekilme kaydı güncellenir.
#[test]
fn ensure_running_asks_the_start_gate_and_keeps_the_backoff_record() {
    let notes: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
    let fake = Arc::new(Fake::default());
    *fake.start_reply.lock().unwrap() = Some((200, json!({"ok": false, "error": "boom"})));
    let scan = Arc::new(Mutex::new(vec![sess("alfa20261215", "claude", 2)]));
    let dir = tempfile::tempdir().unwrap();
    let mut h = hooks(Arc::default());
    let n = notes.clone();
    h.note_start = Box::new(move |name, ok| n.lock().unwrap().push((name.into(), ok)));
    h.start_refusal = Box::new(|name, exact| {
        (name == "beta").then(|| json!({"ok": false, "code": "x", "exact": exact}))
    });
    let sc = scan.clone();
    let mut d = RealDirectivePorts::with_runner(
        fake.clone(),
        Box::new(move || sc.lock().unwrap().clone()),
        cops_procscan::Config::for_dirs(dir.path(), dir.path()),
        cops_tmux::Tmux::with_socket("cops-test-none"),
        h,
    );
    assert_eq!(d.ensure_running("alfa", "", "", false)["started"], false);
    scan.lock().unwrap().clear();
    assert_eq!(d.ensure_running("alfa", "", "", false)["error"], "boom");
    assert_eq!(
        *notes.lock().unwrap(),
        [("alfa".to_string(), true), ("alfa".to_string(), false)]
    );
    let calls = fake.calls.lock().unwrap().len();
    assert_eq!(d.ensure_running("beta", "", "", false)["exact"], false);
    assert_eq!(
        fake.calls.lock().unwrap().len(),
        calls,
        "ret varken başlatma YOK"
    );
    assert!(d.start_refusal("beta").is_some());
    assert!(d.start_refusal("alfa").is_none());
}

#[test]
fn ho_on_open_takes_handover_after_start_and_notes_pending() {
    let fake = Arc::new(Fake::default());
    *fake.start_reply.lock().unwrap() = Some((
        200,
        json!({"ok": true, "name": "alfa20261215", "cli": "claude"}),
    ));
    let noted: Arc<Mutex<Vec<String>>> = Arc::default();
    let handed: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let scan = Arc::new(Mutex::new(vec![sess("alfa20261215", "claude", 9)]));
    let dir = tempfile::tempdir().unwrap();
    let cfg = cops_procscan::Config::for_dirs(dir.path(), dir.path());
    // devrin başarısı yanıttaki bayrağı ve ho_pending notunu belirler
    for ok in [true, false] {
        noted.lock().unwrap().clear();
        let (n2, h2) = (noted.clone(), handed.clone());
        let mut h = hooks(Arc::default());
        h.resume_policy = Box::new(|_, f| ResumePolicy {
            fresh: f,
            ho_on_open: true,
            big_context: 0,
        });
        h.act_handover = Box::new(move |n, x| {
            h2.lock().unwrap().push((n.into(), x.into()));
            json!({"ok": ok})
        });
        h.note_ho_pending = Box::new(move |n| n2.lock().unwrap().push(n.into()));
        let sc = scan.clone();
        // kasıtlı: başlatma öncesi tarama boş, sonrası tek oturum (başlatma tarafından açılmış sayılır)
        let first = Arc::new(Mutex::new(2));
        let scan_fn = move || -> Vec<LocalSess> {
            let mut f = first.lock().unwrap();
            if *f > 0 {
                *f -= 1;
                vec![]
            } else {
                sc.lock().unwrap().clone()
            }
        };
        let mut d = RealDirectivePorts::with_runner(
            fake.clone(),
            Box::new(scan_fn),
            cfg.clone(),
            cops_tmux::Tmux::with_socket("cops-test-none"),
            h,
        );
        let r = d.ensure_running("alfa", "m", "e", false);
        assert_eq!(r["ho_on_open"], ok);
        assert_eq!(handed.lock().unwrap().last().unwrap().0, "alfa20261215");
        assert_eq!(noted.lock().unwrap().len(), usize::from(ok));
    }
}
