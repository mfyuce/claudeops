//! `watch.py` tuş/girdi yardımcıları: Rust <-> Python (GERÇEK `KeyParser`, `wants_quit`, `drop_last_word`, `tail_fit`...) PARİTE.
use cops_cli::watch::keys::*;
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};

fn oracle(f: &str, cases: Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_keys_oracle.py")
            .to_str()
            .unwrap(),
    ])
    .env_clear()
    .env("PYTHONPATH", root.join("py"))
    .env("PYTHONHASHSEED", "0")
    .env("HOME", std::env::var("HOME").unwrap_or_default())
    .env("PATH", "/usr/bin:/bin")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    if let Ok(u) = std::env::var("PYTHONUSERBASE") {
        c.env("PYTHONUSERBASE", u);
    }
    let mut ch = c.spawn().unwrap();
    use std::io::Write;
    ch.stdin
        .take()
        .unwrap()
        .write_all(json!({"fn": f, "cases": cases}).to_string().as_bytes())
        .unwrap();
    let o = ch.wait_with_output().unwrap();
    assert!(
        o.status.success(),
        "oracle {f}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}

fn samples() -> Vec<String> {
    [
        "",
        "q",
        "Q",
        "abc",
        "\x1bOQ",
        "\x1b[1;2Q",
        "x",
        "X",
        "\x1b[Ax",
        "\x1bOPx",
        "\x1bq",
        "Qx",
        "\x1b",
        "\x1b\x1b",
        "\x1b[",
        "a\x1b[31mq",
        "\x1b\n",
        "İq",
        "日本語 q",
        "  hello  ",
        "hello world  ",
        "word",
        "  ",
        "a\u{a0}b",
        "x\u{1c}y z",
        "e\u{301}",
        "日本語のテキスト長い",
        "a b\tc\r\nd",
        "\x01a\x7fb\u{85}c\u{a0}d",
        "ab\u{200b}",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

#[test]
fn helpers_match_python() {
    let ss = samples();
    let one = |ss: &[String]| -> Vec<Value> { ss.iter().map(|s| json!([s])).collect() };
    for (name, f) in [
        (
            "wants_quit",
            (|s: &str| json!(wants_quit(s))) as fn(&str) -> Value,
        ),
        ("wants_dismiss", |s| json!(wants_dismiss(s))),
        ("one_line", |s| json!(one_line(s))),
        ("drop_last_char", |s| json!(drop_last_char(s))),
        ("drop_last_word", |s| json!(drop_last_word(s))),
    ] {
        let rs: Vec<Value> = ss.iter().map(|s| f(s)).collect();
        assert_eq!(
            Value::Array(rs),
            oracle(name, Value::Array(one(&ss))),
            "{name}"
        );
    }
    let (mut cs, mut rs) = (vec![], vec![]);
    for s in &ss {
        for w in [-1i64, 0, 1, 2, 3, 5, 8, 100] {
            cs.push(json!([s, w]));
            rs.push(json!(tail_fit(s, w)));
        }
    }
    assert_eq!(Value::Array(rs), oracle("tail_fit", Value::Array(cs)));
}

fn run_parser(feeds: &[(String, f64)]) -> Value {
    let mut p = KeyParser::new();
    Value::Array(
        feeds
            .iter()
            .map(|(c, now)| {
                Value::Array(
                    p.feed(c, *now)
                        .into_iter()
                        .map(|t| match t {
                            Tok::Key(k) => json!(["k", k]),
                            Tok::Paste(k) => json!(["p", k]),
                        })
                        .collect(),
                )
            })
            .collect(),
    )
}

#[test]
fn key_parser_matches_python() {
    let big = "z".repeat((1 << 20) + 5);
    let sc: Vec<Vec<(String, f64)>> = vec![
        vec![("abc".into(), 0.0)],
        vec![("\x1b[A\x1bOP\x1b[1;2Q\x1bx".into(), 0.0)],
        vec![("a\x1b".into(), 0.0), ("[B".into(), 0.1)],
        vec![("\x1b\x1b[A\x1b".into(), 0.0)],
        vec![("\x1b[200~merhaba\ndünya\x1b[201~q".into(), 0.0)],
        vec![
            ("\x1b[200~par".into(), 0.0),
            ("ça bir\x1b[201~x".into(), 1.0),
        ],
        vec![("\x1b[200~bitmez".into(), 0.0), ("q kalmaz".into(), 4.0)],
        vec![
            ("\x1b[200~yarım".into(), 0.0),
            ("hala".into(), 3.0),
            ("x\x1b[201~".into(), 3.1),
        ],
        vec![
            ("\x1b[200~\x1b[201~".into(), 0.0),
            ("\x1b[200~\x1b[A\x1b[201~k".into(), 0.0),
        ],
        vec![(format!("\x1b[200~{big}\x1b[201~z"), 0.0)],
        vec![("日本\x1b[200~😀\x1b[201~語".into(), 0.0)],
        vec![("\x1b[201~ç".into(), 0.0)],
    ];
    let rs: Vec<Value> = sc.iter().map(|f| run_parser(f)).collect();
    let cases: Vec<Value> = sc
        .iter()
        .map(|f| json!(f.iter().map(|(c, n)| json!([c, n])).collect::<Vec<_>>()))
        .collect();
    assert_eq!(Value::Array(rs), oracle("parser", Value::Array(cases)));
}
