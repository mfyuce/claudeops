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
        &["review"][..],
        &["review", "status"],
        &["review", "history"],
        &["review", "findings"],
        &["review", "models"],
        &["review", "lenses"],
        &["review", "usage"],
        &["review", "window", "5"],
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
