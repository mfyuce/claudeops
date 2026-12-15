//! `steward [-s SID] up [--dry-run] [--no-brain] [--port N]`: Rust <-> Python (oracle) PARİTE: stdout, çıkış kodu, `models.tsv` BAYTI,
//! `settings.json` (enabled) ve sahte panele giden `brain start` isteği. İki ayrı yalıtık durum dizini (Python / Rust), aynı kurulum.
mod common;
use common::fake::{http, Fake};
use common::{bin, py_cops, Sandbox};
use std::fs;

const TOKEN: &str = "sahte-token-up";

fn setup(sb: &Sandbox, models: Option<&str>) {
    let st = sb.state();
    fs::write(
        st.join("settings.json"),
        r#"{"stewards":{"iso":{"label":"İzo","mode":"observe"}}}"#,
    )
    .unwrap();
    fs::write(st.join("web.token"), format!("{TOKEN}\n")).unwrap();
    let projs = r#"{"a": {"phase": "active"}, "b": {"phase": "paused"}, "e": {}, "zz": {"phase": "done"}, "bad name": {}}"#;
    fs::create_dir_all(st.join("steward/stewards/iso")).unwrap();
    fs::write(st.join("steward/projects.json"), projs).unwrap();
    fs::write(st.join("steward/stewards/iso/projects.json"), projs).unwrap();
    if let Some(m) = models {
        fs::write(st.join("models.tsv"), m).unwrap();
    }
}

type Obs = (Option<i32>, String, Option<Vec<u8>>, String);

fn observe(sb: &Sandbox, o: &std::process::Output) -> Obs {
    let settings = fs::read_to_string(sb.state().join("settings.json")).unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        fs::read(sb.state().join("models.tsv")).ok(),
        settings,
    )
}

fn go(models: Option<&str>, args: &[&str], reply: &'static str) -> (Obs, Obs, usize, usize) {
    let fake = Fake::new();
    fake.set(move |_, _| http(200, reply.as_bytes()));
    let port = fake.port.to_string();
    let mut a: Vec<String> = vec!["steward".into()];
    a.extend(args.iter().map(|s| (*s).to_string()));
    a.extend(["--port".into(), port]);
    let (pys, rss) = (Sandbox::new(), Sandbox::new());
    setup(&pys, models);
    setup(&rss, models);
    let py = pys.run(&py_cops(), &a);
    let py_log = fake.take();
    let mut c = rss.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(&a);
    let rs = c.output().unwrap();
    let rs_log = fake.take();
    assert_eq!(py_log, rs_log, "{args:?}: panele giden istek");
    assert_eq!(
        rs.status.code(),
        py.status.code(),
        "{args:?} {}",
        String::from_utf8_lossy(&rs.stderr)
    );
    (
        observe(&pys, &py),
        observe(&rss, &rs),
        py_log.len(),
        rs_log.len(),
    )
}

const MODELS_A: &str = "a\tm1\n#b\tm2\t# CLOSED\nc\tm3\n#d\tm4\n#  e\tx y\t# CLOSED  \n#zz\tq\n";

#[test]
fn up_parity() {
    let cases: &[(Option<&str>, &[&str])] = &[
        (Some(MODELS_A), &["up", "--no-brain"]),
        (Some(MODELS_A), &["up", "--dry-run"]),
        (Some(MODELS_A), &["up"]),
        (Some(MODELS_A), &["-s", "iso", "up", "--no-brain"]),
        (Some(MODELS_A), &["up", "--no-brain", "--dry-run"]),
        // aktif satır CLOSED'dan önce: Python yine de geri açar
        (Some("b\tm\n#b\tm2\t# CLOSED\n"), &["up", "--no-brain"]),
        // iki CLOSED: yalnız ilki
        (
            Some("#b\ta\t# CLOSED\n#b\tb\t# CLOSED\n"),
            &["up", "--no-brain"],
        ),
        // CRLF, eksik son satır sonu, boş satırlar
        (Some("#b\tm\t# CLOSED\r\n\r\nx\ty"), &["up", "--no-brain"]),
        (Some("#a m\t# CLOSED\n#e\t# CLOSED"), &["up", "--no-brain"]),
        (Some(""), &["up", "--no-brain"]),
        (None, &["up", "--no-brain"]),
        (None, &["up"]),
    ];
    for (models, args) in cases {
        for reply in [
            r#"{"ok": true, "started": "degnekci ş"}"#,
            r#"{"ok": false, "error": "yok"}"#,
        ] {
            let (py, rs, pn, rn) = go(*models, args, reply);
            assert_eq!(py, rs, "{models:?} {args:?} {reply}");
            assert_eq!(pn, rn);
        }
    }
    // gerçekten geri açıldı (boş parite olmasın)
    let (py, _, _, _) = go(Some(MODELS_A), &["up", "--no-brain"], r#"{"ok": true}"#);
    assert!(py.1.contains("  models.tsv: b geri açıldı\n"), "{}", py.1);
    assert!(py.1.contains("  models.tsv: e geri açıldı\n"), "{}", py.1);
    assert_eq!(
        String::from_utf8(py.2.unwrap()).unwrap(),
        "a\tm1\nb\tm2\nc\tm3\n#d\tm4\n  e\tx y\n#zz\tq\n"
    );
    // beyin isteği yalnız `--no-brain`/`--dry-run` DIŞINDA gider
    let (_, _, n, _) = go(Some(MODELS_A), &["up"], r#"{"ok": true}"#);
    assert_eq!(n, 1);
    let (_, _, n, _) = go(Some(MODELS_A), &["up", "--no-brain"], r#"{"ok": true}"#);
    assert_eq!(n, 0);
}

#[test]
fn up_delegated() {
    // Python splitlines ek ayracı: yazımdan ÖNCE devir (Python'suz 125) ve hiçbir şey yazılmaz
    for (models, args) in [
        (
            Some("#b\tm\t# CLOSED\x0c\nx\ty\n"),
            &["up", "--no-brain"][..],
        ),
        (Some("a\n"), &["up", "--dry-run", "--dry-run"]),
        (Some("a\n"), &["up", "--port=1"]),
        (Some("a\n"), &["up", "--no-brai"]),
        (Some("a\n"), &["up", "x"]),
    ] {
        let sb = Sandbox::new();
        setup(&sb, models);
        let before = fs::read_to_string(sb.state().join("settings.json")).unwrap();
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").arg("steward").args(args);
        assert_eq!(c.output().unwrap().status.code(), Some(125), "{args:?}");
        assert_eq!(
            before,
            fs::read_to_string(sb.state().join("settings.json")).unwrap(),
            "{args:?}: on yazılmamalıydı"
        );
    }
}
