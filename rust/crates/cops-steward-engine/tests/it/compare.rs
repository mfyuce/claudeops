//! C8b dilim 2: gölge <-> Python günlüğü karşılaştırması (saf). Zaman damgaları `mktime_iso_seconds` ile kurulur:
//! test her `TZ`de tutarlı.
use cops_steward_core::pyc::mktime_iso_seconds;
use cops_steward_engine::compare::{compare, parse_log};
use cops_steward_engine::shadowdb::ShadowRow;
use serde_json::{json, Value};

fn t(s: &str) -> f64 {
    mktime_iso_seconds(s).unwrap()
}

fn row(at: &str, actions: Value, dry: Value, gaps: &[&str]) -> ShadowRow {
    ShadowRow {
        sid: "default".into(),
        at: t(at),
        mode: "act".into(),
        actions: actions.to_string(),
        dry: dry.to_string(),
        logs: "[]".into(),
        gaps: json!(gaps).to_string(),
        ..Default::default()
    }
}

fn line(ts: &str, event: &str, kind: &str, name: &str, reason: &str) -> String {
    let mut v = json!({"ts": ts, "event": event, "name": name, "reason": reason});
    if event == "action" {
        v["kind"] = json!(kind);
    }
    v.to_string()
}

#[test]
fn parse_log_reads_actions_and_would() {
    let text = [
        line("2026-12-13T20:00:00", "action", "start", "alfa", "planned"),
        "{bozuk".to_string(),
        line("2026-12-13T20:00:05", "would:directive", "", "beta", "idle"),
        json!({"ts": "2026-12-13T20:00:06", "event": "tick", "n": 1}).to_string(),
        line("hatalı", "action", "stop", "x", "y"),
    ]
    .join("\n");
    let ev = parse_log(&text);
    assert_eq!(ev.len(), 2);
    assert_eq!((ev[0].dry, ev[0].sig.0.as_str()), (false, "start"));
    assert_eq!(
        (ev[1].dry, ev[1].sig.0.as_str(), ev[1].sig.1.as_str()),
        (true, "directive", "beta")
    );
}

#[test]
fn compare_classifies_differences() {
    let a = |k: &str, n: &str, r: &str| json!({"kind": k, "name": n, "reason": r, "payload": {}});
    let rows = vec![
        // Python aynı eylemi 10 dk önce yazdı, sonrası tekilleştirme: eşleşir
        row(
            "2026-12-13T20:10:00",
            json!([a("start", "alfa", "planned")]),
            json!([]),
            &["todo_callbacks"],
        ),
        // Python'da hiç yok: gölgeye özgü, boşluklu
        row(
            "2026-12-13T20:11:00",
            json!([]),
            json!([a("directive", "beta", "idle")]),
            &["todo_callbacks"],
        ),
        // boşluksuz satırda fark: açıklanamayan
        row(
            "2026-12-13T20:12:00",
            json!([a("stop", "gamma", "done")]),
            json!([]),
            &[],
        ),
        ShadowRow {
            sid: "default".into(),
            at: t("2026-12-13T20:13:00"),
            error: "unreadable".into(),
            ..Default::default()
        },
        ShadowRow {
            sid: "default".into(),
            at: t("2026-12-13T20:14:00"),
            skipped: "disabled".into(),
            ..Default::default()
        },
    ];
    let text = [
        line("2026-12-13T20:00:00", "action", "start", "alfa", "planned"),
        line(
            "2026-12-13T20:11:30",
            "action",
            "handover",
            "delta",
            "context",
        ),
        line("2026-12-14T09:00:00", "action", "start", "zeta", "planned"), // gölge koşmadı: sayılmaz
    ]
    .join("\n");
    let r = compare("default", &rows, &parse_log(&text), 120.0);
    assert_eq!(
        (r["errors"].as_u64(), r["skipped"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(
        (r["shadow_compared"].as_u64(), r["shadow_matched"].as_u64()),
        (Some(3), Some(1))
    );
    let so: Vec<(&str, &str)> = r["shadow_only"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["name"].as_str().unwrap(), x["class"].as_str().unwrap()))
        .collect();
    assert_eq!(
        so,
        [("beta", "gap:todo_callbacks"), ("gamma", "unexplained")]
    );
    let po: Vec<&str> = r["python_only"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap())
        .collect();
    assert_eq!(po, ["delta"], "{r}");
    assert_eq!(r["classes"]["unexplained"].as_u64(), Some(1));
}

#[test]
fn compare_without_live_rows_is_empty() {
    let rows = vec![ShadowRow {
        sid: "x".into(),
        at: 1.0,
        error: "e".into(),
        ..Default::default()
    }];
    let r = compare("x", &rows, &[], 60.0);
    assert_eq!(
        (r["rows"].as_u64(), r["shadow_compared"].as_u64()),
        (Some(1), Some(0))
    );
}

#[test]
fn binary_compare_needs_db() {
    let tmp = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_cops-stewardd"))
        .args([
            "compare",
            "--state-dir",
            tmp.path().to_str().unwrap(),
            "--sid",
            "default",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        !tmp.path().join("steward_engine.db").exists(),
        "compare db oluşturmaz"
    );
}
