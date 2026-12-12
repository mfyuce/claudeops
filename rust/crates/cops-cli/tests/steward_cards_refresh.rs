//! CLI-2 `steward [-s SID] cards [NAME] --refresh [--port N]`: Rust <-> Python (oracle `py/cops`) PARİTE: stdout, stderr, çıkış kodu VE
//! sahte panele giden istek (yol, Authorization, gövde). Sahte panel YALNIZ bu testte 127.0.0.1:0'da açılır; gerçek `~/.claude`, canlı panel
//! (8765/28765) ve gerçek `web.token`a dokunulmaz (token testin geçici dosyası; sahte panelin portu `--port` ile verilir).
mod common;
use common::fake::{free_port, http, http_ct, Fake};
use common::{bin, py_cops, same, Sandbox};
use std::fs;
use std::path::Path;
use std::process::Output;

const TOKEN: &str = "sahte-token-987";

fn run(sb: &Sandbox, prog: &Path, args: &[String], py_off: bool) -> Output {
    let mut c = sb.cmd(prog);
    c.env("TZ", "Europe/Istanbul");
    if py_off {
        c.env("COPS_PY", "/yok/cops");
    }
    c.args(args);
    c.output().unwrap()
}

fn setup(sb: &Sandbox, token: Option<&str>) {
    fs::write(
        sb.state().join("settings.json"),
        r#"{"stewards":{"iso":{"label":"İzo","mode":"observe"}}}"#,
    )
    .unwrap();
    match token {
        Some(t) => fs::write(sb.state().join("web.token"), t).unwrap(),
        None => {
            let _ = fs::remove_file(sb.state().join("web.token"));
        }
    }
}

/// Python = oracle. Rust (Python'lu) aynı çıktı; `native` ise Python'suz Rust da aynı ve istekler eşit, değilse Python'suz devir (125).
fn check(sb: &Sandbox, fake: &Fake, args: &[&str], what: &str, native: bool) -> Output {
    let a: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    fake.take();
    let py = run(sb, &py_cops(), &a, false);
    let py_log = fake.take();
    let rs = run(sb, &bin(), &a, false);
    let rs_log = fake.take();
    same(&py, &rs, what);
    let alone = run(sb, &bin(), &a, true);
    let alone_log = fake.take();
    for o in [&py, &rs, &alone] {
        let t = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(!t.contains(TOKEN), "{what}: token çıktıda");
    }
    if native {
        same(&py, &alone, &format!("{what}: Python'suz"));
        assert_eq!(py_log, alone_log, "{what}: istekler (Python'suz)");
        assert_eq!(py_log, rs_log, "{what}: istekler");
    } else {
        assert_eq!(
            alone.status.code(),
            Some(125),
            "{what}: devir bekleniyordu\n{}",
            String::from_utf8_lossy(&alone.stdout)
        );
    }
    py
}

fn argv(prefix: &[&str], tail: &[&str], port: u16) -> Vec<String> {
    let mut v: Vec<String> = vec!["steward".into()];
    v.extend(prefix.iter().map(|s| (*s).to_string()));
    v.push("cards".into());
    v.extend(tail.iter().map(|s| (*s).to_string()));
    v.extend(["--port".into(), port.to_string()]);
    v
}

fn go(
    sb: &Sandbox,
    fake: &Fake,
    prefix: &[&str],
    tail: &[&str],
    what: &str,
    native: bool,
) -> String {
    let a = argv(prefix, tail, fake.port);
    let r: Vec<&str> = a.iter().map(String::as_str).collect();
    String::from_utf8_lossy(&check(sb, fake, &r, what, native).stdout).into_owned()
}

#[test]
fn success_forms_send_same_request() {
    let sb = Sandbox::new();
    setup(&sb, Some(&format!("{TOKEN}\n")));
    let fake = Fake::new();
    fake.set(|_, _| http(200, r#"{"ok": true, "queued": ["a", "b"], "n": 2, "t": 1.5, "u": "ş\"x", "e": [], "o": {}}"#.as_bytes()));
    for (prefix, tail) in [
        (&[][..], &["--refresh"][..]),
        (&[], &["kitap", "--refresh"]),
        (&["-s", "iso"], &["--refresh"]),
        (&["--steward=iso"], &["a-b_1", "--refresh"]),
        (&["-s", "default"], &["x", "--refresh"]),
    ] {
        let out = go(
            &sb,
            &fake,
            prefix,
            tail,
            &format!("{prefix:?} {tail:?}"),
            true,
        );
        assert!(out.contains("arka planda yenileniyor"), "{out}");
    }
    // seçenek sırası: --port önce
    let a = [
        "steward".to_string(),
        "cards".into(),
        "x".into(),
        "--port".into(),
        fake.port.to_string(),
        "--refresh".into(),
    ];
    let r: Vec<&str> = a.iter().map(String::as_str).collect();
    check(&sb, &fake, &r, "port önce", true);
    // istek gerçekten POST + Bearer + gövde (iso: steward alanı var, default: yok)
    fake.take();
    let a = argv(&["-s", "iso"], &["kitap", "--refresh"], fake.port);
    run(&sb, &bin(), &a, false);
    let log = fake.take();
    assert_eq!(log[0].0, "POST /api/steward/cards/refresh");
    assert_eq!(log[0].2, br#"{"name": "kitap", "steward": "iso"}"#);
    assert!(log[0]
        .1
        .iter()
        .any(|(k, v)| k == "authorization" && v == &format!("Bearer {TOKEN}")));
}

#[test]
fn ok_false_and_http_errors() {
    let sb = Sandbox::new();
    setup(&sb, Some(TOKEN));
    let fake = Fake::new();
    let long = "x".repeat(500);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "ok:false",
            http(200, r#"{"ok": false, "error": "kapalı"}"#.as_bytes()),
        ),
        ("ok yok", http(200, br#"{"queued": 1}"#)),
        ("ok:0", http(200, br#"{"ok": 0}"#)),
        ("ok:1", http(200, br#"{"ok": 1}"#)),
        ("401", http(401, br#"{"error": "unauthorized"}"#)),
        (
            "500 uzun",
            http_ct(500, "text/plain", format!("hata ş {long}").as_bytes()),
        ),
        ("404 boş", http_ct(404, "text/plain", b"")),
        ("403 html", http_ct(403, "text/html", b"<html>yasak</html>")),
        (
            "503 ikili",
            http_ct(503, "application/octet-stream", &[0xff, 0xfe, 0x41]),
        ),
    ];
    for (what, reply) in cases {
        let native = what != "503 ikili";
        fake.set(move |_, _| reply.clone());
        go(&sb, &fake, &[], &["--refresh"], what, native);
        go(
            &sb,
            &fake,
            &["-s", "iso"],
            &["abc", "--refresh"],
            what,
            native,
        );
    }
}

#[test]
fn non_json_and_odd_replies() {
    let sb = Sandbox::new();
    setup(&sb, Some(TOKEN));
    let fake = Fake::new();
    for (what, reply, native) in [
        (
            "html",
            http_ct(200, "text/html", b"<html>boom</html>"),
            true,
        ),
        ("boş", http_ct(200, "text/plain", b""), true),
        ("metin", http_ct(200, "text/plain", b"nope"), true),
        ("boşluk", http_ct(200, "text/plain", b"\n \n"), true),
        ("204", http_ct(204, "text/plain", b""), true),
        ("bozuk nesne", http(200, b"{bad"), false),
        ("fazla veri", http(200, br#"{"ok": true} x"#), false),
        ("dizi", http(200, b"[1, 2]"), false),
        ("dize", http(200, br#""ok""#), false),
        ("NaN", http(200, br#"{"ok": true, "x": NaN}"#), true),
        (
            "302",
            b"HTTP/1.1 302 Found\r\nLocation: /x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec(),
            false,
        ),
        ("utf8 değil", http(200, &[0xff, 0xfe]), false),
    ] {
        fake.set(move |_, _| reply.clone());
        go(&sb, &fake, &[], &["--refresh"], what, native);
    }
}

#[test]
fn panel_down_and_token_problems() {
    let sb = Sandbox::new();
    let fake = Fake::new();
    // panel yok (bağlantı reddi)
    setup(&sb, Some(TOKEN));
    let a = argv(&[], &["--refresh"], free_port());
    let r: Vec<&str> = a.iter().map(String::as_str).collect();
    let out = check(&sb, &fake, &r, "panel yok", true);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("cannot reach claudeops panel on 127.0.0.1:")
    );
    // token yok / boş / yalnız boşluk
    for (what, tok, native) in [
        ("yok", None, true),
        ("boş", Some(""), true),
        ("boşluk", Some(" \n\t\n"), true),
    ] {
        setup(&sb, tok);
        let out = go(&sb, &fake, &[], &["--refresh"], what, native);
        assert!(
            out.contains("cannot read") || out.contains("is empty"),
            "{out}"
        );
        assert!(fake.take().is_empty(), "{what}: token yokken ağa çıkılmaz");
    }
    // varsayılan port, token yok: bağlanmadan aynı hata
    setup(&sb, None);
    let a = ["steward", "cards", "--refresh"].map(String::from);
    let (py, rs) = (run(&sb, &py_cops(), &a, false), run(&sb, &bin(), &a, false));
    same(&py, &rs, "varsayılan port");
    assert_eq!(run(&sb, &bin(), &a, true).status.code(), Some(1));
    // token ikili (UTF-8 değil): Python çözemez, devir
    fs::write(sb.state().join("web.token"), [0xffu8, 0xfe]).unwrap();
    let a = argv(&[], &["--refresh"], fake.port);
    let r: Vec<&str> = a.iter().map(String::as_str).collect();
    let o = run(&sb, &bin(), &a, true);
    assert_eq!(o.status.code(), Some(125), "UTF-8 olmayan token devredilir");
    let _ = r;
}

#[test]
fn unknown_sid_odd_forms_and_env_go_to_python() {
    let sb = Sandbox::new();
    setup(&sb, Some(TOKEN));
    let fake = Fake::new();
    fake.set(|_, _| http(200, br#"{"ok": true}"#));
    let p = fake.port.to_string();
    for a in [
        vec!["steward", "-s", "nope", "cards", "--refresh", "--port", &p],
        vec!["steward", "cards", "A", "--refresh", "--port", &p],
        vec!["steward", "cards", "--refresh", "x", "--port", &p],
        vec!["steward", "cards", "--refresh", "--refresh", "--port", &p],
        vec!["steward", "cards", "--refresh", "--port", "0"],
        vec!["steward", "cards", "--refresh", "--port", "+80"],
        vec!["steward", "cards", "--refresh", "--port=80"],
        vec!["steward", "cards", "--refres", "--port", &p],
        vec!["steward", "cards", "a", "b", "--refresh", "--port", &p],
    ] {
        let a: Vec<String> = a.iter().map(|s| (*s).to_string()).collect();
        fake.take();
        let py = run(&sb, &py_cops(), &a, false);
        fake.take();
        let rs = run(&sb, &bin(), &a, false);
        same(&py, &rs, &format!("{a:?}"));
        fake.take();
        assert_eq!(run(&sb, &bin(), &a, true).status.code(), Some(125), "{a:?}");
        assert!(fake.take().is_empty(), "{a:?}: devirde Rust ağa çıkmaz");
    }
    // COPS_STEWARD dolu: Python karar verir
    let a = argv(&[], &["--refresh"], fake.port);
    let mut c = sb.cmd(&bin());
    c.env("COPS_STEWARD", "iso").args(&a);
    let o = c.output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    let mut c = sb.cmd(&bin());
    c.env("COPS_STEWARD", "iso")
        .env("COPS_PY", "/yok/cops")
        .args(&a);
    assert_eq!(c.output().unwrap().status.code(), Some(125));
    // http_proxy ortamı: Python proxy üzerinden gider, Rust devreder
    let mut c = sb.cmd(&bin());
    c.env("http_proxy", "http://127.0.0.1:9")
        .env("COPS_PY", "/yok/cops")
        .args(&a);
    assert_eq!(c.output().unwrap().status.code(), Some(125));
}
