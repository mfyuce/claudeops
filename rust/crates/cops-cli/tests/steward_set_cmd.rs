//! CLI-2 `steward [-s SID] set NAME ...` yerel kol: Rust <-> Python PARİTE (stdout, çıkış kodu, `projects.json` ve
//! `project_set` günlük satırı; zaman damgaları maskelenir). Geçici CLAUDEOPS_DIR.
mod common;
use common::{bin, py_cops, same, Sandbox};
use std::fs;

const ROSTER: &str = "reg\t/tmp\tsonnet\tclaude\nyenir\t/tmp\tsonnet\tclaude\nonlyiso\t/tmp\tsonnet\tclaude\nvaraka\t/tmp\tsonnet\tclaude\ndegnekci_x\t/tmp\tsonnet\tclaude\nuzak\t/tmp\tsonnet\tclaude\n";
const SETTINGS: &str = r#"{"steward_ids":["iso"],"stewards":{"iso":{"label":"i"}}}"#;
const PROJECTS: &str = r#"{
  "reg": {"name": "reg", "phase": "planned", "kind": "software", "goal": "g", "priority": 3, "cadence_minutes": 240,
          "notes": "eski", "model": "", "effort": "", "last_visit": 0.0, "last_directive": "", "visits": 2,
          "created_at": 1.0, "updated_at": 2.0, "host": "", "review_where": "", "local_path": "", "only_task": false, "ekstra": 1},
  "paus": {"name": "paus", "phase": "paused", "created_at": 1.0, "updated_at": 2.0},
  "uzak": {"name": "uzak", "phase": "planned", "host": "node_b", "created_at": 1.0, "updated_at": 2.0}
}"#;

fn seed(sb: &Sandbox, state: Option<&str>) {
    let d = sb.state();
    let _ = fs::remove_dir_all(d.join("steward"));
    fs::create_dir_all(d.join("steward/stewards/iso")).unwrap();
    fs::write(d.join("settings.json"), SETTINGS).unwrap();
    fs::write(d.join("roster.tsv"), ROSTER).unwrap();
    fs::write(d.join("steward/projects.json"), PROJECTS).unwrap();
    fs::write(
        d.join("steward/services.json"),
        r#"{"varaka":{"match":"exact"},"gw":{}}"#,
    )
    .unwrap();
    fs::write(
        d.join("steward/stewards/iso/projects.json"),
        r#"{"onlyiso":{"name":"onlyiso"}}"#,
    )
    .unwrap();
    if let Some(s) = state {
        fs::write(d.join("steward/state.json"), s).unwrap();
    }
}

/// `updated_at`/`created_at` maskeli (1.0/2.0 sabit tohum değerleri korunur; biçim/anahtar sırası korunur).
fn mask(s: &str) -> String {
    let mut out = s.to_string();
    for key in ["\"updated_at\": ", "\"created_at\": "] {
        let mut res = String::new();
        let mut rest = out.as_str();
        while let Some(i) = rest.find(key) {
            let (a, b) = rest.split_at(i + key.len());
            res.push_str(a);
            let end = b.find([',', '}', '\n']).unwrap_or(b.len());
            let v: f64 = b[..end].trim().parse().unwrap_or(0.0);
            res.push_str(if v == 1.0 || v == 2.0 || v == 0.0 {
                b[..end].trim()
            } else {
                "#"
            });
            rest = &b[end..];
        }
        res.push_str(rest);
        out = res;
    }
    out
}

fn files(sb: &Sandbox) -> (String, String, String) {
    let d = sb.state().join("steward");
    let rd = |p: std::path::PathBuf| fs::read_to_string(p).unwrap_or_default();
    let log = rd(d.join("log.jsonl"))
        .lines()
        .map(|l| {
            l.find("\"event\"")
                .map_or(l.to_string(), |i| l[i..].to_string())
        })
        .collect::<Vec<_>>()
        .join("\n");
    (
        mask(&rd(d.join("projects.json")))
            + &rd(d.join("state.json"))
            + &rd(d.join("stewards/iso/state.json")),
        log,
        mask(&rd(d.join("stewards/iso/projects.json"))),
    )
}

fn case(state: Option<&str>, args: &[&str], expect_rust: bool) {
    let sb = Sandbox::new();
    let mut a = vec!["steward"];
    a.extend_from_slice(args);
    seed(&sb, state);
    let py = sb.run(&py_cops(), &a);
    let py_files = files(&sb);
    seed(&sb, state);
    let before = files(&sb);
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(&a);
    let rs = c.output().unwrap();
    if expect_rust {
        let (po, ro) = (
            mask(&String::from_utf8_lossy(&py.stdout)),
            mask(&String::from_utf8_lossy(&rs.stdout)),
        );
        assert_eq!(po, ro, "stdout {args:?}");
        assert_eq!(py.status.code(), rs.status.code(), "çıkış {args:?}");
        assert_eq!(py_files, files(&sb), "dosyalar {args:?}");
    } else {
        assert_eq!(rs.status.code(), Some(125), "{args:?} devredilmeliydi");
        assert_eq!(before, files(&sb), "devir yazmamalı {args:?}");
        let _ = same;
    }
}

#[test]
fn set_parity() {
    for args in [
        &["set", "reg", "--goal", "yeni amaç"][..],
        &["set", "reg", "--phase", "paused", "--kind", "book"],
        &["set", "reg", "--priority", "9", "--cadence", "0"],
        &["set", "reg", "--priority", "0", "--cadence", "15"],
        &["set", "reg", "--note", "satır1\nşş 'x' \"y\" \\"],
        &[
            "set",
            "reg",
            "--model",
            "opus",
            "--effort",
            "high",
            "--only-task",
            "on",
        ],
        &["set", "reg", "--only-task", "off"],
        &["set", "reg"],
        &["set", "reg", "--goal", ""],
        &["set", "uzak", "--goal", "u"],
        &["set", "paus", "--note", "n"],
        &["set", "paus", "--phase", "idea"],
        &["-s", "iso", "set", "onlyiso", "--goal", "i"],
        // --append-note
        &["set", "reg", "--append-note", "ek satır"],
        &["set", "reg", "--append-note", "  ek  "],
        &["set", "reg", "--append-note", ""],
        &["set", "yeniap", "--append-note", "ilk"],
        &["set", "reg", "--append-note", "x", "--note", "y"],
        &["set", "reg", "--append-note", "x", "--host", "node_b"],
        &["set", "reg", "--force", "--port", "9"],
        // yeni proje
        &["set", "yeni", "--goal", "x"],
        &["set", "yeni"],
        &[
            "set",
            "yeni",
            "--phase",
            "idea",
            "--kind",
            "article",
            "--priority",
            "5",
            "--note",
            "n",
        ],
        &["set", "reg2", "--only-task", "on"],
        &["-s", "iso", "set", "yeniiso", "--goal", "i"],
        &["set", "varakax", "--goal", "x"], // exact servis: önek serbest
    ] {
        case(None, args, true);
    }
    case(
        Some(r#"{"no_work_paused":{"other":1}}"#),
        &["set", "reg", "--phase", "done"],
        true,
    );
}

#[test]
fn set_delegated() {
    // yeni proje, başka kimlikteki ad, devredilen seçenekler, argparse yorumları, kayıt temizliği gerektiren faz
    case(None, &["set", "de", "--goal", "x"], false);
    case(None, &["set", "gwx", "--goal", "x"], false);
    case(None, &["set", "deg", "--goal", "x"], false);
    case(None, &["set", "degnekci_x", "--goal", "x"], false);
    case(None, &["set", "degnekci", "--goal", "x"], false);
    case(None, &["set", "varaka", "--goal", "x"], false);
    case(None, &["set", "gw", "--goal", "x"], false);
    case(None, &["set", "gw2", "--goal", "x"], false);
    case(None, &["-s", "iso", "set", "reg", "--goal", "x"], false);
    case(
        None,
        &["-s", "iso", "set", "degnekci_iso", "--goal", "x"],
        false,
    );
    case(None, &["set", "onlyiso", "--goal", "x"], false);
    case(None, &["set", "reg", "--port", "0"], false);
    case(None, &["set", "reg", "--port", "x"], false);
    case(None, &["set", "reg", "--force", "--force"], false);
    case(None, &["set", "reg", "--goal", "-x"], false);
    case(None, &["set", "reg", "--phase", "bogus"], false);
    case(None, &["set", "reg", "--priority", "abc"], false);
    case(None, &["set", "reg", "--pri", "2"], false);
    case(None, &["set", "reg", "--goal", "a", "--goal", "b"], false);
    case(None, &["set", "paus", "--phase", "planned"], false);
    case(
        Some(r#"{"no_work_paused":{"reg":1}}"#),
        &["set", "reg", "--phase", "done"],
        false,
    );
}

#[test]
fn drop_parity() {
    for args in [
        &["drop", "reg"][..],
        &["drop", "uzak"],
        &["drop", "yok"],
        &["-s", "iso", "drop", "onlyiso"],
        &["-s", "iso", "drop", "reg"],
    ] {
        case(None, args, true);
    }
    case(None, &["drop", "-x"], false);
    case(None, &["drop", "Bad Name"], false);
}

#[test]
fn import_parity() {
    for args in [
        &["import"][..],
        &["import", "--phase", "idea", "--cadence", "30"],
        &["import", "--cadence", "0"],
        &["-s", "iso", "import"],
    ] {
        case(None, args, true);
    }
    case(None, &["import", "--phase", "bogus"], false);
    case(None, &["import", "--cadence", "-5"], false);
    case(None, &["import", "--cadence", "x"], false);
    case(
        None,
        &["import", "--phase", "done", "--phase", "idea"],
        false,
    );
    case(None, &["import", "--ph", "idea"], false);
    case(
        Some(r#"{"no_work_paused":{"yenir":1}}"#),
        &["import"],
        false,
    );
}

const OWNED_STATE: &str = r#"{"owned_seeded": true, "owned": {"reg": "reg_sess", "zz": "", "aa": "ş_oturum"}, "manual_adopted": {"reg": {"session": "reg_sess", "at": 1.5}, "aa": {"session": "baska"}}, "manual_block": {"reg": ["x", "reg_sess"]}, "other": [1, 2]}"#;

#[test]
fn owned_parity() {
    for st in [None, Some(OWNED_STATE), Some(r#"{"owned": {}}"#)] {
        for args in [
            &["owned"][..],
            &["owned", "show"],
            &["owned", "set", "reg", "yeni_oturum"],
            &["owned", "set", "reg", "reg_sess"],
            &["owned", "set", "yenip", "s1"],
            &["owned", "clear", "reg"],
            &["owned", "clear", "aa"],
            &["owned", "clear", "zz"],
            &["owned", "clear", "yok"],
            &["-s", "iso", "owned", "set", "onlyiso", "o1"],
            &["-s", "iso", "owned"],
        ] {
            case(st, args, true);
        }
    }
}

#[test]
fn owned_delegated() {
    case(Some(OWNED_STATE), &["owned", "set", "reg"], false);
    case(Some(OWNED_STATE), &["owned", "clear"], false);
    case(Some(OWNED_STATE), &["owned", "set", "reg", "-x"], false);
    case(Some(OWNED_STATE), &["owned", "bogus"], false);
    case(Some(r#"{"owned": 5}"#), &["owned"], false);
    case(Some(r#"{"owned": {"reg": 3}}"#), &["owned"], false);
    case(
        Some(r#"{"owned": {"reg": "a"}, "manual_adopted": 7}"#),
        &["owned", "clear", "reg"],
        true,
    );
}

/// `i<tarih>_<saat>_<hex4>` kimliği maskelenir (zamana/rastgeleliğe bağlı).
fn mask_ids(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("\"i2") {
        let (a, b) = rest.split_at(i + 1);
        out.push_str(a);
        let end = b.find('"').unwrap_or(b.len());
        out.push_str("ID");
        rest = &b[end..];
    }
    out.push_str(rest);
    out
}

#[test]
fn idea_parity() {
    for args in [
        &["idea", "bir fikir ş"][..],
        &["idea", "  boşluklu  "],
        &["-s", "iso", "idea", "kimlikli"],
    ] {
        let sb = Sandbox::new();
        let mut a = vec!["steward"];
        a.extend_from_slice(args);
        let run_one = |prog: &std::path::Path, off: bool| {
            seed(&sb, None);
            let mut c = sb.cmd(prog);
            if off {
                c.env("COPS_PY", "/yok/cops");
            }
            let o = c.args(&a).output().unwrap();
            let d = sb.state().join("steward");
            let rd =
                |p: std::path::PathBuf| mask_ids(&mask(&fs::read_to_string(p).unwrap_or_default()));
            let log = rd(d.join("log.jsonl"));
            let log = log
                .lines()
                .map(|l| l[l.find("\"event\"").unwrap_or(0)..].to_string())
                .collect::<Vec<_>>()
                .join("\n");
            (
                String::from_utf8_lossy(&o.stdout)
                    .split_once(' ')
                    .map(|(a, b)| format!("{a} {}", b.len()))
                    .unwrap_or_default(),
                o.status.code(),
                rd(d.join("ideas.json")),
                rd(d.join("stewards/iso/ideas.json")),
                log,
            )
        };
        let py = run_one(&py_cops(), false);
        let rs = run_one(&bin(), true);
        assert_eq!(py, rs, "{args:?}");
    }
    case(None, &["idea", ""], false);
    case(None, &["idea", "   "], false);
    case(None, &["idea", "-x"], false);
}
