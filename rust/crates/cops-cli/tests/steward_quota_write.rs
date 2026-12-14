//! CLI-2 `steward quota mode|limit|shutdown|final|poll|budget|day`: Rust <-> Python PARİTE (stdout, stderr, çıkış kodu,
//! `settings.json` baytı). Her durum aynı tohumdan iki kez: Python, sonra tohum geri konup Rust (COPS_PY yok: devredilen
//! biçim 125). Geçici CLAUDEOPS_DIR; gerçek `~/.claude` ve gerçek kota bekçisi ayarı DEĞİŞMEZ.
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs;

fn seed(sb: &Sandbox, settings: Option<&str>, quota: Option<&str>) {
    let p = sb.state().join("settings.json");
    let _ = fs::remove_file(&p);
    if let Some(s) = settings {
        fs::write(&p, s).unwrap();
    }
    let d = sb.state().join("steward");
    fs::create_dir_all(&d).unwrap();
    let q = d.join("quota.json");
    let _ = fs::remove_file(&q);
    if let Some(s) = quota {
        fs::write(&q, s).unwrap();
    }
}

fn case(settings: Option<&str>, quota: Option<&str>, args: &[&str], expect_rust: bool) {
    let sb = Sandbox::new();
    let mut a = vec!["steward", "quota"];
    a.extend_from_slice(args);
    seed(&sb, settings, quota);
    let py = sb.run(&py_cops(), &a);
    let py_settings = fs::read(sb.state().join("settings.json")).ok();
    seed(&sb, settings, quota);
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(&a);
    let rs = c.output().unwrap();
    // Python hata verdiyse (ör. açma onayı) Rust yazmadan devreder
    let expect_rust = expect_rust && py.status.code() == Some(0);
    if expect_rust {
        same(&py, &rs, &format!("{args:?}"));
        assert_eq!(
            py_settings,
            fs::read(sb.state().join("settings.json")).ok(),
            "settings.json baytı {args:?}"
        );
    } else {
        assert_eq!(rs.status.code(), Some(125), "{args:?} devredilmeliydi");
        assert!(
            fs::read(sb.state().join("settings.json")).ok()
                == settings.map(|s| s.as_bytes().to_vec()),
            "devredilen biçim yazmamalı {args:?}"
        );
    }
}

const QUOTA: &str = r#"{"at": 1765700000, "usage": {"week_pct": 41.5}, "decision": {"action": "ok", "cap": 50.0, "reason": "r"}, "stopped": false}"#;

#[test]
fn quota_write_forms() {
    let seeds: [Option<&str>; 4] = [
        None,
        Some("{}"),
        Some(
            r#"{"theme": "dark", "steward_quota": {"mode": "manual", "manual_limit": "70", "day_mon": "80"}}"#,
        ),
        Some(r#"{"steward_quota": {"final_limit": "99"}, "steward": {"lang": "en"}}"#),
    ];
    for s in seeds {
        for q in [None, Some(QUOTA)] {
            for args in [
                &["limit", "80"][..],
                &["limit", "92.5"],
                &["shutdown", "97"],
                &["final", "93"],
                &["poll", "10"],
                &["budget", "60.25"],
                &["mode", "off"],
                &["mode", "manual"],
                &["day", "mon=80"],
                &["day", "mon=80", "tue=", "sun=100"],
                &["day", "tue="],
            ] {
                case(s, q, args, true);
            }
        }
    }
}

#[test]
fn quota_write_delegated_forms() {
    let s = Some(r#"{"steward_quota": {"final_limit": "99"}}"#);
    for args in [
        &["mode", "auto"][..], // son eşik %95 üstü: onay ister (Python hata verir)
        &["mode", "auto", "--confirm"],
        &["mode", "zzz"],
        &["limit", "x"],
        &["limit", "-3"],
        &["limit", "1e2"],
        &["limit"],
        &["day", "xyz=1"],
        &["day"],
        &["check"],
    ] {
        case(s, None, args, false);
    }
    // bozuk settings.json: yazma Python'a
    case(Some("[1]"), None, &["limit", "80"], false);
    case(Some("{not json"), None, &["limit", "80"], false);
}
