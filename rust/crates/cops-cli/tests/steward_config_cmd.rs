//! CLI-2 `steward [-s SID] config KEY [VALUE]`: Rust <-> Python PARİTE (stdout, çıkış kodu, `settings.json` baytı ve
//! `config` denetim satırı). Geçici CLAUDEOPS_DIR; gerçek ayarlara dokunulmaz.
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs;

fn seed(sb: &Sandbox, settings: Option<&str>) {
    let p = sb.state().join("settings.json");
    let _ = fs::remove_file(&p);
    let _ = fs::remove_dir_all(sb.state().join("steward"));
    if let Some(s) = settings {
        fs::write(&p, s).unwrap();
    }
}

fn log(sb: &Sandbox) -> String {
    // ts ve (testte her iki süreç aynı üst süreçten) ppid dahil, yalnız saniye damgası maskelenir
    fs::read_to_string(sb.state().join("steward/log.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| match l.find("\"event\"") {
            Some(i) => {
                // cwd (sandbox'ta Python/Rust farklı dizinden çalışır) maskelenir
                let t = &l[i..];
                match (t.find("\"cwd\": \""), t.find(", \"ppid\"")) {
                    (Some(a), Some(b)) if a < b => format!("{}\"cwd\": #{}", &t[..a], &t[b..]),
                    _ => t.to_string(),
                }
            }
            None => l.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn case(settings: Option<&str>, args: &[&str], expect_rust: bool) {
    let sb = Sandbox::new();
    let mut a = vec!["steward"];
    a.extend_from_slice(args);
    seed(&sb, settings);
    let py = sb.run(&py_cops(), &a);
    let py_set = fs::read(sb.state().join("settings.json")).ok();
    let py_log = log(&sb);
    seed(&sb, settings);
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(&a);
    let rs = c.output().unwrap();
    if expect_rust {
        same(&py, &rs, &format!("{args:?}"));
        assert_eq!(
            py_set,
            fs::read(sb.state().join("settings.json")).ok(),
            "settings {args:?}"
        );
        assert_eq!(py_log, log(&sb), "günlük {args:?}");
    } else {
        assert_eq!(rs.status.code(), Some(125), "{args:?} devredilmeliydi");
        assert_eq!(
            fs::read(sb.state().join("settings.json")).ok(),
            settings.map(|s| s.as_bytes().to_vec()),
            "devir yazmamalı {args:?}"
        );
    }
}

const S: [Option<&str>; 3] = [
    None,
    Some("{}"),
    Some(
        r#"{"theme":"dark","steward":{"mode":"act","tick_seconds":"90","lang":"en","label":"x"},"steward_ids":["iso"],"stewards":{"iso":{"label":"i","tour_minutes":"5"}}}"#,
    ),
];

#[test]
fn config_read_and_write_parity() {
    for s in S {
        for args in [
            &["config", "tick_seconds"][..],
            &["config", "mode"],
            &["config", "enabled"],
            &["config", "lang"],
            &["config", "ask_gate_threshold"],
            &["config", "tick_seconds", "30"],
            &["config", "mode", "act"],
            &["config", "mode", "observe"],
            &["config", "enabled", "on"],
            &["config", "ask_gate", "shadow"],
            &["config", "summary_hour", "7"],
            &["config", "label", "ab"],
            &["config", "ntfy_topic", ""],
            // doğrulama hataları
            &["config", "mode", "zz"],
            &["config", "ask_gate", "x"],
            &["config", "summary_hour", "24"],
            &["config", "summary_hour", "x"],
            &["config", "nope"],
            &["config", "role", "x"],
            &["config", "history_warn_at"],
        ] {
            case(s, args, true);
        }
    }
}

#[test]
fn config_other_sid_and_delegated() {
    let s = S[2];
    // kimlikli okuma Rust'ta; makine anahtarı uyarısı Rust'ta
    case(s, &["-s", "iso", "config", "tour_minutes"], true);
    case(s, &["-s", "iso", "config", "tick_seconds", "5"], true);
    case(s, &["-s", "iso", "config", "brain_name"], true);
    // kimlikli yazım (iki seviyeli birleştirme) Rust'ta
    case(s, &["-s", "iso", "config", "tour_minutes", "9"], true);
    case(s, &["-s", "iso", "config", "label", "yeni"], true);
    case(s, &["-s", "iso", "config", "label", ""], true);
    case(s, &["-s", "iso", "config", "mode", "act"], true);
    case(s, &["-s", "iso", "config", "mode", "zz"], true);
    // argparse yorumları, Unicode: Python
    case(s, &["config", "tick_seconds", "-5"], false);
    case(s, &["config", "tick_seconds", "abc"], false);
    case(s, &["config", "label", "ş"], false);
    case(s, &["config", "summary_hour", "٣"], false);
}

#[test]
fn toggle_parity() {
    for s in S {
        for args in [&["on"][..], &["off"]] {
            case(s, args, true);
        }
        let known = s == S[2];
        case(s, &["-s", "iso", "on"], known);
        case(s, &["-s", "iso", "off"], known);
    }
    case(S[2], &["off", "--all"], false);
}
