//! CLI-2 `steward [-s SID] ask|stop|shutdown|tick|tour`: Rust <-> Python (oracle) PARİTE: stdout, stderr, çıkış kodu VE sahte panele
//! giden istek (yol, Authorization, gövde baytı). Bu uçlar YAZAR: Rust istek gittikten sonra Python'a DEVRETMEZ (yinelenirdi); test
//! istek sayısının Python'la aynı (1) olduğunu doğrular. Sahte panel yalnız 127.0.0.1:0; gerçek panel/token'a dokunulmaz.
mod common;
use common::fake::{free_port, http, Fake};
use common::{bin, py_cops, same, Sandbox};
use std::fs;
use std::path::Path;
use std::process::Output;

const TOKEN: &str = "sahte-token-654";

fn run(sb: &Sandbox, prog: &Path, args: &[String], py_off: bool) -> Output {
    let mut c = sb.cmd(prog);
    if py_off {
        c.env("COPS_PY", "/yok/cops");
    }
    c.args(args);
    c.output().unwrap()
}

fn setup(sb: &Sandbox) {
    fs::write(
        sb.state().join("settings.json"),
        r#"{"stewards":{"iso":{"label":"İzo","mode":"observe"}}}"#,
    )
    .unwrap();
    fs::write(sb.state().join("web.token"), format!("{TOKEN}\n")).unwrap();
}

/// Python oracle; Rust (Python'lu) ve Python'suz Rust aynı çıktı ve aynı TEK istek.
fn check(sb: &Sandbox, fake: &Fake, args: &[&str], what: &str) -> String {
    let mut a: Vec<String> = vec!["steward".into()];
    a.extend(args.iter().map(|s| (*s).to_string()));
    let at = a.len();
    a.extend(["--port".into(), fake.port.to_string()]);
    let _ = at;
    fake.take();
    let py = run(sb, &py_cops(), &a, false);
    let py_log = fake.take();
    let rs = run(sb, &bin(), &a, false);
    let rs_log = fake.take();
    same(&py, &rs, what);
    let alone = run(sb, &bin(), &a, true);
    let alone_log = fake.take();
    same(&py, &alone, &format!("{what}: Python'suz"));
    assert_eq!(py_log.len(), 1, "{what}: Python tek istek");
    assert_eq!(py_log, rs_log, "{what}: istekler");
    assert_eq!(py_log, alone_log, "{what}: istekler (Python'suz)");
    let t = format!(
        "{}{}",
        String::from_utf8_lossy(&py.stdout),
        String::from_utf8_lossy(&py.stderr)
    );
    assert!(!t.contains(TOKEN));
    String::from_utf8_lossy(&py.stdout).into_owned()
}

fn fake_with(reply: &'static str) -> Fake {
    let f = Fake::new();
    f.set(move |_, _| http(200, reply.as_bytes()));
    f
}

#[test]
fn ask_parity() {
    let sb = Sandbox::new();
    setup(&sb);
    let f =
        fake_with(r#"{"ok": true, "id": "q1", "notified": true, "link": "https://x/q/q1?k=a"}"#);
    for args in [
        &["ask", "soru?"][..],
        &[
            "ask",
            "-p",
            "kitap",
            "-o",
            "evet",
            "-o",
            "hayır",
            "Devam mı? ş",
        ],
        &["ask", "--project", "p", "--option", "a", "q", "-s", "iso"],
        &["-s", "iso", "ask", "metin"],
        &["ask", "çok\nsatır \"tırnak\" \\ ve 😀"],
    ] {
        // `-s` ön ek biçimi için ayrı kol
        if args[0] == "-s" {
            let out = check(&sb, &f, args, &format!("{args:?}"));
            assert!(out.starts_with("✓ soru [q1] bildirildi"), "{out}");
        } else if args.contains(&"-s") {
            continue;
        } else {
            let out = check(&sb, &f, args, &format!("{args:?}"));
            assert!(out.starts_with("✓ soru [q1] bildirildi"), "{out}");
        }
    }
    for reply in [
        r#"{"ok": true, "id": "q2", "notified": false}"#,
        r#"{"ok": true, "id": "q3", "notified": 1, "link": ""}"#,
        r#"{"ok": false, "error": "boş metin"}"#,
        r#"{"ok": false}"#,
        r#"{"ok": false, "error": {"a": 1}}"#,
    ] {
        let f = fake_with(reply);
        check(&sb, &f, &["ask", "x"], reply);
    }
    // HTTP hatası ve bağlantı reddi (istek gitmeden: Python ile aynı metin)
    let f = Fake::new();
    f.set(|_, _| http(500, b"patladi \xc5\x9f"));
    check(&sb, &f, &["ask", "x"], "http 500");
}

#[test]
fn stop_parity() {
    let sb = Sandbox::new();
    setup(&sb);
    for reply in [
        r#"{"ok": true, "stopped": "a-b", "ho": false}"#,
        r#"{"ok": false, "error": "tam ad gerekli"}"#,
        r#"[1, 2]"#,
    ] {
        let f = fake_with(reply);
        for args in [
            &["stop", "ad"][..],
            &["stop", "ad", "--force"],
            &["stop", "--reason", "neden ş", "ad", "--force"],
        ] {
            if reply == "[1, 2]" {
                // nesne olmayan yanıt: Python çöker (AttributeError); Rust hata metni basar (belgeli sapma): yalnız istek
                let mut a: Vec<String> = vec!["steward".into()];
                a.extend(args.iter().map(|s| (*s).to_string()));
                a.extend(["--port".into(), f.port.to_string()]);
                f.take();
                let o = run(&sb, &bin(), &a, true);
                assert_eq!(f.take().len(), 1);
                assert_eq!(o.status.code(), Some(1));
                continue;
            }
            check(&sb, &f, args, &format!("{args:?} {reply}"));
        }
    }
}

#[test]
fn shutdown_tick_tour_parity() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = fake_with(r#"{"ok": true}"#);
    for args in [
        &["shutdown"][..],
        &["shutdown", "--status"],
        &["shutdown", "--keep", "a, b ,,c"],
        &["shutdown", "--only", "p1,p2"],
        &["shutdown", "--only", "p1", "--status"],
        &["shutdown", "--keep", "x", "--only", " "],
        &["tick"],
        &["tour"],
    ] {
        check(&sb, &f, args, &format!("{args:?}"));
    }
    for reply in [
        r#"{"ok": true, "already": true, "shutdown": {"done": true, "items": {"a": {"stage": "done"}, "ş'x": {"stage": null}, "b": {}}}}"#,
        r#"{"ok": true, "shutdown": {"items": {"a": {"stage": "wait"}}}}"#,
        r#"{"ok": true, "shutdown": {}}"#,
        r#"{"ok": true, "shutdown": {"done": false}}"#,
        r#"{"ok": false, "error": "x"}"#,
    ] {
        let f = fake_with(reply);
        for args in [
            &["shutdown", "--status"][..],
            &["shutdown"],
            &["tick"],
            &["tour"],
        ] {
            check(&sb, &f, args, &format!("{args:?} {reply}"));
        }
    }
    let f = Fake::new();
    f.set(|_, _| http(503, b"yok"));
    check(&sb, &f, &["tick"], "503");
}

#[test]
fn skip_handover_restart_brain_parity() {
    let sb = Sandbox::new();
    setup(&sb);
    for reply in [
        r#"{"ok": true, "skipped": "a"}"#,
        r#"{"ok": false, "error": "tam ad gerekli ş"}"#,
    ] {
        let f = fake_with(reply);
        for args in [
            &["skip", "ad"][..],
            &["skip", "ad", "--reason", "neden ş"],
            &["handover", "ad"],
            &["handover", "--reason", "r", "ad"],
            &["restart", "ad"],
            &["restart", "ad", "yeni direktif ş"],
            &[
                "restart", "ad", "--model", "m", "--effort", "high", "--reason", "r", "--force",
            ],
            &["restart", "--force", "ad", "metin"],
            &["brain", "start"],
            &["brain", "stop"],
            &["-s", "iso", "skip", "ad"],
        ] {
            check(&sb, &f, args, &format!("{args:?} {reply}"));
        }
    }
}

#[test]
fn pre_send_failures_match_python() {
    let sb = Sandbox::new();
    setup(&sb);
    let port = free_port();
    for args in [
        &["ask", "x"][..],
        &["stop", "n"],
        &["shutdown"],
        &["tick"],
        &["tour"],
    ] {
        let mut a: Vec<String> = vec!["steward".into()];
        a.extend(args.iter().map(|s| (*s).to_string()));
        a.extend(["--port".into(), port.to_string()]);
        let py = run(&sb, &py_cops(), &a, false);
        let rs = run(&sb, &bin(), &a, true);
        same(&py, &rs, &format!("{args:?} bağlantı reddi"));
    }
    // token yok: Python ApiError metni
    let _ = fs::remove_file(sb.state().join("web.token"));
    let a: Vec<String> = ["steward", "tick", "--port", &port.to_string()]
        .map(String::from)
        .to_vec();
    same(
        &run(&sb, &py_cops(), &a, false),
        &run(&sb, &bin(), &a, true),
        "token yok",
    );
}

#[test]
fn delegated_forms() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = fake_with(r#"{"ok": true}"#);
    for args in [
        &["ask"][..],
        &["ask", "--project=x", "q"],
        &["ask", "-x", "q"],
        &["ask", "-p", "a", "--project", "b", "q"],
        &["stop"],
        &["stop", "-n"],
        &["shutdown", "extra"],
        &["tick", "--port", "0"],
        &["tour", "x"],
        &["skip"],
        &["restart", "a", "b", "--force", "c"],
        &["restart", "a", "--model=x"],
        &["brain", "start", "stop"],
        &["-s", "yok_boyle", "tick"],
    ] {
        let a: Vec<String> = std::iter::once("steward".to_string())
            .chain(args.iter().map(|s| (*s).to_string()))
            .collect();
        f.take();
        let o = run(&sb, &bin(), &a, true);
        assert_eq!(o.status.code(), Some(125), "{args:?}");
        assert!(f.take().is_empty(), "{args:?}: istek gitmemeliydi");
    }
}

#[test]
fn directive_parity_single_request() {
    let sb = Sandbox::new();
    setup(&sb);
    for reply in [
        r#"{"ok": true, "name": "p", "chars": 5}"#,
        r#"{"ok": false, "error": "bilinmeyen oturum ş"}"#,
        r#"{"ok": true, "status": "done", "id": "x1"}"#,
    ] {
        let f = fake_with(reply);
        for args in [
            &["directive", "ad", "--did", "abcdef012345"][..],
            &[
                "directive",
                "ad",
                "metin ş \"q\" 😀",
                "--did",
                "abcdef012345",
            ],
            &[
                "directive",
                "--model",
                "m",
                "--effort",
                "high",
                "--reason",
                "yok sayilir",
                "--keep-phase",
                "ad",
                "t",
                "--did",
                "0123456789ab",
            ],
        ] {
            check(&sb, &f, args, &format!("{args:?} {reply}"));
        }
    }
}

/// `status: queued` + `id`: aynı yoklama (GET yolu, sid sorgusu), delivered ile biter. Python 2 sn bekler.
#[test]
fn directive_queued_poll_parity() {
    let sb = Sandbox::new();
    setup(&sb);
    let f = Fake::new();
    let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n2 = n.clone();
    f.set(move |req, _| {
        if req.starts_with("POST")
            || n2
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                .is_multiple_of(2)
        {
            http(200, br#"{"ok": true, "status": "queued", "id": "d7"}"#)
        } else {
            http(200, br#"{"ok": true, "status": "delivered", "id": "d7"}"#)
        }
    });
    // sade biçim: `steward -s iso directive ...` ve varsayılan
    for pre in [&["steward"][..], &["steward", "-s", "iso"]] {
        let mut a: Vec<String> = pre.iter().map(|s| (*s).to_string()).collect();
        a.extend(["directive", "ad", "t", "--did", "abcdef012345", "--port"].map(String::from));
        a.push(f.port.to_string());
        n.store(0, std::sync::atomic::Ordering::SeqCst);
        f.take();
        let py = run(&sb, &py_cops(), &a, false);
        let py_log = f.take();
        n.store(0, std::sync::atomic::Ordering::SeqCst);
        let alone = run(&sb, &bin(), &a, true);
        let alone_log = f.take();
        same(&py, &alone, &format!("{pre:?} kuyruk"));
        assert_eq!(py_log.len(), 3, "POST + 2 GET");
        assert_eq!(py_log, alone_log, "{pre:?}: istekler");
        assert!(String::from_utf8_lossy(&py.stdout).contains("delivered"));
    }
}

/// Zaman aşımı/bağlantı hatası: AYNI `_did` ile 3 deneme, sonra `unknown_outcome` (bekleme enjekte, hızlı).
#[test]
fn directive_retry_same_did_unknown_outcome() {
    use cops_cli::steward_cmd_panelcli::directive_flow;
    use cops_state::{Json, Map};
    use std::cell::Cell;
    use std::time::Duration;
    let sb = Sandbox::new();
    setup(&sb);
    let tok = sb.state().join("web.token");
    let f = Fake::new();
    f.set(|_, _| http(500, b"timed out"));
    let mut body = Map::new();
    body.insert("name".into(), Json::from("p"));
    let sleeps = Cell::new(0);
    let res = directive_flow(
        f.port,
        body.clone(),
        "abcdef012345",
        "default",
        &tok,
        &tok.to_string_lossy(),
        &|d| {
            assert_eq!(d, Duration::from_secs(3));
            sleeps.set(sleeps.get() + 1)
        },
    )
    .unwrap();
    // HTTP 500 yeniden denenmez ("timed out" metni gövdede ama hata metni "HTTP 500 ..." içinde geçer: yeniden denenir)
    let log = f.take();
    assert_eq!(log.len(), 3, "3 deneme");
    assert!(log.iter().all(|(_, _, b)| String::from_utf8_lossy(b)
        .contains("\"_did\": \"abcdef012345\"")
        || String::from_utf8_lossy(b).contains("\"_did\":\"abcdef012345\"")));
    assert_eq!(sleeps.get(), 2);
    assert_eq!(res.get("unknown_outcome"), Some(&Json::Bool(true)));
    assert_eq!(res.get("directive_id"), Some(&Json::from("abcdef012345")));
    // gerçek hata (ok:false) yeniden denenmez
    f.set(|_, _| http(200, br#"{"ok": false, "error": "unknown session/project"}"#));
    let res = directive_flow(
        f.port,
        body,
        "abcdef012345",
        "default",
        &tok,
        &tok.to_string_lossy(),
        &|_| panic!("bekleme olmamalı"),
    )
    .unwrap();
    assert_eq!(f.take().len(), 1);
    assert!(res.get("unknown_outcome").is_none());
}
