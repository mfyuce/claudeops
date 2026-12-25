//! C8c kabul: yalıtılmış `CLAUDEOPS_DIR` + sahte saat. Rust motoru ve GERÇEK Python kapısı (`py/claudeops/steward_engine.py`,
//! alt süreç) aynı kimliği ASLA birlikte işlemez; devir ve geri dönüş her yönde; Rust ölünce Python devralmaz (K4 a).
use cops_steward_engine::engine::{self, Engine, EngineLock, Owner};
use cops_steward_engine::reader::Reader;
use cops_steward_engine::shadowdb::ShadowDb;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

fn write(p: &Path, v: &Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

fn fixture(dir: &Path) {
    write(
        &dir.join("settings.json"),
        &json!({"steward": {"enabled": true, "mode": "observe", "tick_seconds": 60},
                "stewards": {"iso": {"enabled": false}, "rev": {"role": "reviewer"}}, "other": {"keep": 1}}),
    );
    write(&dir.join("steward/projects.json"), &json!({}));
    write(&dir.join("steward/stewards/iso/projects.json"), &json!({}));
}

const PY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../py");

fn py_cmd(dir: &Path, body: &str) -> Command {
    let mut c = Command::new("python3");
    c.current_dir(dir).arg("-c").arg(format!(
        "import sys; sys.path.insert(0, {PY:?})\nfrom claudeops import steward_engine as se\n{body}"
    ));
    c.env("CLAUDEOPS_DIR", dir)
        .env("CLAUDEOPS_DIAG_LOG", dir.join("diag.log"));
    c
}

/// Python `python_gate(sid)` bu anda `True` mu (kapıyı açıp kapatır).
fn py_gate(dir: &Path, sid: &str) -> bool {
    let out = py_cmd(
        dir,
        &format!("with se.python_gate({sid:?}) as ok: print(ok)"),
    )
    .output()
    .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim() == "True"
}

fn setup() -> (tempfile::TempDir, Reader, ShadowDb) {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let r = Reader::new(tmp.path());
    let db = ShadowDb::open(&tmp.path().join("steward_engine.db")).unwrap();
    (tmp, r, db)
}

fn sids() -> Vec<String> {
    vec!["default".into(), "iso".into()]
}

fn events(db: &ShadowDb, sid: &str) -> Vec<String> {
    db.mem_get(sid, "events")
        .unwrap()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|e| e["kind"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn flag_roundtrip_touches_only_engine_key() {
    let (tmp, _r, _db) = setup();
    let d = tmp.path();
    assert_eq!(engine::flag_of(d, "default"), Engine::Python);
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    engine::set_flag(d, "iso", Engine::Rust).unwrap();
    assert_eq!(engine::flag_of(d, "default"), Engine::Rust);
    assert_eq!(engine::flag_of(d, "iso"), Engine::Rust);
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap()).unwrap();
    assert_eq!(v["steward"]["tick_seconds"], 60);
    assert_eq!(v["other"]["keep"], 1);
    assert_eq!(v["stewards"]["iso"]["enabled"], false);
    assert_eq!(v["stewards"]["rev"]["role"], "reviewer");
    engine::set_flag(d, "default", Engine::Python).unwrap();
    assert_eq!(engine::flag_of(d, "default"), Engine::Python);
    // bozuk ayarda yazılmaz, okuma python
    std::fs::write(d.join("settings.json"), "{bozuk").unwrap();
    assert!(engine::set_flag(d, "default", Engine::Rust).is_err());
    assert_eq!(engine::flag_of(d, "default"), Engine::Python);
}

/// Her yönde devir; her adımda Python kapısı ve Rust kilidi birlikte "içeride" olamaz.
#[test]
fn handover_both_directions_never_both_engines() {
    let (tmp, r, db) = setup();
    let d = tmp.path();
    let mut owner = Owner::new(600.0);
    // başlangıç: Python işler, Rust kilit almaz
    assert!(owner.sync(&r, &db, &sids(), 1000.0).is_empty());
    assert!(py_gate(d, "default"));
    // Python -> Rust
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    assert!(
        !py_gate(d, "default"),
        "bayrak rust: kilit alınmadan da Python durur"
    );
    let ev = owner.sync(&r, &db, &sids(), 1010.0);
    assert_eq!(ev[0]["kind"], "engine_takeover");
    assert!(owner.holds("default") && !owner.holds("iso"));
    assert!(!py_gate(d, "default"));
    assert!(py_gate(d, "iso"), "öteki kimlik Python'da kalır");
    assert!(
        EngineLock::try_acquire(&r.root("default"))
            .unwrap()
            .is_none(),
        "ikinci Rust motoru alamaz"
    );
    assert_eq!(
        db.mem_get("default", "first_tick_observe").unwrap(),
        Some(json!(true))
    );
    assert!(engine::take_first_tick_observe(&db, "default", 1011.0));
    assert!(
        !engine::take_first_tick_observe(&db, "default", 1012.0),
        "bayrak tüketildi"
    );
    assert!(!engine::take_first_tick_observe(&db, "iso", 1012.0));
    // Rust -> Python
    engine::set_flag(d, "default", Engine::Python).unwrap();
    assert!(
        !py_gate(d, "default"),
        "Rust kilidi bırakmadan Python girmez"
    );
    let ev = owner.sync(&r, &db, &sids(), 1020.0);
    assert_eq!(ev[0]["kind"], "engine_released");
    assert!(py_gate(d, "default"));
    assert_eq!(
        events(&db, "default"),
        ["engine_takeover", "engine_released"]
    );
    // olaylar kimliğin log.jsonl'ine de yazıldı (Python günlüğünde görünür)
    let log = std::fs::read_to_string(r.root("default").join("log.jsonl")).unwrap();
    let evs: Vec<String> = log
        .lines()
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(l).unwrap()["event"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(evs, ["engine_takeover", "engine_released"]);
}

/// K4 (a): Rust öldü (kilit bırakıldı), bayrak `rust` kaldı: Python DEVRALMAZ.
#[test]
fn rust_death_python_does_not_take_over() {
    let (tmp, r, db) = setup();
    let d = tmp.path();
    engine::set_flag(d, "iso", Engine::Rust).unwrap();
    let mut owner = Owner::new(600.0);
    owner.sync(&r, &db, &sids(), 1.0);
    assert!(owner.holds("iso"));
    drop(owner); // süreç ölümü: çekirdek kilidi bırakır
    assert!(!engine::lock_held_by_other(&r.root("iso")));
    assert!(!py_gate(d, "iso"));
    for body in [
        "from claudeops.commands import web_steward as ws\nprint(ws.tick_once('manual','iso').get('skipped'))",
        "from claudeops.commands import web_steward as ws\nprint(ws.passive_scan('iso').get('skipped'))",
        "from claudeops.commands import web_steward as ws\nprint(ws.shutdown_tick('iso'))",
        "from claudeops.commands import web_steward as ws\nprint(ws.http_post('/api/steward/tick', {'steward': 'iso'}).get('error'))",
    ] {
        let out = py_cmd(d, body).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let got = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(["engine", "None", "engine_rust"].contains(&got.as_str()), "{body}: {got}");
    }
}

/// Python süren işte (paylaşımlı kilit) iken Rust alamaz; süre dolunca bayrak python'a döner, Python çalışır.
#[test]
fn python_busy_blocks_rust_then_timeout_reverts_flag() {
    let (tmp, r, db) = setup();
    let d = tmp.path();
    let mut child = py_cmd(
        d,
        "with se.python_gate('default') as ok:\n    print(ok, flush=True)\n    sys.stdin.readline()",
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "True");
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    let mut owner = Owner::new(600.0);
    assert!(
        owner.sync(&r, &db, &sids(), 0.0).is_empty(),
        "Python içeride: bekler"
    );
    assert!(!owner.holds("default"));
    assert!(owner.sync(&r, &db, &sids(), 599.0).is_empty());
    let ev = owner.sync(&r, &db, &sids(), 600.0);
    assert_eq!(ev[0]["kind"], "handover_timeout");
    assert_eq!(engine::flag_of(d, "default"), Engine::Python);
    // Python işini bitirir; kapı yeniden açılır, Rust hiç tutmadı
    child.stdin.as_mut().unwrap().write_all(b"\n").unwrap();
    child.wait().unwrap();
    assert!(py_gate(d, "default"));
    assert!(!owner.holds("default"));
    // Python bitince ikinci denemede Rust devralabilir
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    let ev = owner.sync(&r, &db, &sids(), 700.0);
    assert_eq!(ev[0]["kind"], "engine_takeover");
}

/// Python bayrak `python`ken bile kilidi başka bir Rust motoru tutuyorsa atlar.
#[test]
fn exclusive_lock_alone_stops_python() {
    let (tmp, r, _db) = setup();
    let l = EngineLock::try_acquire(&r.root("default"))
        .unwrap()
        .unwrap();
    assert!(!py_gate(tmp.path(), "default"));
    drop(l);
    assert!(py_gate(tmp.path(), "default"));
}

/// Silinen kimlik: kilit bırakılır, taşınan dizin hiçbir yazımla yeniden yaratılmaz; aynı adla yaratılan yenisi eski kilitle sahiplenilmez.
#[test]
fn removed_identity_is_let_go_without_a_trace() {
    let (tmp, r, db) = setup();
    let d = tmp.path();
    engine::set_flag(d, "iso", Engine::Rust).unwrap();
    let mut owner = Owner::new(600.0);
    owner.sync(&r, &db, &sids(), 1000.0);
    assert!(owner.holds("iso"));
    let root = r.root("iso");
    std::fs::rename(&root, d.join("eski")).unwrap();
    struct Boom;
    impl cops_steward_engine::shadow::Sources for Boom {
        fn status_rows(&mut self) -> Result<Vec<cops_steward_engine::reader::Doc>, String> {
            panic!("okunmamalı")
        }
        fn local_facts(
            &mut self,
            _: &[cops_steward_engine::reader::Doc],
        ) -> indexmap::IndexMap<String, cops_steward_engine::views::LocalFacts> {
            Default::default()
        }
    }
    let (_, rep) = cops_steward_engine::tickloop::live_tick(
        &r, &db, &mut Boom, &owner, "iso", 1001.0, None, true, None,
    );
    assert_eq!(rep.state, "removed");
    let ev = owner.sync(&r, &db, &["default".to_string()], 1010.0);
    assert_eq!(ev[0]["kind"], "engine_lock_gone");
    assert!(!owner.holds("iso") && !root.exists());
    // yeniden yaratılan kimlik: yeni dosyanın kilidi alınır
    write(&root.join("projects.json"), &json!({}));
    let ev = owner.sync(&r, &db, &sids(), 1020.0);
    assert_eq!(ev[0]["kind"], "engine_takeover");
    assert!(EngineLock::try_acquire(&root).unwrap().is_none());
}

#[test]
fn precheck_and_cli() {
    let (tmp, r, _db) = setup();
    let d = tmp.path();
    let (t, c) = engine::cli(d, &["status"]);
    assert_eq!(c, 0, "{t}");
    assert!(
        t.contains("default") && t.contains("iso") && !t.contains("rev"),
        "{t}"
    );
    assert!(t.contains("python") && t.contains("serbest"));
    // ön denetim: süren kapatma
    write(
        &d.join("steward/state.json"),
        &json!({"shutdown": {"started": 1.0}}),
    );
    let (t, c) = engine::cli(d, &["default", "rust"]);
    assert_eq!(c, 1, "{t}");
    assert!(t.contains("kapatma"), "{t}");
    assert_eq!(engine::flag_of(d, "default"), Engine::Python);
    write(
        &d.join("steward/state.json"),
        &json!({"shutdown": {"done": 5.0}, "persist_retry": {"q1": {}}}),
    );
    assert!(engine::cli(d, &["default", "rust"])
        .0
        .contains("persist_retry"));
    write(
        &d.join("steward/state.json"),
        &json!({"act_journal": [{"id": 1}]}),
    );
    assert!(engine::cli(d, &["default", "rust"])
        .0
        .contains("act_journal"));
    write(&d.join("steward/state.json"), &json!({}));
    // Python'daki cevap kapısı eklentisi burada yok: açıkken devredilmez, sonradan açılırsa tick durmaz
    let settings = |gate: &str| {
        let mut v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.join("settings.json")).unwrap())
                .unwrap();
        v["steward"]["ask_gate"] = json!(gate);
        write(&d.join("settings.json"), &v);
    };
    settings("on");
    assert!(engine::cli(d, &["default", "rust"]).0.contains("ask_gate"));
    assert_eq!(engine::tick_gate(&r, "default", false), Ok(()));
    settings("off");
    // reviewer ve bilinmeyen kimlik devredilmez
    assert_eq!(engine::cli(d, &["rev", "rust"]).1, 2);
    assert_eq!(engine::cli(d, &["nope", "rust"]).1, 2);
    // R1-04: yazma uçları stewardd'de sunulmadan devir yapılmaz (panel cevabı ve beyin araçları kilitlenirdi)
    let (t, c) = engine::cli(d, &["default", "rust"]);
    assert_eq!(c, 1, "{t}");
    assert!(t.contains("POST /api/steward/*"), "{t}");
    assert_eq!(engine::flag_of(d, "default"), Engine::Python);
    // elle açılmış bayrak ve geri dönüş
    engine::set_flag(d, "default", Engine::Rust).unwrap();
    assert!(engine::cli(d, &["default", "rust"])
        .0
        .contains("zaten rust"));
    assert_eq!(engine::cli(d, &["default", "python"]).1, 0);
    assert_eq!(engine::flag_of(d, "default"), Engine::Python);
    assert_eq!(engine::cli(d, &["a", "b", "c"]).1, 2);
    let _ = r;
}

/// İkili `--own-engine`: bayrak `rust` kimliğin kilidi alınır, olay yazılır, `last_tick` belleği dolar; süreç çıkınca kilit serbest.
#[test]
fn binary_own_engine_takes_flagged_sid_only() {
    let (tmp, r, _db) = setup();
    let d = tmp.path();
    engine::set_flag(d, "iso", Engine::Rust).unwrap();
    let status = d.join("status.json");
    std::fs::write(&status, r#"{"sessions":[],"hosts":[]}"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_cops-stewardd"))
        .args(["--state-dir"])
        .arg(d)
        .arg("--status-file")
        .arg(&status)
        .args(["--own-engine", "--once"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("engine_takeover") && text.contains("iso"),
        "{text}"
    );
    let db = ShadowDb::open(&d.join("steward_engine.db")).unwrap();
    assert_eq!(events(&db, "iso"), ["engine_takeover"]);
    assert!(events(&db, "default").is_empty());
    assert_eq!(
        db.mem_get("iso", "last_tick").unwrap().unwrap()["engine"],
        "rust"
    );
    assert!(
        !engine::lock_held_by_other(&r.root("iso")),
        "süreç çıktı: kilit serbest"
    );
    assert!(
        !py_gate(d, "iso"),
        "ölü Rust + bayrak rust: Python yine devralmaz"
    );
}
