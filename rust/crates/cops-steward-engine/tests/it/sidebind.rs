//! Dilim 76: turun tick dışındaki adımlarının bağı (`sidebind`). Sahte oturum kapıları, geçici dizin; tmux/ağ YOK. Adımların kendi
//! Python eşliği `tickside_parity`/`persist_parity`/`jobpoll_parity`dedir; burada bağ ve koşullar denetlenir.
use cops_steward_core::types::Config;
use cops_steward_engine::apply::Effects;
use cops_steward_engine::engine::{self, tick_gate, Engine, Owner};
use cops_steward_engine::gate::GateOwned;
use cops_steward_engine::localsess::{Local, LocalSess};
use cops_steward_engine::reader::{Doc, Reader};
use cops_steward_engine::realfx::{RealEffects, SessOps};
use cops_steward_engine::shadow::Sources;
use cops_steward_engine::shadowdb::ShadowDb;
use cops_steward_engine::sidebind::{jobs_fast_step, passive_round, shutdown_round};
use cops_steward_engine::tickside::{ProcChild, ProcTree};
use cops_steward_engine::views::LocalFacts;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

const NOW: f64 = 1_700_000_000.0;
type Calls = Arc<Mutex<Vec<String>>>;

fn write(p: &Path, v: &Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

/// Çalışan `alfa` oturumu; `pids` canlı tarama (döküm ondan geri kalabilir).
struct Src {
    text: String,
    active: f64,
    pids: Vec<&'static str>,
    kids: Vec<ProcChild>,
}

impl Src {
    fn new(text: &str, active: f64) -> Src {
        Src {
            text: text.into(),
            active,
            pids: vec!["alfa"],
            kids: vec![],
        }
    }
}

struct Tree(Vec<ProcChild>);
impl ProcTree for Tree {
    fn children(&mut self, _pid: i64) -> Result<Vec<ProcChild>, String> {
        Ok(self.0.clone())
    }
}

impl Sources for Src {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        Ok(vec![
            json!({"name": "alfa", "running": true, "cwd": "/yok", "cli": "claude", "tmux": true,
                   "busy": false, "history_size": 10})
            .as_object()
            .cloned()
            .unwrap(),
        ])
    }
    fn local_facts(&mut self, _r: &[Doc]) -> indexmap::IndexMap<String, LocalFacts> {
        let f = LocalFacts {
            last_assistant: self.text.clone(),
            last_activity: self.active,
            started_at: NOW - 9000.0,
            ..Default::default()
        };
        [("alfa".to_string(), f)].into_iter().collect()
    }
    fn local_pids(&mut self) -> Result<HashMap<String, i64>, String> {
        Ok(self.pids.iter().map(|n| (n.to_string(), 42)).collect())
    }
    fn proc_tree(&mut self) -> Option<Box<dyn ProcTree>> {
        Some(Box::new(Tree(self.kids.clone())))
    }
}

struct NoPane;
impl Local for NoPane {
    fn session(&mut self, _: &str) -> Option<LocalSess> {
        None
    }
    fn tmux_backed(&mut self, _: u32) -> bool {
        false
    }
    fn pane_ansi(&mut self, _: &str) -> Option<String> {
        None
    }
    fn open_dialog_reason(&mut self, _: &LocalSess) -> String {
        String::new()
    }
}

struct Ops(Calls);
impl Ops {
    fn say(&self, t: String) {
        self.0.lock().unwrap().push(t);
    }
}
impl SessOps for Ops {
    fn running(&mut self, _: &str) -> Option<LocalSess> {
        None
    }
    fn session_waiting(&mut self, _: &LocalSess) -> String {
        String::new()
    }
    fn resolved_local_name(&mut self, name: &str) -> String {
        name.to_string()
    }
    fn act_handover(&mut self, name: &str, _: &str) -> Value {
        self.say(format!("handover {name}"));
        json!({"ok": true})
    }
    fn act_stop(&mut self, name: &str, exact: bool) -> Value {
        self.say(format!("stop {name} exact={exact}"));
        json!({"ok": true})
    }
    fn brain_start_fresh(&mut self) -> Value {
        panic!("kapatma beyin açmaz")
    }
    fn main_model_effort(&mut self, _: &str, _: &str) -> (String, String) {
        panic!("kapatma oturum açmaz")
    }
    fn ensure_running_fresh_exact(&mut self, _: &str, _: &str, _: &str) -> Value {
        panic!("kapatma oturum açmaz")
    }
    fn mark_card_stale(&mut self, _: &str) {}
    fn has_periodic_label(&mut self, _: &str) -> bool {
        false
    }
}

struct W {
    tmp: tempfile::TempDir,
    reader: Reader,
    db: ShadowDb,
    owner: Owner,
    calls: Calls,
}

/// Devralınmış, KAPALI `default` kimliği; `alfa` projesi ve oturumu.
fn world(shutdown: Value) -> W {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    write(
        &d.join("settings.json"),
        &json!({"steward": {"enabled": "off", "mode": "act"}}),
    );
    write(
        &d.join("steward/projects.json"),
        &json!({"alfa": {"phase": "planned"}}),
    );
    write(
        &d.join("steward/state.json"),
        &json!({"owned": {"alfa": "alfa"}, "shutdown": shutdown}),
    );
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    let reader = Reader::new(d);
    let db = ShadowDb::open(&d.join("steward_engine.db")).unwrap();
    let mut owner = Owner::new(600.0);
    owner.sync(&reader, &db, &["default".to_string()], NOW);
    assert!(owner.holds("default"));
    W {
        reader,
        db,
        owner,
        calls: Calls::default(),
        tmp,
    }
}

impl W {
    fn fx(&self, now: f64, sess: bool) -> RealEffects {
        self.fx_for("default", now, sess)
    }

    fn fx_for(&self, sid: &str, now: f64, sess: bool) -> RealEffects {
        let settings = self.reader.settings().unwrap();
        let cfg: Config = self.reader.config(&settings, sid).unwrap();
        let index = self.reader.ownership_index(&settings).unwrap();
        let state = self.reader.state(sid).unwrap();
        let world = self.reader.world(sid, &cfg, &index, &state, None);
        let gate = GateOwned {
            sid: sid.into(),
            role: cfg.role.clone(),
            cfg,
            world,
            known_hosts: Default::default(),
            fresh_auto: Default::default(),
            fresh_human: Default::default(),
            blueprints: Default::default(),
        };
        let notes = self.calls.clone();
        let fx = RealEffects::new(
            self.tmp.path(),
            sid,
            "",
            self.reader.projects(sid).unwrap(),
            Box::new(move || now),
            Box::new(|k| "ab".repeat(k)),
        )
        .with_gate(gate)
        .with_local(Box::new(NoPane))
        .with_detail_runner(
            Arc::new(|_: &str| -> Result<String, String> { Ok(String::new()) }),
            true,
        )
        .with_notifier(Box::new(move |t| {
            notes.lock().unwrap().push(format!("ntfy {t}"));
            true
        }));
        if sess {
            fx.with_sess(Box::new(Ops(self.calls.clone())))
        } else {
            fx
        }
    }

    fn shutdown(&self, src: &mut Src, now: f64, sess: bool) -> Vec<(String, Value)> {
        let mut fx_of = |_: &str| Some(Box::new(self.fx(now, sess)) as Box<dyn Effects>);
        let ready = ["default".to_string()];
        shutdown_round(
            &self.reader,
            &self.db,
            src,
            &self.owner,
            &ready,
            &|| now,
            &mut fx_of,
        )
    }

    fn sd(&self) -> Value {
        self.reader.state("default").unwrap()["shutdown"].clone()
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.tmp.path().join("steward/log.jsonl")).unwrap_or_default()
    }
}

#[test]
fn shutdown_hands_over_then_stops_by_exact_name_then_finishes() {
    let w = world(json!({"started": NOW - 10.0, "items": {}}));
    // sessiz ve boşta: yalnız devir istenir
    let mut src = Src::new("bitti", NOW - 5000.0);
    let r = w.shutdown(&mut src, NOW, true);
    assert_eq!(r[0].1["done"], json!(false), "{r:?}");
    assert_eq!(w.calls(), ["handover alfa"]);
    assert_eq!(w.sd()["items"]["alfa"]["stage"], json!("ho"));
    // devir notu yazılmadı: durdurma yok
    assert!(!w.shutdown(&mut src, NOW + 60.0, true).is_empty());
    assert!(w.calls().is_empty());
    // not yazıldı: TAM adla durdurulur
    let mut src = Src::new("READY FOR HANDOVER", NOW + 90.0);
    let r = w.shutdown(&mut src, NOW + 120.0, true);
    assert_eq!(w.calls(), ["stop alfa exact=true"], "{r:?}");
    assert_eq!(r[0].1["done"], json!(true), "{r:?}");
    assert!(w.log().contains("shutdown_done"));
    // biten kapatma yeniden koşmaz
    assert!(w.shutdown(&mut src, NOW + 180.0, true).is_empty());
}

#[test]
fn background_shell_blocks_the_handover() {
    let w = world(json!({"started": NOW - 10.0, "items": {}}));
    let mut src = Src::new("bitti", NOW - 5000.0);
    src.kids = vec![ProcChild {
        name: Some("bash".into()),
        argv: Some(vec![
            "bash".into(),
            "-c".into(),
            "source /x/shell-snapshots/a.sh && eval 'make'".into(),
        ]),
        create_time: Some(NOW - 100.0),
    }];
    w.shutdown(&mut src, NOW, true);
    assert!(w.calls().is_empty());
    assert_eq!(
        w.sd()["items"]["alfa"]["blocked"],
        json!("background shell command running")
    );
}

/// Bağsız kapı, uzak proje, geride kalmış döküm, başkasının kimliği: hiçbir eylem ve `shutdown` kaydına dokunma yok.
#[test]
fn shutdown_does_not_start_when_it_cannot_be_exact() {
    let sd = json!({"started": NOW - 10.0, "items": {}});
    let w = world(sd.clone());
    let mut src = Src::new("bitti", NOW - 5000.0);
    // oturum kapıları yok; üç turda sahibe BİR bildirim
    for i in 0..5 {
        assert!(w
            .shutdown(&mut src, NOW + 60.0 * f64::from(i), false)
            .is_empty());
    }
    let notes = w.calls();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("--wire-sess"), "{notes:?}");
    assert_eq!(w.log().matches("engine_shutdown_stalled").count(), 1);
    assert!(tick_gate(&w.reader, "default", false).is_err());
    assert!(tick_gate(&w.reader, "default", true).is_ok());
    // dökümde görünmeyen canlı beyin / dökümde çalışan ama canlıda olmayan oturum
    for pids in [vec!["alfa", "degnekci"], vec![]] {
        src.pids = pids;
        assert!(w.shutdown(&mut src, NOW, true).is_empty());
    }
    src.pids = vec!["alfa", "sahibin-oturumu"]; // başkasının oturumu geciktirmez
    assert_eq!(w.shutdown(&mut src, NOW, true).len(), 1);
    assert_eq!(w.calls(), ["handover alfa"]);

    let w = world(sd.clone());
    write(
        &w.tmp.path().join("steward/projects.json"),
        &json!({"alfa": {"phase": "planned"}, "uzak": {"phase": "planned", "host": "node_b"}}),
    );
    assert!(w.shutdown(&mut src, NOW, true).is_empty());
    assert!(tick_gate(&w.reader, "default", true).is_err());
    assert_eq!(w.sd(), sd);

    // bayrak geri alındı, kilit henüz bizde
    let w = world(sd.clone());
    engine::set_flag(w.tmp.path(), "default", Engine::Python).unwrap();
    assert!(w.shutdown(&mut src, NOW, true).is_empty());
    assert!(w.calls().is_empty());
    assert_eq!(w.sd(), sd);
}

/// `steward up` sonrası tam kapatma iptal edilir; oturum kapıları gerekmez, tick kapısı açıktır.
#[test]
fn reopened_identity_cancels_the_shutdown() {
    let w = world(json!({"started": NOW - 10.0, "items": {}}));
    write(
        &w.tmp.path().join("settings.json"),
        &json!({"steward": {"enabled": "on", "mode": "act", "engine": "rust"}}),
    );
    assert!(tick_gate(&w.reader, "default", false).is_ok());
    let mut src = Src::new("bitti", NOW - 5000.0);
    assert!(w.shutdown(&mut src, NOW, false).is_empty());
    assert_eq!(w.sd()["cancelled"], json!(true));
    assert!(w.calls().is_empty());
}

#[test]
fn disabled_identity_only_records_markers() {
    let w = world(json!({"done": 1.0}));
    let mut src = Src::new(
        "Bitti.\n\nSTEWARD-ASK: Hangi renk olsun, mavi mi yeşil mi?",
        NOW - 100.0,
    );
    let mut fx_of = |_: &str| Some(Box::new(w.fx(NOW, true)) as Box<dyn Effects>);
    let all = ["default".to_string()];
    let mut run = |ready: &[String]| {
        passive_round(
            &w.reader,
            &mut src,
            &w.owner,
            &all,
            ready,
            &|| NOW,
            &mut fx_of,
        )
    };
    assert!(run(&[]).is_empty());
    let r = run(&all);
    assert_eq!(r[0].1, json!({"ok": true, "recorded": 1}));
    let qs = w.reader.questions("default").unwrap();
    assert!(qs.iter().any(|q| q.text.contains("Hangi renk")), "{qs:?}");
    // aynı metin ikinci kez kaydedilmez
    let r = run(&all);
    assert_eq!(r[0].1["recorded"], json!(0));
    let calls = w.calls();
    assert!(calls.iter().all(|c| c.starts_with("ntfy ")), "{calls:?}");
}

/// İkinci kapalı kimliğin `owned` oturumu paylaşılan görünümde projesini kaybetmez; ilk kimlik onu kayıtsız sanmaz.
#[test]
fn shared_passive_views_keep_the_second_identitys_project() {
    let mut w = world(json!({"done": 1.0}));
    let d = w.tmp.path().to_path_buf();
    write(
        &d.join("settings.json"),
        &json!({"steward": {"enabled": "off", "mode": "act"},
                "stewards": {"aux": {"enabled": "off", "mode": "act"}}}),
    );
    write(&d.join("steward/projects.json"), &json!({}));
    write(&d.join("steward/state.json"), &json!({}));
    write(
        &d.join("steward/stewards/aux/projects.json"),
        &json!({"beta": {"phase": "planned"}}),
    );
    write(
        &d.join("steward/stewards/aux/state.json"),
        &json!({"owned": {"beta": "alfa"}}),
    );
    engine::set_flag(&d, "aux", Engine::Rust).unwrap();
    let all = ["default".to_string(), "aux".to_string()];
    w.owner.sync(&w.reader, &w.db, &all, NOW);
    let mut src = Src::new("Bitti.\n\nSTEWARD-ASK: Hangi renk?", NOW - 100.0);
    let mut fx_of = |sid: &str| Some(Box::new(w.fx_for(sid, NOW, true)) as Box<dyn Effects>);
    passive_round(
        &w.reader,
        &mut src,
        &w.owner,
        &all,
        &all,
        &|| NOW,
        &mut fx_of,
    );
    let aux = w.reader.questions("aux").unwrap();
    assert_eq!(
        aux.iter().map(|q| q.project.as_str()).collect::<Vec<_>>(),
        ["beta"]
    );
    assert!(w.reader.questions("default").unwrap().is_empty());
}

/// İş yokken uygulayıcı hiç kurulmaz; iletilecek iş yalnız açık ve `act` kimlikte ara tick ister.
#[test]
fn fast_step_builds_effects_only_when_needed_and_kicks_enabled_act_identity() {
    if !crate::in_own_process() {
        return;
    }
    let w = world(json!({"done": 1.0}));
    let built = std::cell::Cell::new(0);
    let step = |now: f64| {
        jobs_fast_step(&w.reader, &w.owner, "default", now, &mut |_| {
            built.set(built.get() + 1);
            Some(Box::new(w.fx(now, true)) as Box<dyn Effects>)
        })
    };
    write(
        &w.tmp.path().join("steward/jobs.json"),
        &json!([{"id": 7, "service": "varaka", "project": "alfa", "state": "done"}]),
    );
    assert!(!step(NOW), "kapalı kimlik");
    write(
        &w.tmp.path().join("settings.json"),
        &json!({"steward": {"enabled": "on", "mode": "act", "engine": "rust"}}),
    );
    assert!(step(NOW + 100.0));
    assert!(!step(NOW + 104.0), "ara tick aralığı");
    std::fs::write(w.tmp.path().join("steward/PANIC"), "x").unwrap();
    assert!(!step(NOW + 200.0), "PANIC");
    assert_eq!(built.get(), 0);
}
