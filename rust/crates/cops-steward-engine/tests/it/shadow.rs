//! C8b iskelet testleri: salt okuma güvencesi, görünüm kurucu, gölge db, ikili uçtan uca. Hepsi geçici dizinde.
use cops_steward_core::types::Config;
use cops_steward_engine::reader::{Doc, Reader};
use cops_steward_engine::shadow::{shadow_tick, Sources};
use cops_steward_engine::shadowdb::{ShadowDb, ShadowRow};
use cops_steward_engine::views::{local_views, LocalFacts};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

struct Fake {
    rows: Vec<Doc>,
    facts: IndexMap<String, LocalFacts>,
}

impl Sources for Fake {
    fn status_rows(&mut self) -> Result<Vec<Doc>, String> {
        Ok(self.rows.clone())
    }
    fn local_facts(&mut self, _rows: &[Doc]) -> IndexMap<String, LocalFacts> {
        self.facts.clone()
    }
}

fn obj(v: Value) -> Doc {
    v.as_object().cloned().unwrap()
}

fn write(p: &Path, v: &Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

/// Kimlik `default` (act, açık) + `ikinci` (kapalı); `default`un iki projesi, biri çalışıyor.
fn fixture(root: &Path) {
    write(
        &root.join("settings.json"),
        &json!({"steward": {"enabled": true, "mode": "act"},
                "stewards": {"ikinci": {"enabled": false, "mode": "observe"}}}),
    );
    let st = root.join("steward");
    let cwd = root.join("work");
    std::fs::create_dir_all(cwd.join("alfa")).unwrap();
    std::fs::create_dir_all(cwd.join("beta")).unwrap();
    write(
        &st.join("projects.json"),
        &json!({
            "alfa": {"phase": "planned", "cwd": cwd.join("alfa").to_str().unwrap(), "notes": "sıradaki: test"},
            "beta": {"phase": "planned", "cwd": cwd.join("beta").to_str().unwrap()},
            "bad name!": {"phase": "planned"},
            "gamma": {"phase": "nonsense", "host": "local"}
        }),
    );
    write(&st.join("state.json"), &json!({"owned": {"alfa": "alfa"}}));
    write(
        &st.join("questions.json"),
        &json!([{"id": "q1", "project": "alfa", "text": "?", "status": "open", "created_at": 1765000000.0}]),
    );
    write(&st.join("ideas.json"), &json!([]));
    write(
        &st.join("stewards/ikinci/projects.json"),
        &json!({"delta": {"phase": "planned"}}),
    );
}

fn rows(root: &Path) -> Vec<Doc> {
    let cwd = root.join("work/alfa");
    vec![
        obj(
            json!({"name": "alfa", "running": true, "cwd": cwd.to_str().unwrap(), "cli": "claude", "tmux": true,
                   "busy": false, "history_size": 10}),
        ),
        obj(json!({"name": "uzakta", "running": true, "host": "node_b", "cli": "claude"})),
    ]
}

/// (göreli yol -> (boyut, içerik)) ; gölge db dosyaları hariç.
fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, d: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().to_string();
            if rel.starts_with("steward_engine.db") {
                continue;
            }
            if p.is_dir() {
                out.insert(format!("{rel}/"), Vec::new());
                walk(base, &p, out);
            } else {
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn shadow_tick_is_read_only_and_records() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fixture(root);
    let before = snapshot(root);
    let reader = Reader::new(root);
    let db = ShadowDb::open(&root.join("steward_engine.db")).unwrap();
    let mut src = Fake {
        rows: rows(root),
        facts: IndexMap::new(),
    };
    for sid in ["default", "ikinci"] {
        let row = shadow_tick(&reader, &mut src, sid, 1_765_000_000.0);
        assert_eq!(row.error, "", "{sid}: {row:?}");
        db.insert(&row).unwrap();
    }
    assert_eq!(snapshot(root), before, "gölge tick durum dizinine yazdı");
    let d = db.recent("default", 5).unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].mode, "act");
    assert_eq!(d[0].skipped, "");
    let actions: Vec<Value> = serde_json::from_str(&d[0].actions).unwrap();
    assert!(
        actions.iter().all(|a| a.get("kind").is_some()),
        "{actions:?}"
    );
    let gaps: Vec<String> = serde_json::from_str(&d[0].gaps).unwrap();
    assert!(
        gaps.contains(&"proc_memory".to_string()) && !gaps.contains(&"local_facts".to_string())
    );
    let i = db.recent("ikinci", 5).unwrap();
    assert_eq!(i[0].skipped, "disabled");
}

#[test]
fn panic_file_forces_observe() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fixture(root);
    std::fs::write(root.join("steward/PANIC"), "").unwrap();
    let mut src = Fake {
        rows: rows(root),
        facts: IndexMap::new(),
    };
    let row = shadow_tick(&Reader::new(root), &mut src, "default", 1_765_000_000.0);
    assert_eq!((row.mode.as_str(), row.error.as_str()), ("observe", ""));
    let actions: Vec<Value> = serde_json::from_str(&row.actions).unwrap();
    assert!(
        actions.is_empty(),
        "observe kipinde eylem uygulanmaz: {actions:?}"
    );
}

#[test]
fn corrupt_document_is_error_not_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fixture(root);
    std::fs::write(root.join("steward/state.json"), "{bozuk").unwrap();
    let before = snapshot(root);
    let mut src = Fake {
        rows: rows(root),
        facts: IndexMap::new(),
    };
    let row = shadow_tick(&Reader::new(root), &mut src, "default", 1_765_000_000.0);
    assert!(row.error.contains("state.json"), "{row:?}");
    assert_eq!(
        snapshot(root),
        before,
        "bozuk belgede kanıt yedeği YAZILMAZ"
    );
}

#[test]
fn reader_project_filters() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let p = Reader::new(tmp.path()).projects("default").unwrap();
    assert_eq!(p.keys().collect::<Vec<_>>(), ["alfa", "beta", "gamma"]);
    assert_eq!(p["gamma"].phase, "planned");
    assert_eq!(p["gamma"].host, "");
}

#[test]
fn local_views_select_and_facts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fixture(root);
    let reader = Reader::new(root);
    let s = reader.settings().unwrap();
    let cfg: Config = reader.config(&s, "default").unwrap();
    let idx = reader.ownership_index(&s).unwrap();
    let world = reader.world("default", &cfg, &idx, &Doc::new(), None);
    let mut r = rows(root);
    r.push(obj(
        json!({"name": "beta20261213", "running": false, "cli": ""}),
    ));
    r.push(obj(
        json!({"name": "kabuk", "running": true, "cli": "shell"}),
    ));
    let mut facts = IndexMap::new();
    facts.insert(
        "alfa".to_string(),
        LocalFacts {
            last_assistant: "bitti".into(),
            context_tokens: Some(5),
            ..Default::default()
        },
    );
    facts.insert(
        "beta20261213".to_string(),
        LocalFacts {
            last_assistant: "x".into(),
            ..Default::default()
        },
    );
    let v = local_views(&r, &facts, &world);
    let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(
        names,
        ["alfa", "beta20261213"],
        "uzak ve shell satırı düşer"
    );
    assert_eq!(
        (v[0].last_assistant.as_str(), v[0].context_tokens),
        ("bitti", Some(5))
    );
    assert_eq!(
        v[1].last_assistant, "",
        "çalışmayan oturuma olgu uygulanmaz"
    );
    assert_eq!(v[1].cli, "claude");
    assert_eq!(
        v[1].blueprint.as_deref(),
        Some("beta"),
        "tarihli ad projeye türer"
    );
}

#[test]
fn shadow_db_private_and_migrates_once() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("steward_engine.db");
    let db = ShadowDb::open(&p).unwrap();
    db.insert(&ShadowRow {
        sid: "default".into(),
        at: 1.0,
        mode: "act".into(),
        ..Default::default()
    })
    .unwrap();
    drop(db);
    let db = ShadowDb::open(&p).unwrap();
    assert_eq!(db.recent("default", 10).unwrap().len(), 1);
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn binary_once_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("state");
    std::fs::create_dir_all(&root).unwrap();
    fixture(&root);
    let status = tmp.path().join("status.json");
    write(&status, &json!({"sessions": rows(&root)}));
    let before = snapshot(&root);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cops-stewardd"))
        .args([
            "--state-dir",
            root.to_str().unwrap(),
            "--status-file",
            status.to_str().unwrap(),
            "--once",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let lines: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let sids: Vec<&str> = lines.iter().map(|l| l["sid"].as_str().unwrap()).collect();
    assert_eq!(sids, ["default", "ikinci"]);
    assert_eq!(snapshot(&root), before);
    let db = ShadowDb::open(&root.join("steward_engine.db")).unwrap();
    let gaps: Vec<String> =
        serde_json::from_str(&db.recent("default", 1).unwrap()[0].gaps).unwrap();
    assert!(gaps.contains(&"local_facts".to_string()));
    let bad = std::process::Command::new(env!("CARGO_BIN_EXE_cops-stewardd"))
        .args(["--once"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2), "--state-dir zorunlu");
}

/// Gölge koşusu (`--apply` YOK) canlı durum dizinine HİÇ yazmaz: çıktı `--db` ile dışarı alınır; dizindeki her dosya (var olan bir
/// `claudeops.db` + `-wal` dahil) bayt bayt aynı kalır, `steward_engine.db` oluşmaz.
#[test]
fn binary_shadow_with_external_db_writes_nothing_into_state_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("state");
    std::fs::create_dir_all(&root).unwrap();
    fixture(&root);
    {
        let c = rusqlite::Connection::open(root.join("claudeops.db")).unwrap();
        c.pragma_update(None, "journal_mode", "WAL").unwrap();
        c.execute_batch("create table t(x); insert into t values (1);")
            .unwrap();
    }
    let status = tmp.path().join("status.json");
    write(&status, &json!({"sessions": rows(&root)}));
    let before = snapshot(&root);
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let db = out_dir.join("shadow.db");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cops-stewardd"))
        .args([
            "--state-dir",
            root.to_str().unwrap(),
            "--status-file",
            status.to_str().unwrap(),
            "--db",
        ])
        .arg(&db)
        .arg("--once")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(snapshot(&root), before, "durum dizini degismemeli");
    assert!(!root.join("steward_engine.db").exists());
    assert!(db.exists(), "cikti --db yoluna yazilir");
}

/// R1-11: `db` ve `dual` arka uçta da gölge koşu canlı `claudeops.db`ye içe aktarma/uydurma YAPMAZ (dosyası olan, DB satırı olmayan
/// belgeler; DB'de farklı duran belge).
#[test]
fn binary_shadow_never_imports_into_the_live_db() {
    for backend in ["db", "dual"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("state");
        std::fs::create_dir_all(&root).unwrap();
        fixture(&root);
        write(
            &root.join("settings.json"),
            &json!({"store_backend": backend, "steward": {"enabled": true, "mode": "act"}}),
        );
        write(&root.join("instances.json"), &json!({}));
        {
            let c = rusqlite::Connection::open(root.join("claudeops.db")).unwrap();
            c.execute_batch(
                "CREATE TABLE docs(name TEXT PRIMARY KEY, body TEXT, version INTEGER, updated REAL);
                 INSERT INTO docs VALUES('steward/state', '{\"eski\": 1}', 1, 2.5);",
            )
            .unwrap();
            c.pragma_update(None, "user_version", cops_state::store::SCHEMA_VERSION)
                .unwrap();
        }
        let status = tmp.path().join("status.json");
        write(&status, &json!({"sessions": rows(&root)}));
        let before = snapshot(&root);
        let db = tmp.path().join("shadow.db");
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_cops-stewardd"))
            .env_remove("CLAUDEOPS_STORE_BACKEND")
            .env_remove("CLAUDEOPS_DB_URL")
            .arg("--state-dir")
            .arg(&root)
            .arg("--status-file")
            .arg(&status)
            .arg("--db")
            .arg(&db)
            .arg("--once")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{backend}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            snapshot(&root) == before,
            "{backend}: gölge koşu durum dizinini değiştirdi"
        );
        let row = &ShadowDb::open(&db).unwrap().recent("default", 1).unwrap()[0];
        assert_eq!(row.error, "", "{backend}: {row:?}");
    }
}
