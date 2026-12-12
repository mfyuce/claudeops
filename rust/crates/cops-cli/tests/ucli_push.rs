//! CLI-2 `ucli-push HOST --session S ...`: Rust <-> Python (oracle `py/cops`) PARİTE: stdout, stderr, çıkış kodu VE sahte panele giden
//! istekler (yöntem+yol+sorgu, Authorization/Content-Type/Content-Length/Host, gövde). Sahte panel YALNIZ bu testte 127.0.0.1:0'da açılır;
//! gerçek `~/.claude`, canlı panel ve gerçek `web.token`a dokunulmaz (token testin geçici dosyası). Yüklenen "ikili" küçük sahte dosyadır.
mod common;
use common::fake::{free_port, http, http_ct, Fake};
use common::{bin, py_cops, same, Sandbox};
use std::fs;
use std::path::Path;
use std::process::Output;

const TOKEN: &str = "sahte-token-555";
const PAYLOAD: &[u8] = b"\x7fELF sahte ucli ikilisi \x00\x01\xff\n";

fn run(sb: &Sandbox, prog: &Path, args: &[String], env: &[(&str, &str)], py_off: bool) -> Output {
    let mut c = sb.cmd(prog);
    c.env("TZ", "Europe/Istanbul");
    if py_off {
        c.env("COPS_PY", "/yok/cops");
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c.args(args);
    c.output().unwrap()
}

fn setup(sb: &Sandbox, token: Option<&str>) -> String {
    match token {
        Some(t) => fs::write(sb.state().join("web.token"), t).unwrap(),
        None => {
            let _ = fs::remove_file(sb.state().join("web.token"));
        }
    }
    let p = sb.t.path().join("fakebin-ucli");
    fs::write(&p, PAYLOAD).unwrap();
    p.to_string_lossy().into_owned()
}

fn check(
    sb: &Sandbox,
    fake: &Fake,
    args: &[&str],
    env: &[(&str, &str)],
    what: &str,
    native: bool,
) -> Output {
    let a: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    fake.take();
    let py = run(sb, &py_cops(), &a, env, false);
    let py_log = fake.take();
    let rs = run(sb, &bin(), &a, env, false);
    let rs_log = fake.take();
    same(&py, &rs, what);
    let alone = run(sb, &bin(), &a, env, true);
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

/// Yüklenen gövdeyi sha256'sından bağımsız olarak geri veren, `path` döndüren iyi huylu panel.
fn good_panel(fake: &Fake) {
    fake.set(|req, body| {
        if req.starts_with("POST /api/files/upload") {
            let _ = body;
            http(200, br#"{"ok": true, "path": "/home/u/ucli.new"}"#)
        } else if req.starts_with("GET /api/files/download") {
            http_ct(200, "application/octet-stream", PAYLOAD)
        } else {
            http(404, b"{}")
        }
    });
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn dry_run_plans_without_network() {
    let sb = Sandbox::new();
    let fake = Fake::new();
    let b = setup(&sb, None);
    for args in [
        vec![
            "ucli-push",
            "ulak_31",
            "--session",
            "s1",
            "--binary",
            &b,
            "--dry-run",
        ],
        vec![
            "ucli-push",
            "--session",
            "s ş",
            "ulak_31",
            "--dir",
            "/a b/ç",
            "--filename",
            "x.new",
            "--binary",
            &b,
            "--dry-run",
            "--port",
            "1234",
        ],
    ] {
        let o = check(&sb, &fake, &args, &[], &format!("{args:?}"), true);
        assert!(out(&o).contains("\"dry\": true"), "{}", out(&o));
        assert!(fake.take().is_empty());
    }
    // UCLI_BIN ile çözüm
    let o = check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--dry-run"],
        &[("UCLI_BIN", &b)],
        "UCLI_BIN",
        true,
    );
    assert!(out(&o).contains(&b), "{}", out(&o));
    // ayarda provider_bin.ucli (UCLI_BIN'den önce)
    fs::write(
        sb.state().join("settings.json"),
        format!(r#"{{"provider_bin": {{"ucli": "  {b}  "}}}}"#),
    )
    .unwrap();
    check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--dry-run"],
        &[("UCLI_BIN", "/yok/x")],
        "ayar",
        true,
    );
    // ayardaki metin olmayan değer yok sayılır
    fs::write(
        sb.state().join("settings.json"),
        r#"{"provider_bin": {"ucli": 5}}"#,
    )
    .unwrap();
    check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--dry-run"],
        &[("UCLI_BIN", &b)],
        "ayar sayı",
        true,
    );
    // provider_bin nesne değil: ayar okuyucu normalleştirir (Python da)
    fs::write(sb.state().join("settings.json"), r#"{"provider_bin": "x"}"#).unwrap();
    check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--dry-run"],
        &[("UCLI_BIN", &b)],
        "provider_bin dize",
        true,
    );
    fs::remove_file(sb.state().join("settings.json")).unwrap();
    // Not: `OWN_UCLI` (<repo>/bin/ucli) için Python kaynağı konumu gerekir; Python'suz Rust bu basamağa gelince devreder (native=false).
    // hiçbiri yok: PATH'te ucli da yok (sahte PATH), sahte HOME'da kardeş build yok
    check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--dry-run"],
        &[],
        "bulunamadı",
        false,
    );
    // PATH'te çalıştırılabilir ucli
    let d = sb.t.path().join("pathbin");
    fs::create_dir_all(&d).unwrap();
    common::write_exe(&d.join("ucli"), "#!/bin/sh\n");
    let path = format!("{}:/usr/bin:/bin", d.display());
    // sahte PATH sandbox'ın kendi `PATH`ini ezer
    let o = check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--dry-run"],
        &[("PATH", &path)],
        "PATH",
        false,
    );
    assert!(out(&o).contains("pathbin/ucli"), "{}", out(&o));
    // göreli PATH girdisi: devir
    check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--dry-run"],
        &[("PATH", "rel:/usr/bin")],
        "göreli PATH",
        false,
    );
    // kardeş build
    let sib = sb.home().join("work/projects/tmp/unified-cli/target/debug");
    fs::create_dir_all(&sib).unwrap();
    fs::write(sib.join("ucli"), PAYLOAD).unwrap();
    let o = check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--dry-run"],
        &[],
        "kardeş",
        false,
    );
    assert!(out(&o).contains("target/debug/ucli"), "{}", out(&o));
}

#[test]
fn validation_errors() {
    let sb = Sandbox::new();
    let fake = Fake::new();
    let b = setup(&sb, Some(TOKEN));
    check(
        &sb,
        &fake,
        &[
            "ucli-push",
            "h",
            "--session",
            "s",
            "--binary",
            "/yok/ucli-x",
        ],
        &[],
        "ikili yok",
        true,
    );
    check(
        &sb,
        &fake,
        &["ucli-push", "h", "--session", "s", "--binary", "/tmp"],
        &[],
        "dizin",
        true,
    );
    for f in ["a/b", "ucli", "..", "."] {
        check(
            &sb,
            &fake,
            &[
                "ucli-push",
                "h",
                "--session",
                "s",
                "--binary",
                &b,
                "--filename",
                f,
            ],
            &[],
            f,
            true,
        );
    }
    assert!(fake.take().is_empty());
}

#[test]
fn success_sends_same_requests() {
    let sb = Sandbox::new();
    let fake = Fake::new();
    let b = setup(&sb, Some(&format!("{TOKEN}\n")));
    good_panel(&fake);
    let port = fake.port.to_string();
    for extra in [
        vec![],
        vec!["--dir", "/home/u/dizin ş"],
        vec!["--filename", "yeni.bin"],
    ] {
        let mut a = vec![
            "ucli-push",
            "ulak 31/x",
            "--session",
            "ş1",
            "--binary",
            &b,
            "--port",
            &port,
        ];
        a.extend(extra.iter().copied());
        let o = check(&sb, &fake, &a, &[], &format!("{extra:?}"), true);
        let t = out(&o);
        assert!(
            t.contains("\"verified\": true") && t.contains("chmod +x /home/u/ucli.new"),
            "{t}"
        );
    }
    // gönderilen: POST, ikili içerik, Bearer
    fake.take();
    let a: Vec<String> = [
        "ucli-push",
        "h",
        "--session",
        "s",
        "--binary",
        &b,
        "--port",
        &port,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    run(&sb, &bin(), &a, &[], false);
    let log = fake.take();
    assert_eq!(log.len(), 2);
    assert_eq!(
        log[0].0,
        "POST /api/files/upload?name=s&host=h&filename=ucli.new&overwrite=0"
    );
    assert_eq!(log[0].2, PAYLOAD);
    assert!(log[0]
        .1
        .contains(&("content-type".into(), "application/octet-stream".into())));
    assert!(log[0]
        .1
        .contains(&("authorization".into(), format!("Bearer {TOKEN}"))));
    assert_eq!(
        log[1].0,
        "GET /api/files/download?name=s&host=h&path=%2Fhome%2Fu%2Fucli.new"
    );
}

#[test]
fn upload_failures() {
    let sb = Sandbox::new();
    let fake = Fake::new();
    let b = setup(&sb, Some(TOKEN));
    let port = fake.port.to_string();
    let long = "e".repeat(500);
    let up_cases: Vec<(&str, Vec<u8>, bool)> = vec![
        (
            "ok:false+error",
            http(200, br#"{"ok": false, "error": "izin yok"}"#),
            true,
        ),
        (
            "401 error",
            http(401, br#"{"error": "unauthorized"}"#),
            true,
        ),
        (
            "uzun error",
            http(
                500,
                format!(r#"{{"ok": false, "error": "{long}"}}"#).as_bytes(),
            ),
            true,
        ),
        (
            "error yok repr",
            http(
                200,
                br#"{"ok": false, "n": 1, "l": [1, "it's"], "z": null, "t": true}"#,
            ),
            true,
        ),
        ("ok yok", http(200, br#"{}"#), true),
        ("ok:0", http(200, br#"{"ok": 0, "error": ""}"#), true),
        (
            "html",
            http_ct(502, "text/html", b"<html>bad gateway</html>"),
            true,
        ),
        ("boş", http_ct(200, "text/plain", b""), true),
        ("metin", http_ct(200, "text/plain", b"nope"), true),
        ("bozuk", http(200, b"{bad"), false),
        ("dizi", http(200, b"[1]"), false),
        (
            "error sayı",
            http(200, br#"{"ok": false, "error": 5}"#),
            false,
        ),
        ("path sayı", http(200, br#"{"ok": true, "path": 5}"#), false),
        (
            "repr utf8",
            http(200, r#"{"ok": false, "k": "ş"}"#.as_bytes()),
            false,
        ),
    ];
    for (what, reply, native) in up_cases {
        fake.set(move |_, _| reply.clone());
        check(
            &sb,
            &fake,
            &[
                "ucli-push",
                "h",
                "--session",
                "s",
                "--binary",
                &b,
                "--port",
                &port,
            ],
            &[],
            what,
            native,
        );
    }
    // panel yok: bağlantı reddi (Python yakalar)
    let fp = free_port().to_string();
    let o = check(
        &sb,
        &fake,
        &[
            "ucli-push",
            "h",
            "--session",
            "s",
            "--binary",
            &b,
            "--port",
            &fp,
        ],
        &[],
        "panel yok",
        true,
    );
    assert!(
        out(&o).contains("ConnectionRefusedError: [Errno 111] Connection refused"),
        "{}",
        out(&o)
    );
}

#[test]
fn download_failures() {
    let sb = Sandbox::new();
    let fake = Fake::new();
    let b = setup(&sb, Some(TOKEN));
    let port = fake.port.to_string();
    let long = "d".repeat(500);
    let dl_cases: Vec<(&str, Vec<u8>)> = vec![
        ("404", http_ct(404, "text/plain", b"yok")),
        ("500 uzun", http_ct(500, "text/plain", long.as_bytes())),
        ("500 ş", http_ct(500, "text/plain", "hata ş".as_bytes())),
        (
            "farklı içerik",
            http_ct(200, "application/octet-stream", b"baska"),
        ),
        ("boş içerik", http_ct(200, "application/octet-stream", b"")),
    ];
    for (what, reply) in dl_cases {
        fake.set(move |req, _| {
            if req.starts_with("POST") {
                http(200, br#"{"ok": true, "path": "/r/ucli.new"}"#)
            } else {
                reply.clone()
            }
        });
        check(
            &sb,
            &fake,
            &[
                "ucli-push",
                "h",
                "--session",
                "s",
                "--binary",
                &b,
                "--port",
                &port,
            ],
            &[],
            what,
            true,
        );
    }
    // upload yolu boş (path yok): indirme `path=` ile gider
    fake.set(|req, _| {
        if req.starts_with("POST") {
            http(200, br#"{"ok": true}"#)
        } else {
            http_ct(404, "text/plain", b"")
        }
    });
    check(
        &sb,
        &fake,
        &[
            "ucli-push",
            "h",
            "--session",
            "s",
            "--binary",
            &b,
            "--port",
            &port,
        ],
        &[],
        "path yok",
        true,
    );
}

#[test]
fn token_problems_and_odd_args_go_to_python() {
    let sb = Sandbox::new();
    let fake = Fake::new();
    good_panel(&fake);
    let port = fake.port.to_string();
    // token yok / boş: Python traceback ile düşer (istek gitmeden); Rust devreder
    for tok in [None, Some(""), Some(" \n")] {
        let b = setup(&sb, tok);
        let o = check(
            &sb,
            &fake,
            &[
                "ucli-push",
                "h",
                "--session",
                "s",
                "--binary",
                &b,
                "--port",
                &port,
            ],
            &[],
            &format!("{tok:?}"),
            false,
        );
        assert_eq!(o.status.code(), Some(1));
        assert!(fake.take().is_empty());
    }
    let b = setup(&sb, Some(TOKEN));
    for a in [
        vec!["ucli-push"],
        vec!["ucli-push", "h"],
        vec!["ucli-push", "--session", "s"],
        vec!["ucli-push", "h", "--session=s"],
        vec!["ucli-push", "h", "--sess", "s"],
        vec!["ucli-push", "h", "--session", "s", "--session", "t"],
        vec!["ucli-push", "h", "i", "--session", "s"],
        vec!["ucli-push", "h", "--session", "s", "--port", "0"],
        vec!["ucli-push", "h", "--session", "s", "--port", "abc"],
        vec!["ucli-push", "h", "--session", "s", "--dry-run", "--dry-run"],
        vec!["ucli-push", "h", "--session", "s", "--dry"],
        vec!["ucli-push", "h", "--session", "-x"],
        vec!["ucli-push", "h", "--session", "s", "--dir", ""],
        vec!["ucli-push", "-h"],
    ] {
        let mut a = a;
        a.extend(["--binary", &b]);
        if a.len() < 4 {
            a.truncate(a.len().min(2));
        }
        check(&sb, &fake, &a, &[], &format!("{a:?}"), false);
    }
    // CLAUDEOPS_DB_URL dolu: Python karar verir
    let o = run(
        &sb,
        &bin(),
        &[
            "ucli-push",
            "h",
            "--session",
            "s",
            "--binary",
            &b,
            "--dry-run",
        ]
        .map(String::from),
        &[("CLAUDEOPS_DB_URL", "x://y")],
        true,
    );
    assert_eq!(o.status.code(), Some(125));
}
