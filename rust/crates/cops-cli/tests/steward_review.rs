//! `steward [-s SID] review [--port N] pool|run|cancel|verify|exclude|include|approve-all|reject-all|approve|reject|undup|export`: Rust <-> Python
//! (oracle) PARİTE: stdout, stderr, çıkış kodu VE sahte panele giden istek (yol, Authorization, gövde baytı). YAZAN uçlar: Rust istek gittikten
//! sonra Python'a devretmez; istek sayısı Python'la aynı (1) olmalı (ya da yerel hatada 0). Okuyan alt komutlar Python'da kalır.
mod common;
use common::fake::{http, Fake};
use common::{bin, py_cops, same, Sandbox};
use std::fs;
use std::path::Path;
use std::process::Output;

const TOKEN: &str = "sahte-token-review";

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
        r#"{"stewards":{"iso":{"label":"İzo","mode":"observe","role":"reviewer"}}}"#,
    )
    .unwrap();
    fs::write(sb.state().join("web.token"), format!("{TOKEN}\n")).unwrap();
}

/// `pre`: `steward` sonrası, `review` öncesi (`-s iso`); `post`: `review` sonrası (`--port` otomatik eklenir).
fn check(
    sb: &Sandbox,
    fake: &Fake,
    pre: &[&str],
    post: &[&str],
    reqs: usize,
    what: &str,
) -> String {
    let mut a: Vec<String> = vec!["steward".into()];
    a.extend(pre.iter().map(|x| (*x).to_string()));
    a.extend(["review".into(), "--port".into(), fake.port.to_string()]);
    a.extend(post.iter().map(|x| (*x).to_string()));
    fake.take();
    let py = run(sb, &py_cops(), &a, false);
    let py_log = fake.take();
    let rs = run(sb, &bin(), &a, false);
    let rs_log = fake.take();
    same(&py, &rs, what);
    let alone = run(sb, &bin(), &a, true);
    let alone_log = fake.take();
    same(&py, &alone, &format!("{what}: Python'suz"));
    assert_eq!(py_log.len(), reqs, "{what}: Python istek sayısı");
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
fn review_write_parity() {
    let sb = Sandbox::new();
    setup(&sb);
    for reply in [
        r#"{"ok": true, "key": "evren/glm ş", "cancelled": ["a", "b"], "excluded": ["x/y"], "session": "s1", "owner": "kitap",
            "findings": [1, 2, 3], "done": [1, 2], "skipped": [], "state": "approved", "file": "TODO.md", "written": [1], "already": [1, 2]}"#,
        r#"{"ok": true}"#,
        r#"{"ok": true, "cancelled": [], "excluded": [], "findings": null, "done": 0, "file": null}"#,
        r#"{"ok": false, "error": "hata ş"}"#,
        r#"{"ok": false}"#,
        r#"{"ok": false, "error": {"a": 1}}"#,
    ] {
        let f = fake_with(reply);
        for (pre, post, reqs) in [
            (&[][..], &["pool", "add", "p1"][..], 1),
            (&[], &["pool", "rm", "p1"], 1),
            (&[], &["pool", "on", "p1"], 1),
            (&[], &["pool", "off", "p1"], 1),
            (&[], &["pool", "focus", "p1"], 1),
            (&[], &["pool", "unfocus", "p1"], 1),
            (&[], &["run", "kitap"], 1),
            (&[], &["run", "kitap", "evren/glm-4.6"], 1),
            (&[], &["run", "kitap", "evren/glm/4.6", "--lens", "dry"], 1),
            (&[], &["run", "--lens", "dry", "kitap"], 1),
            (&[], &["run", "kitap", "evren"], 0),
            (&[], &["run", "kitap", "/model"], 0),
            (&[], &["run", "kitap", "mod/"], 0),
            (&[], &["cancel"], 1),
            (&[], &["cancel", "kitap"], 1),
            (&[], &["verify", "kitap"], 1),
            (&[], &["verify", "kitap", "--fid", "f1", "--fid", "f2"], 1),
            (&[], &["exclude", "evren/glm"], 1),
            (&[], &["include", "evren/glm"], 1),
            (&[], &["approve-all"], 1),
            (
                &[],
                &[
                    "approve-all",
                    "--project",
                    "p",
                    "--severity",
                    "P1",
                    "--severity",
                    "P2",
                ],
                1,
            ),
            (&[], &["reject-all", "--severity", "P3"], 1),
            (&[], &["approve", "f-1"], 1),
            (&[], &["reject", "f-1"], 1),
            (&[], &["undup", "f-ş"], 1),
            (&[], &["export", "kitap"], 1),
            (&[], &["export", "kitap", "--kind", "rtbd"], 1),
            (&["-s", "iso"], &["approve", "f-1"], 1),
        ] {
            check(
                &sb,
                &f,
                pre,
                post,
                reqs,
                &format!("{pre:?} {post:?} {reply}"),
            );
        }
    }
    let f = fake_with(r#"{"ok": true}"#);
    // doğrulama: yazım gerçekten oldu mu (gövde)
    f.take();
    let o = check(&sb, &f, &[], &["pool", "add", "pp"], 1, "çıktı");
    assert_eq!(o, "✓ havuz add: pp\n");
    // HTTP hatası
    let f = Fake::new();
    f.set(|_, _| http(500, b"patladi \xc5\x9f"));
    check(&sb, &f, &[], &["approve", "f1"], 1, "http 500");
}

#[test]
fn review_pre_send_and_delegated() {
    let sb = Sandbox::new();
    setup(&sb);
    let port = common::fake::free_port();
    let a: Vec<String> = [
        "steward",
        "review",
        "--port",
        &port.to_string(),
        "pool",
        "add",
        "p",
    ]
    .map(String::from)
    .to_vec();
    same(
        &run(&sb, &py_cops(), &a, false),
        &run(&sb, &bin(), &a, true),
        "bağlantı reddi",
    );
    let f = fake_with(r#"{"ok": true}"#);
    for args in [
        &["review", "pool", "add", "p", "x", "y"][..],
        &["review", "pool", "add"],
        &["review", "pool", "zz", "p"],
        &["review", "pool", "add", "p", "x"],
        &["review", "run"],
        &["review", "run", "a", "b", "c"],
        &["review", "run", "a", "--lens=x"],
        &["review", "export", "p", "--kind", "yok"],
        &["review", "export", "p", "--kind=tbd"],
        &["review", "approve"],
        &["review", "approve-all", "x"],
        &["review", "verify", "p", "--fid"],
        &["review", "pool", "add", "p", "--port", "9"],
        &["review", "cancel", "a", "b"],
        &["review", "--port=1", "cancel"],
    ] {
        let a: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        let a: Vec<String> = std::iter::once("steward".to_string()).chain(a).collect();
        f.take();
        let o = run(&sb, &bin(), &a, true);
        assert_eq!(o.status.code(), Some(125), "{args:?}");
        assert!(f.take().is_empty(), "{args:?}: istek gitmemeliydi");
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

#[test]
fn review_read_parity() {
    let sb = Sandbox::new();
    setup(&sb);
    let at = now() - 3.0 * 86400.0 - 5000.0;
    let at2 = now() - 7500.0;
    let history = format!(
        r#"{{"ok": true, "runs": [
          {{"at": {at}, "status": "done", "seconds": 42.4, "pair": "evren/glm", "file": "r/a.md"}},
          {{"at": {at2}, "status": "limit_reached", "seconds": 61, "pair": "agy/x", "file": ""}},
          {{"at": 0, "status": "failed", "seconds": null, "pair": null}},
          {{"status": "x", "seconds": 90.5, "pair": "p", "file": "f"}},
          {{"at": {at2}, "status": "y", "seconds": -3, "pair": "q"}},
          {{"at": {at2}, "status": "z", "seconds": 2.5, "pair": "r"}}]}}"#
    );
    let history: &'static str = Box::leak(history.into_boxed_str());
    let replies: &[&'static str] = &[
        history,
        r#"{"ok": true, "runs": []}"#,
        r#"{"ok": true}"#,
        r#"{"ok": false, "error": "yok ş"}"#,
        r#"{"ok": true, "lenses": ["dry", "ş-x", "uzun-mercek-adi-cok"], "extension": {"lenses": ["ş-x"], "status": "ok", "detail": "v1 ş"}}"#,
        r#"{"ok": true, "lenses": ["dry"], "extension": {"status": "yok"}}"#,
        r#"{"ok": true, "lenses": [], "extension": null}"#,
        r#"{"ok": true, "lenses": ["a"], "extension": {"detail": "d"}}"#,
        r#"{"ok": true, "models": [
            {"target": "evren/glm-4.6", "ok": 3, "runs": 4, "rate": 0.75, "candidate": false},
            {"target": "agy/ş", "ok": 0, "runs": 5, "rate": 0.005, "candidate": true},
            {"target": "x", "ok": 1, "runs": 8, "rate": 0.125},
            {"target": "y", "ok": 1, "runs": 2, "rate": 1}], "excluded": ["a/b", "c/d"]}"#,
        r#"{"ok": true, "models": [], "excluded": []}"#,
        r#"{"ok": true, "findings": [
            {"severity": "P1", "state": "new", "project": "kitap", "ref": "R1", "where": "a.py:3", "title": "Başlık ş"},
            {"severity": "P2", "state": "verified", "project": "uzun-proje-adi-x", "ref": 7, "where": null, "title": "t"}]}"#,
        r#"{"ok": true, "findings": []}"#,
        r#"{"ok": true, "enabled": true, "targets": [1, 2, 3], "running": ["a/b", "c/d"],
            "slots": {"evren": {"slots": 2, "running": ["x"]}, "agy": {"slots": 0}, "ş": {"slots": 3}},
            "pool": [
              {"project": "kitap", "source": "manual", "enabled": true, "complete": true, "pairs": {}},
              {"project": "ş-proje", "source": "auto", "enabled": false, "pairs": {"a": {"status": "done"}, "b": {"status": "x"}, "c": 5}},
              {"project": "p3", "source": "m", "pairs": null}]}"#,
        r#"{"ok": true, "enabled": false, "targets": [], "running": [], "slots": {}, "pool": []}"#,
        r#"{"ok": true, "enabled": 0}"#,
    ];
    for reply in replies {
        let f = fake_with(reply);
        for (pre, post) in [
            (&[][..], &[][..]),
            (&[], &["status"][..]),
            (&[], &["history"]),
            (&[], &["lenses"]),
            (&[], &["models"]),
            (&[], &["findings"]),
            (&[], &["findings", "--project", "ş p", "--state", "new"]),
            (&[], &["findings", "--state", "verified"]),
            (&["-s", "iso"], &["status"]),
            (&["-s", "iso"], &["findings", "--project", "k"]),
        ] {
            check(&sb, &f, pre, post, 1, &format!("{pre:?} {post:?} {reply}"));
        }
    }
    // HTTP hatası: okuyucu hata metnini Python gibi basar
    let f = Fake::new();
    f.set(|_, _| http(500, b"patladi"));
    check(&sb, &f, &[], &["status"], 1, "http 500");
}

fn put_usage(sb: &Sandbox, base: &str, rel: &str, body: &str) {
    let p = sb.state().join(base).join("reviews").join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn seed_local(sb: &Sandbox) {
    setup(sb);
    for base in ["steward", "steward/stewards/iso"] {
        let req = |p: u32, c: u32, r: u32, t: u32, s: f64| {
            format!(
                r#"{{"event":"request","seconds":{s},"usage":{{"prompt_tokens":{p},"completion_tokens":{c},"reasoning_tokens":{r},"total_tokens":{t}}}}}"#
            )
        };
        put_usage(
            sb,
            base,
            "kitap/evren/glm-4.6/20261201_0100/20261201_0100.usage.jsonl",
            &format!(
                "{}\n{}\nbozuk{{\n",
                req(1000, 200, 30, 0, 12.7),
                req(500, 100, 0, 0, 3.2)
            ),
        );
        put_usage(
            sb,
            base,
            "kitap/evren/glm-4.6/20261202_0100/20261202_0100.usage.jsonl",
            &format!("{}\n", req(70, 8, 0, 0, 1.5)),
        );
        put_usage(
            sb,
            base,
            "uzun-proje-adi-yirmi-karakter/codex/gpt-5-uzun-model-adi-cok-uzun/x/x.usage.jsonl",
            &format!("{}\n", req(0, 0, 0, 4242, 9.0)),
        );
        put_usage(
            sb,
            base,
            "ş-proje/agy/gemini/y/y.usage.jsonl",
            &format!("{}\n", req(5, 5, 5, 0, 0.4)),
        );
        let hist = r#"{"version": 3, "pairs": {}, "runs": [
          {"pair": "kitap|evren/glm-4.6", "seconds": 120.9, "status": "done", "at": 1},
          {"pair": "kitap|evren/glm-4.6", "seconds": null, "status": "done", "at": 2},
          {"pair": "ş-proje|agy/gemini", "seconds": 33, "status": "done", "at": 3},
          {"pair": "uzun-proje-adi-yirmi-karakter|codex/gpt-5-uzun-model-adi-cok-uzun", "seconds": 5, "at": 4},
          {"pair": "bozuk", "seconds": 1}]}"#;
        fs::write(sb.state().join(base).join("review_history.json"), hist).unwrap();
    }
}

#[test]
fn review_usage_parity() {
    let sb = Sandbox::new();
    seed_local(&sb);
    for (pre, post) in [
        (&[][..], &["usage"][..]),
        (&[], &["usage", "--top", "1"]),
        (&[], &["usage", "--top", "0"]),
        (&[], &["usage", "--project", "kitap"]),
        (&[], &["usage", "--project", "ş-proje", "--top", "2"]),
        (&[], &["usage", "--project", "yok"]),
        (&["-s", "iso"], &["usage"]),
        (
            &["-s", "iso"],
            &["usage", "--top", "3", "--project", "kitap"],
        ),
    ] {
        let mut a: Vec<String> = vec!["steward".into()];
        a.extend(pre.iter().map(|x| (*x).to_string()));
        a.push("review".into());
        a.extend(post.iter().map(|x| (*x).to_string()));
        let py = run(&sb, &py_cops(), &a, false);
        let rs = run(&sb, &bin(), &a, false);
        let alone = run(&sb, &bin(), &a, true);
        let what = format!("{pre:?} {post:?}");
        same(&py, &rs, &what);
        same(&py, &alone, &format!("{what}: Python'suz"));
        assert!(!py.stdout.is_empty(), "{what}");
    }
    // geçmiş/token yok: yalnız "token kaydı yok" satırı
    let empty = Sandbox::new();
    setup(&empty);
    let a: Vec<String> = ["steward", "review", "usage"].map(String::from).to_vec();
    same(
        &run(&empty, &py_cops(), &a, false),
        &run(&empty, &bin(), &a, true),
        "boş",
    );
}

#[test]
fn review_usage_delegated() {
    let sb = Sandbox::new();
    seed_local(&sb);
    for args in [
        &["review", "usage", "--top", "x"][..],
        &["review", "usage", "--top", "-3"],
        &["review", "usage", "--top=2"],
        &["review", "usage", "--project"],
        &["review", "usage", "extra"],
        &["review", "window", "1", "2"],
        &["review", "window", "-5"],
    ] {
        let a: Vec<String> = std::iter::once("steward".to_string())
            .chain(args.iter().map(|s| (*s).to_string()))
            .collect();
        let o = run(&sb, &bin(), &a, true);
        assert_eq!(o.status.code(), Some(125), "{args:?}");
    }
}

#[test]
fn review_window_parity() {
    // okuma
    for sid_args in [&[][..], &["-s", "iso"]] {
        let sb = Sandbox::new();
        seed_local(&sb);
        let mut a: Vec<String> = vec!["steward".into()];
        a.extend(sid_args.iter().map(|x| (*x).to_string()));
        a.extend(["review".into(), "window".into()]);
        same(
            &run(&sb, &py_cops(), &a, false),
            &run(&sb, &bin(), &a, true),
            "window okuma",
        );
    }
    // yazma + hatalar: iki yalıtık kum havuzu, ardından settings.json baytı
    for (pre, h) in [
        (&[][..], "48"),
        (&[], "1"),
        (&[], "8760"),
        (&[], "007"),
        (&[], "0"),
        (&[], "8761"),
        (&[], "abc"),
        (&[], "4.5"),
        (&[], ""),
        (&["-s", "iso"], "100"),
        (&["-s", "iso"], "99999"),
    ] {
        let (spy, srs) = (Sandbox::new(), Sandbox::new());
        seed_local(&spy);
        seed_local(&srs);
        let mut a: Vec<String> = vec!["steward".into()];
        a.extend(pre.iter().map(|x| (*x).to_string()));
        a.extend(["review".into(), "window".into(), h.into()]);
        let py = run(&spy, &py_cops(), &a, false);
        let rs = run(&srs, &bin(), &a, true);
        let what = format!("{pre:?} window {h:?}");
        same(&py, &rs, &what);
        let read = |sb: &Sandbox| {
            let v: serde_json::Value =
                serde_json::from_slice(&fs::read(sb.state().join("settings.json")).unwrap())
                    .unwrap();
            v
        };
        assert_eq!(read(&spy), read(&srs), "{what}: settings.json");
        // yazılan değeri okuyarak da doğrula
        let mut r = vec!["steward".to_string()];
        r.extend(pre.iter().map(|x| (*x).to_string()));
        r.extend(["review".into(), "window".into()]);
        same(
            &run(&spy, &py_cops(), &r, false),
            &run(&srs, &bin(), &r, true),
            &format!("{what}: yeniden okuma"),
        );
    }
}
