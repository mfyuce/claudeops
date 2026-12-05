//! `log` ve `quota`: gerçek `web_steward.http_get` ile bayt bayt parite (files/dual/db) ve "Python'a bırak" durumları.
mod common;
use common::*;
use cops_ep_steward::Endpoint::{Log, Quota};
use cops_state::Backend;

const SETTINGS: &str = r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer"}, "Bad": {}}, "steward_quota": {"mode": "manual", "manual_limit": 97, "x": [1.5, 1e-7, "ç😀"], "nan": NaN}}"#;

#[test]
fn log_parity() {
    for b in BACKENDS {
        let e = env(b);
        e.write("settings.json", SETTINGS);
        // dosya yok
        assert_same(&e, b, Log, &["", "steward=iso"]);
        let mut log = Vec::new();
        for i in 0..60 {
            log.extend_from_slice(
                format!("{{\"ts\": \"t{i}\", \"event\": \"e\", \"n\": {i}.50, \"s\": \"ğ\u{2028}\u{85}\x7f\"}}\n")
                    .as_bytes(),
            );
        }
        log.extend_from_slice(b"\n   \n[1, 2]\n5\n\"x\"\n{\"a\": \"\xff\"}\n{\"crlf\": 1}\r\n{\"cr\": 2}\r{\"dup\": 1, \"dup\": 2, \"inf\": -Infinity}\n{\"son\": true}");
        e.write("steward/log.jsonl", &log);
        e.write("steward/stewards/iso/log.jsonl", "{\"iso\": 1}\n");
        let out = assert_same(
            &e,
            b,
            Log,
            &[
                "",
                "n=3",
                "n=0",
                "n=-5",
                "n=9999999999999999999999",
                "n=abc",
                "n=%201_0%20",
                "n=12&n=3",
                "n=&n=4",
                "steward=default&n=2",
                "steward=",
                "steward=iso",
                "steward=%20iso%20",
                "steward=rev",
            ],
        );
        assert!(out[0].contains("\"son\": true"), "{}", out[0]);
        assert!(out[11].contains("iso"), "{}", out[11]);
    }
}

#[test]
fn log_passes_to_python() {
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    for q in ["steward=yok", "steward=Bad", "steward=%20", "steward=../x"] {
        assert_eq!(rust(&e, Backend::Files, Log, q), None, "{q}");
    }
    for line in [
        "{yarim",
        "{\"s\": \"\\ud800\"}",
        "{\"big\": 123456789012345678901234567890}",
    ] {
        e.write("steward/log.jsonl", format!("{{\"a\": 1}}\n{line}\n"));
        assert_eq!(rust(&e, Backend::Files, Log, ""), None, "{line}");
        // sorunlu satır pencerenin dışındaysa Rust cevaplar
        e.write("steward/log.jsonl", format!("{line}\n{{\"a\": 1}}\n"));
        assert_same(&e, Backend::Files, Log, &["n=1"]);
    }
    // bozuk ayar: özel kimlik çözülemez; default ayara bakmaz
    e.write("settings.json", "{bozuk");
    assert_eq!(rust(&e, Backend::Files, Log, "steward=iso"), None);
    assert!(rust(&e, Backend::Files, Log, "n=1").is_some());
}

#[test]
fn quota_parity() {
    for b in BACKENDS {
        let e = env(b);
        // ayar ve durum yok
        assert_same(&e, b, Quota, &[""]);
        e.write("settings.json", SETTINGS);
        e.write("steward/quota.json", r#"[1]"#);
        assert_same(&e, b, Quota, &[""]);
        let e = env(b);
        e.write("settings.json", SETTINGS);
        e.write(
            "steward/quota.json",
            r#"{"usage": {"week": 47.0, "at": 1796000000.123456}, "decision": "ok", "t": "ğ"}"#,
        );
        let out = assert_same(&e, b, Quota, &["", "steward=yok"]);
        assert!(out[0].contains("\"decision\": \"ok\""), "{}", out[0]);
        e.write("settings.json", r#"{"steward_quota": 5}"#);
        assert_same(&e, b, Quota, &[""]);
    }
}

#[test]
fn quota_db_truth_and_passes() {
    // db kipi: DB'deki değer aynadan farklıysa DB
    let e = Env::new();
    py_db(&e, "st.set_doc('steward/quota', {'kaynak': 'db'})");
    e.write("steward/quota.json", r#"{"kaynak": "dosya"}"#);
    let out = assert_same(&e, Backend::Db, Quota, &[""]);
    assert!(out[0].contains("\"db\""), "{}", out[0]);
    // dual + bozuk ayna: Python yoluna
    e.write("steward/quota.json", "{yarim");
    assert_eq!(rust(&e, Backend::Dual, Quota, ""), None);
    let e = env(Backend::Files);
    e.write("steward/quota.json", "{yarim");
    assert_eq!(rust(&e, Backend::Files, Quota, ""), None);
    e.write("steward/quota.json", "{}");
    e.write("settings.json", "[1]");
    assert_eq!(rust(&e, Backend::Files, Quota, ""), None);
}
