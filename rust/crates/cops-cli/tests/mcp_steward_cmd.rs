//! `cops mcp-steward`: Rust <-> Python (oracle) PARİTE: stdin satırları -> stdout baytları, sahte panele giden istekler (yol,
//! Authorization, gövde), `brain_mcp.json` nabzı (anahtarlar; zaman damgası değer olarak karşılaştırılmaz), çıkış kodu.
//! Sahte panel yalnız 127.0.0.1:0; gerçek panel/token/durum dizinine dokunulmaz (Sandbox). Protokol/araç ayrıntısı
//! `cops-steward-engine` `mcpsteward_parity` testindedir; burada yalnız komut bağı (argüman, token, panel, nabız).
mod common;
use common::fake::{free_port, http, Fake};
use common::{bin, py_cops, Sandbox};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Output, Stdio};

const TOKEN: &str = "sahte-mcp-token-77";

fn run(
    sb: &Sandbox,
    prog: &Path,
    args: &[String],
    stdin: &str,
    py_off: bool,
    name: Option<&str>,
) -> Output {
    let mut c = sb.cmd(prog);
    if py_off {
        c.env("COPS_PY", "/yok/cops");
    }
    if let Some(n) = name {
        c.env("COPS_NAME", n);
    }
    let mut child = c
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut si = child.stdin.take().unwrap();
    si.write_all(stdin.as_bytes()).unwrap();
    drop(si);
    child.wait_with_output().unwrap()
}

fn setup(sb: &Sandbox) {
    fs::write(sb.state().join("web.token"), format!("{TOKEN}\n")).unwrap();
}

/// `brain_mcp.json` anahtarları (zaman damgaları çalıştırmaya göre değişir) ve dosyanın silinmesi.
fn pulse(sb: &Sandbox, sid: &str) -> Option<Vec<(String, bool)>> {
    let base = sb.state().join("steward");
    let p = if sid == "default" {
        base.join("brain_mcp.json")
    } else {
        base.join("stewards").join(sid).join("brain_mcp.json")
    };
    let t = fs::read_to_string(&p).ok()?;
    let _ = fs::remove_file(&p);
    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
    let mut out: Vec<(String, bool)> = v
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, x)| (k.clone(), x.as_f64().is_some_and(|f| f > 1.0e9)))
        .collect();
    out.sort();
    Some(out)
}

fn lines(v: &[&str]) -> String {
    let mut s = v.join("\n");
    s.push('\n');
    s
}

fn norm_err(e: &[u8]) -> String {
    String::from_utf8_lossy(e)
        .lines()
        .map(|l| {
            // ayrıştırıcı hata metni Python/serde arasında farklı (bilinçli sapma, mcpsteward.rs belgesi)
            if l.starts_with("bad JSON-RPC line, skipped") {
                return "bad JSON-RPC line, skipped".to_string();
            }
            if let Some(i) = l.find("(pid=") {
                let j = l[i..].find(')').map_or(l.len(), |k| i + k);
                format!("{}(pid=N{}", &l[..i], &l[j..])
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn check(
    sb: &Sandbox,
    fake: &Fake,
    extra: &[&str],
    sid: &str,
    stdin: &str,
    name: Option<&str>,
    what: &str,
) -> String {
    let mut a: Vec<String> = vec!["mcp-steward".into(), "--port".into(), fake.port.to_string()];
    a.extend(extra.iter().map(|s| (*s).to_string()));
    fake.take();
    let py = run(sb, &py_cops(), &a, stdin, false, name);
    let (py_log, py_pulse) = (fake.take(), pulse(sb, sid));
    let rs = run(sb, &bin(), &a, stdin, false, name);
    let (rs_log, rs_pulse) = (fake.take(), pulse(sb, sid));
    let alone = run(sb, &bin(), &a, stdin, true, name);
    let (alone_log, alone_pulse) = (fake.take(), pulse(sb, sid));
    for (tag, o, l, p) in [
        ("Rust", &rs, &rs_log, &rs_pulse),
        ("Python'suz", &alone, &alone_log, &alone_pulse),
    ] {
        assert_eq!(
            py.status.code(),
            o.status.code(),
            "{what}: {tag} çıkış kodu"
        );
        assert_eq!(
            String::from_utf8_lossy(&py.stdout),
            String::from_utf8_lossy(&o.stdout),
            "{what}: {tag} stdout"
        );
        assert_eq!(
            norm_err(&py.stderr),
            norm_err(&o.stderr),
            "{what}: {tag} stderr"
        );
        assert_eq!(&py_log, l, "{what}: {tag} panel istekleri");
        assert_eq!(&py_pulse, p, "{what}: {tag} nabız");
    }
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&py.stdout),
        String::from_utf8_lossy(&py.stderr)
    );
    assert!(!all.contains(TOKEN));
    String::from_utf8_lossy(&py.stdout).into_owned()
}

const SESSION: [&str; 9] = [
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
    r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#,
    r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"steward_overview","arguments":{}}}"#,
    r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"steward_ask_user","arguments":{"project":"p","question":"Devam mı? ş","options":["evet","hayır"]}}}"#,
    r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"steward_log","arguments":{"n":5}}}"#,
    "not json",
    r#"{"jsonrpc":"2.0","id":7,"method":"nope"}"#,
];

fn fake_ok() -> Fake {
    let f = Fake::new();
    f.set(|req, _| {
        if req.starts_with("GET") {
            http(200, br#"{"ok": true, "mode": "observe", "n": 3}"#)
        } else {
            http(200, br#"{"ok": true, "id": "q9", "notified": true}"#)
        }
    });
    f
}

#[test]
fn session_default_and_named() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = fake_ok();
    let inp = lines(&SESSION);
    let out = check(&sb, &f, &[], "default", &inp, None, "default");
    assert!(out.contains("cops-steward") && out.contains("q9"), "{out}");
    check(&sb, &f, &["--steward", "iso"], "iso", &inp, None, "iso");
    check(&sb, &f, &[], "default", &inp, Some("ajan1"), "COPS_NAME");
}

#[test]
fn panel_errors_become_tool_results() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = Fake::new();
    f.set(|_, _| http(500, b"patladi \xc5\x9f"));
    let inp = lines(&SESSION[..5]);
    let out = check(&sb, &f, &[], "default", &inp, None, "HTTP 500");
    assert!(out.contains("HTTP 500 from claudeops panel"), "{out}");
    // dinleyicisi olmayan port: istek gitmez, Python'la aynı metin
    let dead = free_port().to_string();
    let a: Vec<String> = vec!["mcp-steward".into(), "--port".into(), dead];
    let inp = lines(&SESSION[..5]);
    let py = run(&sb, &py_cops(), &a, &inp, false, None);
    let rs = run(&sb, &bin(), &a, &inp, false, None);
    let _ = (pulse(&sb, "default"), pulse(&sb, "default"));
    assert_eq!(
        String::from_utf8_lossy(&py.stdout),
        String::from_utf8_lossy(&rs.stdout)
    );
    assert!(String::from_utf8_lossy(&rs.stdout).contains("cannot reach claudeops panel"));
}

#[test]
fn missing_token_matches_python() {
    let sb = Sandbox::new();
    let f = fake_ok();
    let inp = lines(&SESSION[..5]);
    let out = check(&sb, &f, &[], "default", &inp, None, "token yok");
    assert!(out.contains("web.token"), "{out}");
}

#[test]
fn unusual_args_delegate_to_python() {
    let sb = Sandbox::new();
    setup(&sb);
    for args in [
        &["--port=9"][..],
        &["--steward", "Bad"],
        &["--port", "x"],
        &["--poort", "1"],
    ] {
        let a: Vec<String> = std::iter::once("mcp-steward".to_string())
            .chain(args.iter().map(|s| (*s).to_string()))
            .collect();
        let py = run(&sb, &py_cops(), &a, "", false, None);
        let rs = run(&sb, &bin(), &a, "", false, None);
        assert_eq!(py.status.code(), rs.status.code(), "{args:?}");
        assert_eq!(norm_err(&py.stderr), norm_err(&rs.stderr), "{args:?}");
        assert_eq!(py.stdout, rs.stdout, "{args:?}");
    }
}
