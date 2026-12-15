//! W93 `POST /api/snapshot/list` gövdesi ↔ Python `snapshot.list_snapshots` (aynı `snapshots.json`, dosya kipi; Python
//! istisna verirse Rust `None` = isteği Python'a bırakır). Rust diske yazmaz.
mod common;
use common::Env;
use cops_ep_state::pyjson;
use cops_ep_status::snaplist;
use cops_state::{Backend, Json};

const PY: &str = r#"
import json
from claudeops import snapshot
try:
    print(json.dumps({"ok": True, "snapshots": snapshot.list_snapshots()}))
except Exception as e:
    print("RAISED " + type(e).__name__)
"#;

fn check(name: &str, raw: Option<&str>, legacy: Option<&str>) {
    let e = Env::new();
    if let Some(r) = raw {
        e.write("snapshots.json", r);
    }
    if let Some(l) = legacy {
        e.write("last_snapshot.json", l);
    }
    let out = e.py("files", PY);
    let docs = e.ro(Backend::Files);
    let mine = snaplist::body(&docs, 1.0e9);
    if out.starts_with("RAISED") {
        assert!(mine.is_none(), "{name}: Python düştü, Rust cevapladı");
        return;
    }
    let want = Json::parse(out.trim()).unwrap();
    let got = mine.unwrap_or_else(|| panic!("{name}: Rust None döndü, Python {out}"));
    assert_eq!(pyjson::dumps(&got), pyjson::dumps(&want), "{name}");
}

#[test]
fn list_matches_python() {
    let m = |h: &str, n: &str| format!(r#"{{"host":"{h}","name":"{n}"}}"#);
    let doc = format!(
        r#"[
 {{"saved_at": 1700000000.25, "kind": "manual", "sessions": [{{"name":"a"}},{{"name":"b"}}], "mirrors": [{}, {}, {}, 5, {{"host":"","name":"x"}}]}},
 {{"saved_at": 1700000100.5, "kind": "closing", "sessions": []}},
 {{"saved_at": 1700000200, "sessions": [{{"name":"c"}}], "mirrors": [{{"host":" h ","name":" n "}}]}},
 7, "x", null,
 {{"saved_at": null, "kind": null, "sessions": null, "mirrors": "abc"}},
 {{"saved_at": 1.5, "kind": "manual", "sessions": "abc", "mirrors": {{"a": 1}}}},
 {{"kind": "çş", "sessions": {{"k": 1, "l": 2}}}},
 {{"saved_at": 3, "sessions": 0}}
]"#,
        m("h", "n"),
        m("h", "n"),
        m("g", "z")
    );
    check("karma", Some(&doc), None);
    check("bos liste", Some("[]"), None);
    check("dosya yok", None, None);
    check("bozuk", Some("{bozuk"), None);
    check("liste degil", Some(r#"{"a":1}"#), None);
    check(
        "sessions sayi",
        Some(r#"[{"saved_at":1,"sessions":5}]"#),
        None,
    );
    check(
        "sessions true",
        Some(r#"[{"saved_at":1,"sessions":true}]"#),
        None,
    );
    check(
        "legacy goc",
        None,
        Some(r#"{"saved_at": 1234.5, "sessions": [{"name":"q"}]}"#),
    );
    check("legacy bozuk", None, Some("[1]"));
    check(
        "bozuk dosya legacy diriltmez",
        Some("zz"),
        Some(r#"{"saved_at":1,"sessions":[]}"#),
    );
}

#[test]
fn rust_never_writes() {
    let e = Env::new();
    e.write("snapshots.json", "[]");
    let docs = e.ro(Backend::Files);
    let before = std::fs::read_dir(&e.state).unwrap().count();
    let _ = snaplist::body(&docs, 1.0);
    assert_eq!(std::fs::read_dir(&e.state).unwrap().count(), before);
}
