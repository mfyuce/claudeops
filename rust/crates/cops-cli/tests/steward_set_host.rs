//! CLI-2 `steward [-s SID] set NAME ... --host H [--force] [--port N]`: Rust <-> Python PARİTE (stdout, çıkış kodu ve sahte panele
//! giden istek). Sahte panel yalnız bu testte 127.0.0.1:0'da açılır; gerçek panel/`web.token`a dokunulmaz.
mod common;
use common::fake::{http, Fake};
use common::{bin, py_cops, same, Sandbox};
use std::fs;
use std::path::Path;
use std::process::Output;

const TOKEN: &str = "sahte-token-654";

fn run(sb: &Sandbox, prog: &Path, args: &[String], py_off: bool) -> Output {
    let mut c = sb.cmd(prog);
    c.env("TZ", "Europe/Istanbul");
    if py_off {
        c.env("COPS_PY", "/yok/cops");
    }
    c.args(args);
    c.output().unwrap()
}

fn check(sb: &Sandbox, fake: &Fake, args: &[&str], native: bool) {
    let mut a: Vec<String> = vec!["steward".into()];
    a.extend(args.iter().map(|s| (*s).to_string()));
    a.extend(["--port".into(), fake.port.to_string()]);
    fake.take();
    let py = run(sb, &py_cops(), &a, false);
    let py_log = fake.take();
    let alone = run(sb, &bin(), &a, true);
    let alone_log = fake.take();
    if native {
        same(&py, &alone, &format!("{args:?}"));
        assert_eq!(py_log, alone_log, "istekler {args:?}");
    } else {
        assert_eq!(alone.status.code(), Some(125), "{args:?} devredilmeliydi");
    }
}

#[test]
fn host_parity() {
    let sb = Sandbox::new();
    fs::write(
        sb.state().join("settings.json"),
        r#"{"steward_ids":["iso"],"stewards":{"iso":{"label":"i"}}}"#,
    )
    .unwrap();
    fs::write(sb.state().join("web.token"), format!("{TOKEN}\n")).unwrap();
    let fake = Fake::new();
    fake.set(|_, _| {
        http(200, r#"{"ok": true, "project": {"name": "uz", "phase": "planned", "host": "node_b", "priority": 3, "updated_at": 1.5, "ş": "x"}, "warning": "dikkat"}"#.as_bytes())
    });
    for args in [
        &["set", "uz", "--host", "node_b"][..],
        &["set", "uz", "--host", "node_b", "--force"],
        &[
            "set",
            "uz",
            "--host",
            "local",
            "--goal",
            "amac",
            "--priority",
            "2",
            "--only-task",
            "on",
        ],
        &[
            "set",
            "uz",
            "--host",
            "",
            "--note",
            "n",
            "--cadence",
            "30",
            "--model",
            "m",
            "--effort",
            "e",
            "--kind",
            "book",
            "--phase",
            "idea",
        ],
        &["-s", "iso", "set", "uz", "--host", "node_b"],
    ] {
        check(&sb, &fake, args, true);
    }
    fake.set(|_, _| http(200, r#"{"ok": false, "error": "yok"}"#.as_bytes()));
    check(&sb, &fake, &["set", "uz", "--host", "node_b"], true);
    fake.set(|_, _| http(200, r#"{"ok": false}"#.as_bytes()));
    check(&sb, &fake, &["set", "uz", "--host", "node_b"], true);
    fake.set(|_, _| http(200, r#"{"ok": true}"#.as_bytes()));
    check(&sb, &fake, &["set", "uz", "--host", "node_b"], true);
    fake.set(|_, _| http(500, b"boom"));
    check(&sb, &fake, &["set", "uz", "--host", "node_b"], true);
    // ASCII dışı gövde Python'da (`ensure_ascii`)
    fake.set(|_, _| http(200, br#"{"ok": true, "project": {}}"#));
    check(
        &sb,
        &fake,
        &["set", "uz", "--host", "node_b", "--goal", "amaç"],
        false,
    );
    // token yok: Python'un hata metni
    let _ = fs::remove_file(sb.state().join("web.token"));
    check(&sb, &fake, &["set", "uz", "--host", "node_b"], true);
}
