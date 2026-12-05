//! `review/findings` ve `review/models`: gerçek `web_steward.http_get` ile bayt bayt parite ve "Python'a bırak" durumları.
mod common;
use common::*;
use cops_ep_steward::Endpoint::{ReviewFindings, ReviewModels};
use cops_state::Backend;

const SETTINGS: &str = r#"{"stewards": {"iso": {}, "rev": {"role": "reviewer", "review_excluded": " z/model, a/model ,z/model,, "}, "bos": {"role": "reviewer"}}}"#;

const FINDINGS: &str = r#"{
 "f3": {"project": "b", "review_file": "r.md", "ref": 2, "state": "new", "title": "ğ   😀", "id": "eski"},
 "f1": {"project": "a", "review_file": "z.md", "ref": 10, "state": "verified", "x": [1.5, null]},
 "f2": {"project": "a", "review_file": "z.md", "ref": 2, "state": "new"},
 "f4": {"title": "alanlar yok"},
 "f5": 5,
 "f6": {"project": 5, "review_file": true, "ref": "R1", "state": "new"}
}"#;

fn history(now: f64) -> String {
    let mut runs = Vec::new();
    let mut add = |pair: &str, status: &str, at: String| {
        runs.push(format!(
            r#"{{"pair": "{pair}", "status": "{status}", "at": {at}}}"#
        ));
    };
    let recent = format!("{}", now - 3600.0);
    for i in 0..8 {
        add(
            "p|m/kotu",
            if i < 7 { "error" } else { "done" },
            recent.clone(),
        );
        add("q|m/iyi", "done", recent.clone());
    }
    for _ in 0..6 {
        add("p|a/model", "error", recent.clone());
        add("p|a|b", "partial", format!("\"{recent}\""));
    }
    add("p|m/kota", "limit", recent.clone());
    add("p|m/eski", "error", format!("{}", now - 30.0 * 86400.0));
    add("cizgisiz", "error", recent.clone());
    add("p|m/sayisiz", "model_fallback", "\"x\"".into());
    runs.push("5".into());
    runs.push(r#"{"status": "done"}"#.into());
    format!(
        r#"{{"version": 1, "pairs": {{"p|claude/x": {{"started_at": "bozuk"}}}}, "runs": [{}]}}"#,
        runs.join(",")
    )
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

const QUERIES: [&str; 8] = [
    "steward=rev",
    "steward=bos",
    "steward=iso",
    "",
    "steward=default",
    "steward=rev&project=a",
    "steward=rev&project=%20a%20&state=new",
    "steward=rev&project=5",
];

#[test]
fn parity_all_backends() {
    for b in BACKENDS {
        let e = env(b);
        e.write("settings.json", SETTINGS);
        // depo yok
        assert_same(&e, b, ReviewFindings, &QUERIES);
        assert_same(&e, b, ReviewModels, &QUERIES[..5]);
        let e = env(b);
        e.write("settings.json", SETTINGS);
        e.write("steward/stewards/rev/findings.json", FINDINGS);
        e.write("steward/stewards/rev/review_history.json", history(now()));
        e.write("steward/stewards/bos/findings.json", "[1]");
        e.write("steward/stewards/bos/review_history.json", r#"{"runs": 5}"#);
        let out = assert_same(&e, b, ReviewFindings, &QUERIES);
        assert!(out[0].contains("\"id\": \"f2\""), "{}", out[0]);
        let out = assert_same(&e, b, ReviewModels, &QUERIES[..5]);
        assert!(out[0].contains("m/kotu"), "{}", out[0]);
        assert!(out[0].contains("ba\\u015far\\u0131l\\u0131"), "{}", out[0]);
        assert!(
            out[2].contains("steward iso is not a reviewer"),
            "{}",
            out[2]
        );
    }
}

#[test]
fn db_truth() {
    let e = Env::new();
    py_db(
        &e,
        "st.set_doc('steward/stewards/rev/findings', {'dbden': {'project': 'db'}})",
    );
    e.write("settings.json", SETTINGS);
    e.write(
        "steward/stewards/rev/findings.json",
        r#"{"dosyadan": {"project": "dosya"}}"#,
    );
    let out = assert_same(&e, Backend::Db, ReviewFindings, &["steward=rev"]);
    assert!(out[0].contains("dbden"), "{}", out[0]);
}

#[test]
fn passes_to_python() {
    let e = env(Backend::Files);
    e.write("settings.json", SETTINGS);
    let findings = "steward/stewards/rev/findings.json";
    let hist = "steward/stewards/rev/review_history.json";
    let q = "steward=rev";
    for bad in [
        "{yarim",
        r#"{"a": {"project": {"x": 1}}}"#,
        r#"{"a": {"ref": 1.5}}"#,
        r#"{"a": {"line": NaN}}"#,
        r#"{"a": {"title": "\ud800"}}"#,
    ] {
        e.write(findings, bad);
        assert_eq!(rust(&e, Backend::Files, ReviewFindings, q), None, "{bad}");
    }
    e.write(findings, b"\xff");
    assert_eq!(rust(&e, Backend::Files, ReviewFindings, q), None);
    for bad in [
        "{yarim",
        r#"{"runs": [{"pair": 5}]}"#,
        r#"{"runs": [{"pair": "a|b", "status": ["x"]}]}"#,
    ] {
        e.write(hist, bad);
        assert_eq!(rust(&e, Backend::Files, ReviewModels, q), None, "{bad}");
    }
    assert_eq!(rust(&e, Backend::Files, ReviewModels, "steward=yok"), None);
}
