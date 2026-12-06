//! `review/file` ve `review/io`: gerçek `web_steward.http_get` ile bayt bayt parite (files/dual/db) ve "Python'a bırak" durumları.
mod common;
use common::*;
use cops_ep_steward::Endpoint::{ReviewFile, ReviewIo};
use cops_state::Backend;
use std::os::unix::fs::symlink;

const SETTINGS: &str = r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}}}"#;

fn enc(s: &str) -> String {
    s.bytes().map(|b| format!("%{b:02X}")).collect()
}

fn setup(e: &Env) -> String {
    e.write("settings.json", SETTINGS);
    let rv = "steward/stewards/rev/reviews";
    e.write(
        &format!("{rv}/proj/a.md"),
        "satır1\r\nsatır2\rsatır3\nç😀\n",
    );
    e.write(&format!("{rv}/proj/bad.md"), b"ok \xff\xfe son \xe2\x82");
    e.write(&format!("{rv}/proj/big.md"), "ğ".repeat(200_000));
    e.write(&format!("{rv}/proj/big1.md"), "ğ".repeat(200_001));
    e.write(&format!("{rv}/proj/exact.md"), "x".repeat(200_000) + "\r\n");
    e.write("steward/stewards/rev/outside.md", "dışarıda");
    let r = e.state.join(rv);
    symlink(r.join("proj/a.md"), r.join("proj/in-link.md")).unwrap();
    symlink(
        e.state.join("steward/stewards/rev/outside.md"),
        r.join("proj/out-link.md"),
    )
    .unwrap();
    symlink(r.join("proj"), r.join("dirlink")).unwrap();
    std::fs::create_dir_all(r.join("emptydir")).unwrap();
    r.to_string_lossy().into_owned()
}

#[test]
fn file_parity() {
    for b in BACKENDS {
        let e = env(b);
        let r = setup(&e);
        let abs_in = format!("path={}", enc(&format!("{r}/proj/a.md")));
        let abs_out = format!(
            "path={}",
            enc(&e
                .state
                .join("steward/stewards/rev/outside.md")
                .to_string_lossy())
        );
        let qs = vec![
            "steward=rev".to_string(),
            "steward=rev&path=".to_string(),
            "steward=rev&path=%00".to_string(),
            "steward=rev&path=proj%00/a.md".to_string(),
            "steward=rev&path=proj/a.md".to_string(),
            "steward=rev&path=proj/a.md&path=proj/bad.md".to_string(),
            "steward=rev&path=./proj//a.md".to_string(),
            "steward=rev&path=proj/bad.md".to_string(),
            "steward=rev&path=proj/big.md".to_string(),
            "steward=rev&path=proj/big1.md".to_string(),
            "steward=rev&path=proj/exact.md".to_string(),
            "steward=rev&path=proj/yok.md".to_string(),
            "steward=rev&path=proj".to_string(),
            "steward=rev&path=emptydir".to_string(),
            "steward=rev&path=.".to_string(),
            "steward=rev&path=..%2Foutside.md".to_string(),
            "steward=rev&path=proj%2F..%2F..%2Foutside.md".to_string(),
            "steward=rev&path=proj%5C..%5Ca.md".to_string(),
            "steward=rev&path=proj/in-link.md".to_string(),
            "steward=rev&path=proj/out-link.md".to_string(),
            "steward=rev&path=dirlink/a.md".to_string(),
            format!("steward=rev&{abs_in}"),
            format!("steward=rev&{abs_out}"),
            "steward=rev&path=%2Fetc%2Fhostname".to_string(),
            "steward=rev&path=%C3%A7".to_string(),
            "path=proj/a.md".to_string(), // default reviewer değil
            "steward=iso&path=proj/a.md".to_string(),
        ];
        let q: Vec<&str> = qs.iter().map(String::as_str).collect();
        let out = assert_same(&e, b, ReviewFile, &q);
        assert!(
            out[4].contains("\\u0131r1\\nsat\\u0131r2\\nsat\\u0131r3"),
            "{}",
            out[4]
        );
        assert!(out[9].contains("\"truncated\": true"), "{}", out[9]);
    }
}

fn io_lines() -> String {
    let mut s = String::new();
    for i in 0..30 {
        s += &format!(
            "{{\"ts\": {i}.5, \"role\": \"assistant\", \"kind\": \"delta\", \"text\": \"ğ{i}\"}}\n"
        );
    }
    s += "5\n[1, 2]\n\"x\"\n   \n{\"a\": 1, \"a\": 2}\n{\"yarım\": ";
    s
}

#[test]
fn io_parity() {
    for b in BACKENDS {
        let e = env(b);
        let r = setup(&e);
        e.write("steward/stewards/rev/reviews/proj/a.io.jsonl", io_lines());
        e.write("steward/stewards/rev/reviews/proj/empty.io.jsonl", "");
        let mut big = String::new();
        for i in 0..9000 {
            big += &format!(
                "{{\"role\": \"tool\", \"kind\": \"k\", \"text\": \"{}{i}\"}}\n",
                "ç".repeat(40)
            );
        }
        e.write("steward/stewards/rev/reviews/proj/big.io.jsonl", &big);
        let abs = format!("path={}", enc(&format!("{r}/proj/a.io.jsonl")));
        let qs = vec![
            "steward=rev".to_string(),
            "steward=rev&path=%00".to_string(),
            "steward=rev&path=proj/a.io.jsonl".to_string(),
            "steward=rev&path=proj/a.md".to_string(),
            "steward=rev&path=proj/a.txt".to_string(),
            "steward=rev&path=proj/yok.io.jsonl".to_string(),
            "steward=rev&path=proj/a.io.jsonl&offset=100".to_string(),
            "steward=rev&path=proj/a.io.jsonl&offset=-1".to_string(),
            "steward=rev&path=proj/a.io.jsonl&offset=99999999".to_string(),
            "steward=rev&path=proj/a.io.jsonl&offset=abc".to_string(),
            "steward=rev&path=proj/a.io.jsonl&offset=%201_0%20".to_string(),
            "steward=rev&path=proj/a.io.jsonl&offset=99999999999999999999999999".to_string(),
            "steward=rev&path=proj/empty.io.jsonl".to_string(),
            "steward=rev&path=proj/big.io.jsonl".to_string(),
            "steward=rev&path=proj/big.io.jsonl&offset=4000000".to_string(),
            "steward=rev&path=proj/big.io.jsonl&offset=12345".to_string(),
            "steward=rev&path=..%2Fx.io.jsonl".to_string(),
            "steward=rev&path=.io.jsonl".to_string(),
            format!("steward=rev&{abs}"),
            "steward=iso&path=proj/a.io.jsonl".to_string(),
        ];
        let q: Vec<&str> = qs.iter().map(String::as_str).collect();
        let out = assert_same(&e, b, ReviewIo, &q);
        assert!(out[2].contains("\"kind\": \"raw\""), "{}", out[2]);
    }
}

#[test]
fn io_passes_to_python() {
    let e = env(Backend::Files);
    setup(&e);
    let io = "steward/stewards/rev/reviews/proj/p.io.jsonl";
    for line in [
        "{\"x\": NaN}",
        "{\"s\": \"\\ud800\"}",
        "{\"n\": 123456789012345678901234567890}",
        "{\"n\": 1e400}",
        "{\"a\": \"\u{2028}\"}",
        "{\"a\": 1}\r",
    ] {
        e.write(io, format!("{{\"ok\": 1}}\n{line}\n"));
        assert_eq!(
            rust(
                &e,
                Backend::Files,
                ReviewIo,
                "steward=rev&path=proj/p.io.jsonl"
            ),
            None,
            "{line:?}"
        );
    }
    // Python'un da reddettiği satır ham olay olur (Rust cevaplar)
    e.write(io, "{\"ok\": 1}\n{bozuk\n");
    assert!(rust(
        &e,
        Backend::Files,
        ReviewIo,
        "steward=rev&path=proj/p.io.jsonl"
    )
    .is_some());
}
