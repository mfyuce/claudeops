//! C8a advance paritesi: `fixtures/c8a/steward_advance.*.jsonl.gz` (`parity/c8a_advance.py` GERÇEK Python'dan üretir:
//! elle kenar durumları, `test_steward_advance` sahneleri, gerçek TODO dosyalarıyla aday üretimi, tohumlu rastgele
//! sahneler ve GERÇEK `mark_sent` ile state'i taşıyan zincirler). Geri çağrılar Python'un yaptığı GERÇEK çağrılardan
//! kaydedilir (`todo_status` dahil); Rust'ın kayıtsız bir çağrı yapması test hatasıdır.
use crate::harness::{run_c8a, Case};
use crate::nowork::outcome;
use cops_steward_core::advance::*;
use cops_steward_core::types::{Action, Project, SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

type Doc = Map<String, Value>;
type Table = HashMap<String, Value>;

/// Kaydedilmiş geri çağrı sonucu (`null` = Python'da `or ""`).
fn recorded(t: &Table, name: &str, args: Value) -> String {
    let key = args.to_string();
    let v = t.get(&key).unwrap_or_else(|| panic!("kayıtsız çağrı: {name}{key}"));
    v.as_str().unwrap_or_default().to_string()
}

/// py: steward_advance.candidates
#[test]
fn candidates_vectors() {
    run_c8a("steward_advance.candidates", |c: &Case| {
        let data: Vec<Value> = c.arg("findings_by_sid");
        let (cwd, todo) = (c.callback("cwd_of").unwrap_or_default(), c.callback("todo_status").unwrap_or_default());
        let (remote, remote_todo) = (c.callback("remote_of"), c.callback("remote_todo_of"));
        let cwd_of = |p: &str| recorded(&cwd, "cwd_of", json!([p]));
        let todo_of = |p: &str, w: &str, f: &str| recorded(&todo, "todo_status", json!([p, w, f]));
        let remote_fn = |p: &str| recorded(remote.as_ref().expect("remote_of"), "remote_of", json!([p]));
        let remote_todo_fn =
            |p: &str, f: &str| recorded(remote_todo.as_ref().expect("remote_todo_of"), "remote_todo_of", json!([p, f]));
        let remote_of: Option<RemoteOf> = if remote.is_some() { Some(&remote_fn) } else { None };
        let remote_todo_of: Option<RemoteTodoOf> = if remote_todo.is_some() { Some(&remote_todo_fn) } else { None };
        json!(candidates(&data, &cwd_of, remote_of, remote_todo_of, &todo_of))
    });
}

/// py: steward_advance.plan_advance_deliveries
#[test]
fn plan_advance_deliveries_vectors() {
    run_c8a("steward_advance.plan_advance_deliveries", |c| {
        let (views, projects): (Vec<SessionView>, IndexMap<String, Project>) = (c.arg("views"), c.arg("projects"));
        let (cands, state, planned): (Vec<Doc>, Doc, Vec<Action>) = (c.arg("cands"), c.arg("state"), c.arg("planned"));
        let world: Option<World> = c.opt("world");
        let got = plan_advance_deliveries(
            &views,
            &projects,
            &cands,
            &state,
            c.arg("now"),
            &planned,
            world.as_ref(),
            c.or("limit", 1),
        );
        outcome(c, got, |p| serde_json::to_value(p).expect("plan"))
    });
}

/// py: steward_advance.build_advance_message, steward_advance._build_remote_message
#[test]
fn build_advance_message_vectors() {
    run_c8a("steward_advance.build_advance_message", |c| {
        let (rows, lang): (Vec<Doc>, String) = (c.arg("rows"), c.or("lang", "tr".to_string()));
        outcome(c, build_advance_message(&rows, &lang), |m| json!(m))
    });
}

/// py: steward_advance.is_sensitive
#[test]
fn is_sensitive_vectors() {
    run_c8a("steward_advance.is_sensitive", |c| {
        let rec: Doc = c.arg("rec");
        json!(is_sensitive(&rec, c.or("body", false)))
    });
}

/// py: steward_advance.body_sensitive
#[test]
fn body_sensitive_vectors() {
    run_c8a("steward_advance.body_sensitive", |c| json!(body_sensitive(&c.arg::<Doc>("rec"))));
}

/// py: steward_advance.todo_status_text
#[test]
fn todo_status_text_vectors() {
    run_c8a("steward_advance.todo_status_text", |c| json!(todo_status_text(&c.str("text"), &c.str("fid"))));
}

/// py: steward_advance.BATCH_MAX, steward_advance.RESEND_SECONDS, steward_advance.SEND_MAX, steward_advance.SEND_MAX_REMOTE, steward_advance.BODY_MAX, steward_advance.SENT_KEEP, steward_advance.TODO_MAX_BYTES, steward_advance._SEV, steward_advance._SENSITIVE_RE
#[test]
fn advance_constants_match_python() {
    run_c8a("steward_advance.consts", |_| {
        let sev: Doc = SEV.iter().map(|&(k, r)| (k.to_string(), json!(r))).collect();
        json!({
            "BATCH_MAX": BATCH_MAX, "RESEND_SECONDS": RESEND_SECONDS, "SEND_MAX": SEND_MAX,
            "SEND_MAX_REMOTE": SEND_MAX_REMOTE, "BODY_MAX": BODY_MAX, "SENT_KEEP": SENT_KEEP,
            "TODO_MAX_BYTES": TODO_MAX_BYTES, "_SEV": sev, "_SENSITIVE_RE": SENSITIVE_RE, "_SENSITIVE_RE.ignorecase": true
        })
    });
}

/// Girdi state'i değişmez; yalnız `last_directive_at` yazılır, teslim yoksa state aynen döner.
#[test]
fn plan_keeps_input_state_and_writes_only_directive_time() {
    let cand: Doc = serde_json::from_value(
        json!({"id": "f1", "project": "cli", "severity": "P1", "where": "a.py:1", "title": "t", "todo": "open"}),
    )
    .expect("aday");
    let projects: IndexMap<String, Project> =
        [("cli".to_string(), Project { name: "cli".into(), ..Project::default() })].into_iter().collect();
    let view: SessionView =
        serde_json::from_value(json!({"name": "cli", "running": true, "busy": false})).expect("view");
    let state: Doc = serde_json::from_value(json!({"x": 1, "last_directive_at": {"b": 2.0}})).expect("state");
    let before = state.clone();
    let cands = [cand];
    // Kayıt yokken `at` 0 sayılır (Python `float(rec.get("at") or 0)`): `now` `RESEND_SECONDS`ten küçükse bulgu bekler.
    const NOW: f64 = 1_800_000_000.0;
    let plan_at =
        |v: &[SessionView], now: f64| plan_advance_deliveries(v, &projects, &cands, &state, now, &[], None, 1);
    let (acts, st) = plan_at(std::slice::from_ref(&view), NOW).expect("plan");
    assert_eq!(state, before);
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0].payload["rows"][0]["id"], "f1");
    assert_eq!(st["last_directive_at"], json!({"b": 2.0, "cli": NOW}));
    let (none, same) = plan_at(&[], NOW).expect("plan");
    assert!(none.is_empty() && same == state);
    let (early, same) = plan_at(std::slice::from_ref(&view), RESEND_SECONDS as f64 - 1.0).expect("plan");
    assert!(early.is_empty() && same == state);
    assert_eq!(state, before);
}
