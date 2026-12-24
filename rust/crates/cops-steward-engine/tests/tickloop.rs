//! C8d dilim 10: gerçek tick döngüsü iskeleti. Devir sonrası ilk tick `observe` (bayrak tüketilir), sonra `act` kipinde eylemler `apply` ile
//! uygulanır; kilit tutulmuyorsa / `apply_on` kapalıysa HİÇBİR şey uygulanmaz. Geçici dizin, sahte saat.
use cops_steward_engine::engine::{self, Engine, Owner};
use cops_steward_engine::reader::{Doc, Reader};
use cops_steward_engine::realfx::RealEffects;
use cops_steward_engine::shadow::Sources;
use cops_steward_engine::shadowdb::ShadowDb;
use cops_steward_engine::tickloop::live_tick;
use serde_json::{json, Value};
use std::path::Path;

struct NoRows;
impl Sources for NoRows {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        Ok(vec![])
    }
    fn local_facts(
        &mut self,
        _r: &[Doc],
    ) -> indexmap::IndexMap<String, cops_steward_engine::views::LocalFacts> {
        Default::default()
    }
}

fn write(p: &Path, v: &Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

#[test]
fn first_tick_observe_then_apply_only_when_held_and_act() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    write(
        &d.join("settings.json"),
        &json!({"steward": {"enabled": true, "mode": "act", "tick_seconds": 60}}),
    );
    write(
        &d.join("steward/projects.json"),
        &json!({"alfa": {"phase": "planned", "notes": "sıradaki: test"}}),
    );
    write(
        &d.join("steward/questions.json"),
        &json!([{"id": "q1", "project": "alfa", "text": "bekleyen?", "status": "open",
                                                       "answer": "evet", "answered_at": 1700000000.0, "created_at": 1699999000.0}]),
    );
    write(&d.join("steward/ideas.json"), &json!([]));
    let reader = Reader::new(d);
    let db = ShadowDb::open(&d.join("steward_engine.db")).unwrap();
    let mut owner = Owner::new(600.0);
    let mk_fx = || {
        RealEffects::new(
            d,
            "default",
            "",
            reader.projects("default").unwrap(),
            Box::new(|| 1700000100.0),
            Box::new(|k| "ab".repeat(k)),
        )
        .with_act(true)
        .with_notifier(Box::new(|_| true))
    };
    let mut fx = mk_fx();
    // kilit YOK (bayrak python): gölge
    let (_, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000100.0,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(r.state, "shadow");
    assert!(
        !d.join("steward/state.json").exists(),
        "gölge tick durum yazmaz (ön adımlar koşmaz)"
    );
    // devir: bayrak rust + kilit
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    owner.sync(&reader, &db, &["default".to_string()], 1700000110.0);
    assert!(owner.holds("default"));
    // apply_on KAPALI: ilk tick yine de observe'ü TÜKETİR mi? Hayır: önce kapı, sonra bayrak; kapalıyken ilk tick de observe sayılır
    let (row, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000120.0,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(
        (r.state.as_str(), r.forced_observe),
        ("observe", true),
        "{row:?}"
    );
    assert!(r.results.is_empty());
    let st = std::fs::read_to_string(d.join("steward/state.json")).unwrap_or_default();
    assert!(
        st.contains("\"owned\"") && st.contains("alfa"),
        "kilit + apply: ön adım `_maintain_owned` koştu: {st}"
    );
    assert_eq!(
        db.mem_get("default", "first_tick_observe").unwrap(),
        Some(json!(false))
    );
    // ikinci tick: act + apply_on -> uygulanır
    let (row, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000130.0,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(r.state, "applied", "{row:?}");
    let n: usize = serde_json::from_str::<Vec<Value>>(&row.actions)
        .unwrap()
        .len();
    assert_eq!(r.results.len(), n);
    // apply_on KAPALI: gölge, sonuç yok
    let (_, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000140.0,
        None,
        false,
        Some(&mut fx),
    );
    assert_eq!((r.state.as_str(), r.results.len()), ("shadow", 0));
    // bayrak python + sync: kilit bırakılır, gölge
    engine::set_flag(d, "default", Engine::Python).unwrap();
    owner.sync(&reader, &db, &["default".to_string()], 1700000150.0);
    let (_, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        1700000160.0,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(r.state, "shadow");
    // first_tick_observe log izi
    let log = std::fs::read_to_string(d.join("steward/log.jsonl")).unwrap_or_default();
    assert!(log.contains("engine_first_tick_observe"));
}

/// Devralınmış `default` kimliği (bayrak rust, kilit bizde, ilk `observe` tick'i tüketilmiş).
fn owned_setup(d: &Path) -> (Reader, ShadowDb, Owner) {
    write(
        &d.join("settings.json"),
        &json!({"steward": {"enabled": true, "mode": "act", "tick_seconds": 60}}),
    );
    write(
        &d.join("steward/projects.json"),
        &json!({"alfa": {"phase": "planned", "notes": ""}}),
    );
    write(&d.join("steward/ideas.json"), &json!([]));
    let reader = Reader::new(d);
    let db = ShadowDb::open(&d.join("steward_engine.db")).unwrap();
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    let mut owner = Owner::new(600.0);
    owner.sync(&reader, &db, &["default".to_string()], 1700000000.0);
    assert!(owner.holds("default"));
    engine::take_first_tick_observe(&db, "default", 1700000000.0);
    (reader, db, owner)
}

fn gated_fx(d: &Path, reader: &Reader, cwd: &Path, now: f64) -> RealEffects {
    let cfg = cops_steward_core::types::Config::default();
    let gate = cops_steward_engine::gate::GateOwned {
        sid: "default".into(),
        role: cfg.role.clone(),
        cfg,
        world: Default::default(),
        known_hosts: Default::default(),
        fresh_auto: Default::default(),
        fresh_human: Default::default(),
        blueprints: Default::default(),
    };
    let cwd = cwd.to_string_lossy().into_owned();
    RealEffects::new(
        d,
        "default",
        "",
        reader.projects("default").unwrap(),
        Box::new(move || now),
        Box::new(|k| "ab".repeat(k)),
    )
    .with_act(true)
    .with_gate(gate)
    .with_cwd_resolver(Box::new(move |_| cwd.clone()))
    .with_detail_runner(
        std::sync::Arc::new(|_: &str| -> Result<String, String> { Ok(String::new()) }),
        true,
    )
}

/// R1-02: açık `act_journal`/`persist_retry` devirden SONRA tick'i durdurmaz; ikisini de Rust boşaltır.
#[test]
fn open_journal_and_persist_queue_are_drained_by_the_engine() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let (reader, db, owner) = owned_setup(d);
    let cwd = d.join("proje");
    std::fs::create_dir_all(&cwd).unwrap();
    write(
        &d.join("steward/questions.json"),
        &json!([{"id": "q9", "project": "alfa", "text": "hangi renk?", "status": "answered", "answer": "mavi olsun",
                 "answered_by": "owner_phone", "answered_at": 1700000050.0, "delivered_at": 1700000051.0,
                 "created_at": 1699999000.0}]),
    );
    write(
        &d.join("steward/state.json"),
        &json!({
            "act_journal": [{"id": "j1", "kind": "ask_user", "name": "alfa20261222", "reason": "STEWARD-ASK",
                             "payload": {"project": "alfa", "text": "yarıda kalan soru?"}, "at": 1700000000.0, "tries": 1}],
            "persist_retry": {"q9": {"first": 1700000050.0, "next": 1700000060.0, "tries": 0}}
        }),
    );
    let now = 1700000120.0;
    let mut fx = gated_fx(d, &reader, &cwd, now).with_notifier(Box::new(|_| true));
    let (row, r) = live_tick(
        &reader,
        &db,
        &mut NoRows,
        &owner,
        "default",
        now,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(r.state, "applied", "{row:?}");
    let st = reader.state("default").unwrap();
    assert!(!st.contains_key("act_journal"), "{st:?}");
    assert_eq!(st.get("persist_retry"), Some(&json!({})), "{st:?}");
    let qs = reader.questions("default").unwrap();
    assert!(qs.iter().any(|q| q.text == "yarıda kalan soru?"));
    let tbd = std::fs::read_to_string(cwd.join("TOBEDECIDED.md")).unwrap();
    assert!(tbd.contains("[q9]") && tbd.contains("mavi olsun"), "{tbd}");
    let log = std::fs::read_to_string(d.join("steward/log.jsonl")).unwrap();
    assert!(log.contains("action_replayed"));
}

/// Tick reddi (oturum kapıları bağsızken süren kapatma) sessiz kalmaz: günlüğe bir kez, sahibe 3. ardışık tick'te bir kez.
#[test]
fn refused_tick_is_logged_once_and_notified_once() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let (reader, db, owner) = owned_setup(d);
    // kısmi kapatma: tam kapatma açık kimlikte iptal edilirdi
    write(
        &d.join("steward/state.json"),
        &json!({"shutdown": {"started": 1.0, "only": ["alfa"]}}),
    );
    let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    for i in 0..5 {
        let s2 = sent.clone();
        let now = 1700000100.0 + 60.0 * f64::from(i);
        let mut fx = gated_fx(d, &reader, d, now).with_notifier(Box::new(move |t| {
            s2.lock().unwrap().push(t.to_string());
            true
        }));
        let (_, r) = live_tick(
            &reader,
            &db,
            &mut NoRows,
            &owner,
            "default",
            now,
            None,
            true,
            Some(&mut fx),
        );
        assert!(r.state.starts_with("precheck:"), "{}", r.state);
    }
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("shutdown"));
    let log = std::fs::read_to_string(d.join("steward/log.jsonl")).unwrap();
    assert_eq!(log.matches("engine_tick_refused").count(), 1, "{log}");
}

/// Tek çalışan oturum, son cevabı verilen metin.
struct OneSession(String);
impl Sources for OneSession {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        Ok(vec![
            json!({"name": "alfa", "running": true, "cwd": "/yok", "cli": "claude", "tmux": true,
                       "busy": false, "history_size": 10})
            .as_object()
            .cloned()
            .unwrap(),
        ])
    }
    fn local_facts(
        &mut self,
        _r: &[Doc],
    ) -> indexmap::IndexMap<String, cops_steward_engine::views::LocalFacts> {
        let f = cops_steward_engine::views::LocalFacts {
            last_assistant: self.0.clone(),
            last_activity: 1700000090.0,
            started_at: 1700000000.0,
            ..Default::default()
        };
        [("alfa".to_string(), f)].into_iter().collect()
    }
}

/// R1-05: PANIC açıkken oturuma dokunulmaz ama oturumun sorusu yine kaydedilir.
#[test]
fn panic_still_records_questions() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let (reader, db, owner) = owned_setup(d);
    write(
        &d.join("steward/state.json"),
        &json!({"owned": {"alfa": "alfa"}}),
    );
    std::fs::write(d.join("steward/PANIC"), "x").unwrap();
    let now = 1700000120.0;
    let mut fx = gated_fx(d, &reader, d, now).with_notifier(Box::new(|_| true));
    let mut src = OneSession("Bitti.\n\nSTEWARD-ASK: Hangi renk olsun, mavi mi yeşil mi?".into());
    let (row, r) = live_tick(
        &reader,
        &db,
        &mut src,
        &owner,
        "default",
        now,
        None,
        true,
        Some(&mut fx),
    );
    assert_eq!(row.mode, "observe");
    assert_eq!(r.state, "applied", "{row:?}");
    let qs = reader.questions("default").unwrap();
    assert!(qs.iter().any(|q| q.text.contains("Hangi renk")), "{qs:?}");
    let touch = cops_steward_core::consts_gen::OBSERVE_SKIPPED;
    for x in &r.results {
        assert!(!touch.contains(&x["kind"].as_str().unwrap()), "{x}");
    }
}

/// R1-06: olgu kaynağı bağlı değilse kilit + uygulayıcı olsa da hiçbir şey uygulanmaz.
#[test]
fn unwired_facts_never_apply() {
    struct Blind;
    impl Sources for Blind {
        fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
            Ok(vec![])
        }
        fn local_facts(
            &mut self,
            _r: &[Doc],
        ) -> indexmap::IndexMap<String, cops_steward_engine::views::LocalFacts> {
            Default::default()
        }
        fn facts_wired(&self) -> bool {
            false
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let (reader, db, owner) = owned_setup(d);
    let now = 1700000120.0;
    let mut fx = gated_fx(d, &reader, d, now).with_notifier(Box::new(|_| true));
    let (_, r) = live_tick(
        &reader,
        &db,
        &mut Blind,
        &owner,
        "default",
        now,
        None,
        true,
        Some(&mut fx),
    );
    assert!(r.state.contains("--live-facts"), "{}", r.state);
    assert!(r.results.is_empty());
}

/// Uzak G/Ç sahtesi: tick çağrılarını kaydeder, tick sonunda bir `down` değişimi bildirir.
struct CountingRemote(std::sync::Arc<std::sync::Mutex<Vec<String>>>);
impl cops_steward_engine::remotesess::RemoteIo for CountingRemote {
    fn rows(&mut self, _host: &str) -> Option<Vec<Doc>> {
        None
    }
    fn post_raw(&mut self, _h: &str, _p: &str, _b: &Value, _t: f64) -> (Value, u16) {
        (Value::Null, 0)
    }
    fn tick_begin(&mut self, hosts: &[String], _now: f64) {
        self.0.lock().unwrap().push(format!("begin {hosts:?}"));
    }
    fn tick_end(&mut self) -> Vec<Doc> {
        self.0.lock().unwrap().push("end".into());
        vec![json!({"host": "node_b", "state": "down"})
            .as_object()
            .cloned()
            .unwrap()]
    }
}

/// R1-08: canlı tick uzak devre kesiciyi başta açar, sonda kapatır ve durum değişimini günlüğe yazar; gölgede hiçbiri.
#[test]
fn live_tick_brackets_the_remote_breaker() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let (reader, db, owner) = owned_setup(d);
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    for (i, on) in [(0, false), (1, true)] {
        let now = 1700000120.0 + 60.0 * f64::from(i);
        let mut fx = gated_fx(d, &reader, d, now)
            .with_notifier(Box::new(|_| true))
            .with_remote(Box::new(CountingRemote(calls.clone())));
        live_tick(
            &reader,
            &db,
            &mut NoRows,
            &owner,
            "default",
            now,
            None,
            on,
            Some(&mut fx),
        );
        let want: &[&str] = if on { &["begin []", "end"] } else { &[] };
        assert_eq!(calls.lock().unwrap().as_slice(), want);
    }
    let log = std::fs::read_to_string(d.join("steward/log.jsonl")).unwrap();
    assert!(log.contains("remote_unreachable") && log.contains("node_b"));
}
