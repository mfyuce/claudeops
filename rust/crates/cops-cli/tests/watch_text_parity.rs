//! `watch.py` saf metin yardımcıları: Rust <-> Python (GERÇEK işlevler) PARİTE. Ağ/süreç yok.
use cops_cli::watch::text::*;
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Command, Stdio};

fn oracle(f: &str, cases: Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut c = Command::new("python3");
    c.args([
        "-B",
        root.join("rust/crates/cops-cli/tests/py_watch_text_oracle.py")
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

fn strs() -> Vec<String> {
    let mut v: Vec<String> = [
        "",
        "a",
        "hello world",
        "  boşluklu  ",
        "\x1b[31mkırmızı\x1b[0m metin",
        "日本語のテキスト",
        "e\u{301}x\u{200b}y",
        "😀 emoji",
        "\x1b]0;başlık\x07sonra",
        "\x1b]0;st\x1b\\sonra",
        "\x1b(Bx\x1b=y",
        "tab\there",
        "uzun-uzun-uzun-kelime-sığmayan-bir-şey-var",
        "kes\x1bkes",
        "Ａｂｃ",
        "a\x7fb",
        "\x1b[",
        "ok\x1b[1;32m\x1b[Kyeşil",
        "line1\nline2\n",
        "x\u{85}y\u{a0}z",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    v.push("kelime ".repeat(30));
    v
}

#[test]
fn char_width_all_codepoints() {
    let py = oracle("char_width_all", json!([]));
    let rs: Vec<Value> = (0u32..0x110000)
        .filter(|o| !(0xD800..=0xDFFF).contains(o))
        .map(|o| json!(char_width(char::from_u32(o).unwrap())))
        .collect();
    assert_eq!(Value::Array(rs), py);
}

#[test]
fn text_helpers_match_python() {
    let ss = strs();
    let widths = [-1i64, 0, 1, 2, 5, 10, 40];
    let cmp = |f: &str, cases: Vec<Value>, rs: Vec<Value>| {
        assert_eq!(Value::Array(rs), oracle(f, Value::Array(cases)), "{f}")
    };

    let cases: Vec<Value> = ss.iter().map(|s| json!([s])).collect();
    cmp(
        "display_width",
        cases.clone(),
        ss.iter().map(|s| json!(display_width(s))).collect(),
    );
    cmp(
        "clean_text",
        cases.clone(),
        ss.iter().map(|s| json!(clean_text(s))).collect(),
    );

    let mut cs = vec![];
    let mut rs = vec![];
    for s in &ss {
        for w in widths {
            cs.push(json!([s, w]));
            rs.push(json!(truncate_ansi(s, w)));
        }
    }
    cmp("truncate_ansi", cs, rs);

    let (mut cs, mut rs) = (vec![], vec![]);
    for s in &ss {
        for lite in [false, true] {
            for (w, h) in [(5i64, 2i64), (40, 3), (10, 0), (10, 100)] {
                cs.push(json!([s, w, h, lite]));
                rs.push(json!(fit_lines(s, w, h, lite)));
            }
            cs.push(json!([s, lite]));
            rs.push(json!(frame_rows(s, lite)));
        }
    }
    // fit_lines/frame_rows farklı imza: ayrı çağır
    let (fc, fr): (Vec<_>, Vec<_>) = cs
        .into_iter()
        .zip(rs)
        .partition(|(c, _)| c.as_array().unwrap().len() == 4);
    cmp(
        "fit_lines",
        fc.iter().map(|x| x.0.clone()).collect(),
        fc.iter().map(|x| x.1.clone()).collect(),
    );
    cmp(
        "frame_rows",
        fr.iter().map(|x| x.0.clone()).collect(),
        fr.iter().map(|x| x.1.clone()).collect(),
    );

    let (mut cs, mut rs) = (vec![], vec![]);
    for s in &ss {
        for (w, m) in [(1i64, 3i64), (2, 3), (8, 2), (20, 2), (20, 10), (30, 0)] {
            cs.push(json!([s, w, m]));
            rs.push(json!(wrap_text(s, w, m)));
        }
    }
    cmp("wrap_text", cs, rs);

    let ages = [-5.0, 0.0, 59.9, 60.0, 3599.0, 3600.0, 90000.5];
    cmp(
        "fmt_age",
        ages.iter().map(|a| json!([a])).collect(),
        ages.iter().map(|a| json!(fmt_age(*a))).collect(),
    );

    let (mut cs, mut rs) = (vec![], vec![]);
    for n in [0i64, 1, 3] {
        let lines: Vec<String> = ss.iter().take(n as usize + 1).cloned().collect();
        for rows in [-1i64, 0, 2, 5] {
            cs.push(json!([lines, rows]));
            rs.push(json!(build_body(&lines, rows)));
        }
    }
    cmp("build_body", cs, rs);

    let (mut cs, mut rs) = (vec![], vec![]);
    for s in &ss {
        for (c, r) in [(0i64, 1i64), (10, 3), (60, 24)] {
            cs.push(json!([s, STYLE_LIVE, c, r]));
            rs.push(json!(build_status(s, STYLE_LIVE, c, r)));
        }
    }
    cmp("build_status", cs, rs);

    let specs = [
        "a",
        "host:ad",
        " host : ad ",
        ":x",
        "x:",
        "",
        "a b",
        "h:a\tb",
        "a:b:c",
        "it's",
        "q\"'x",
        "\u{85}x",
        "x\u{1f}",
        "yu:\x01",
        "ü:ş",
    ];
    let rs: Vec<Value> = specs
        .iter()
        .map(|s| match parse_target(s) {
            Ok((h, n)) => json!([h, n]),
            Err(e) => json!({"err": e}),
        })
        .collect();
    cmp(
        "parse_target",
        specs.iter().map(|s| json!([s])).collect(),
        rs,
    );

    let frames = vec![
        json!(null),
        json!([1]),
        json!({"ok": true, "text": "x"}),
        json!({"ok": true}),
        json!({"ok": 1, "text": 5}),
        json!({"ok": false, "error": "node_b unreachable: x"}),
        json!({"ok": false, "error": "RELAY: z"}),
        json!({"ok": false, "error": "hc: not running"}),
        json!({"ok": false, "code": "host_unreachable", "error": "e"}),
        json!({"ok": false, "code": "unknown_host", "error": "unreachable"}),
        json!({"ok": false, "code": "relay_connecting"}),
        json!({"ok": false, "code": "zzz", "error": "unreachable?"}),
        json!({"error": ""}),
        json!({"ok": 0, "error": "İstanbul"}),
    ];
    let rs: Vec<Value> = frames
        .iter()
        .map(|f| {
            let (a, b) = classify_frame(f);
            json!([a, b])
        })
        .collect();
    cmp(
        "classify_frame",
        frames.iter().map(|f| json!([f])).collect(),
        rs,
    );

    let (mut cs, mut rs) = (vec![], vec![]);
    let details = [
        "",
        "node_b unreachable: x",
        "relay: down",
        "keepalive ping timeout",
        "Sunucudan",
        "Connection refused",
        "Errno 111",
        "timed out",
        "unknown host: zz",
        "garip",
        "ConnectionClosed",
    ];
    for st in ["waiting", "reconnecting"] {
        for d in details {
            for sev in [false, true] {
                cs.push(json!([st, d, sev]));
                let (t, h) = describe_problem(st, d, sev);
                rs.push(json!([t, h]));
            }
        }
    }
    cmp("describe_problem", cs, rs);

    let (mut cs, mut rs) = (vec![], vec![]);
    for (t, d, h) in [
        (
            "Panelle bağlantı koptu",
            "Connection to server lost: no close frame received",
            "Otomatik yeniden denenir",
        ),
        (
            "日本語タイトル",
            "çok uzun bir hata metni "
                .repeat(8)
                .as_str()
                .to_owned()
                .leak(),
            "ipucu",
        ),
        ("T", "", "H"),
        (
            "Uzun başlık ".repeat(10).leak(),
            "x",
            "çok uzun ipucu ".repeat(6).leak(),
        ),
    ] {
        for (cols, rows) in [
            (20i64, 10i64),
            (30, 4),
            (50, 5),
            (50, 6),
            (50, 8),
            (120, 30),
            (64, 7),
        ] {
            cs.push(json!([t, d, h, STYLE_RECONNECTING, cols, rows]));
            rs.push(
                match popup_layout(t, d, h, STYLE_RECONNECTING, cols, rows) {
                    Some((a, b, r)) => json!([a, b, r]),
                    None => Value::Null,
                },
            );
        }
    }
    cmp("popup_layout", cs.clone(), rs.clone());
    // build_popup: Python tuple -> JSON liste; yalnız Rust'ın ürettiği düzenle
    let layouts: Vec<Value> = rs.iter().filter(|v| !v.is_null()).cloned().collect();
    let rb: Vec<Value> = layouts
        .iter()
        .map(|l| {
            json!(build_popup(&(
                l[0].as_i64().unwrap(),
                l[1].as_i64().unwrap(),
                l[2].as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_str().unwrap().to_string())
                    .collect()
            )))
        })
        .collect();
    cmp(
        "build_popup",
        layouts.iter().map(|l| json!([l])).collect(),
        rb,
    );

    let bc = vec![
        json!({"base": 1.0, "cap": 15.0, "rand": [0.0, 0.5, 1.0, 0.25, 0.9, 0.1, 0.3], "ops": ["n","n","n","n","n","n","n"]}),
        json!({"base": 1.0, "cap": 15.0, "rand": [0.5, 0.5, 0.5, 0.5], "ops": ["n","n","r","n"]}),
    ];
    let rs: Vec<Value> = bc
        .iter()
        .map(|c| {
            let rv: Vec<f64> = c["rand"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect();
            let i = std::cell::Cell::new(0usize);
            let rand = || {
                let v = rv[i.get()];
                i.set(i.get() + 1);
                v
            };
            let mut b = Backoff::new(
                c["base"].as_f64().unwrap(),
                c["cap"].as_f64().unwrap(),
                &rand,
            );
            Value::Array(
                c["ops"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|o| {
                        if o == "n" {
                            json!(format!("{:?}", b.next()))
                        } else {
                            b.reset();
                            Value::Null
                        }
                    })
                    .collect(),
            )
        })
        .collect();
    assert_eq!(Value::Array(rs), oracle("backoff", Value::Array(bc)));
}
