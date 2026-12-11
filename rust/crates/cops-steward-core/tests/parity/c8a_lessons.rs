//! C8a lessons paritesi: `fixtures/c8a/steward_lessons.*.jsonl.gz` (`parity/c8a_lessons.py` GERÇEK Python'dan üretir:
//! elle kenar durumları, `test_steward_lessons` sahneleri, tohumlu rastgele ders/state/oturum sahneleri). Dosya adı
//! `c8a_lessons`: `lessons.rs` adı `docs/rust-lessons-from-python.md` güvence testlerinindir.
use crate::harness::{as_set, run_c8a, Case};
use crate::nowork::outcome;
use cops_steward_core::lessons::*;
use cops_steward_core::types::{Action, Project, SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};

type Doc = Map<String, Value>;

fn lessons_of(c: &Case) -> Vec<Lesson> {
    c.arg("lessons")
}

/// py: steward_lessons.target_project
#[test]
fn target_project_vectors() {
    run_c8a("steward_lessons.target_project", |c| json!(target_project(&c.arg::<Value>("value"))));
}

/// py: steward_lessons.line_hash
#[test]
fn line_hash_vectors() {
    run_c8a("steward_lessons.line_hash", |c| json!(line_hash(&c.str("line"))));
}

/// py: steward_lessons.signature
#[test]
fn signature_vectors() {
    run_c8a("steward_lessons.signature", |c| json!(signature(&c.str("line"))));
}

/// py: steward_lessons.duplicate_ids
#[test]
fn duplicate_ids_vectors() {
    run_c8a("steward_lessons.duplicate_ids", |c| as_set(c, duplicate_ids(&lessons_of(c))));
}

/// Dosya baytları (yoksa / dizinse `null`) çağıranın yapacağı gibi `from_utf8_lossy` ile okunur.
///
/// py: steward_lessons.read_lessons
#[test]
fn read_lessons_vectors() {
    run_c8a("steward_lessons.read_lessons", |c| {
        let files: Vec<Option<Vec<u8>>> = c.arg("files");
        let texts: Vec<Option<String>> =
            files.iter().map(|f| f.as_ref().map(|b| String::from_utf8_lossy(b).into_owned())).collect();
        let refs: Vec<Option<&str>> = texts.iter().map(Option::as_deref).collect();
        json!(read_lessons(&refs))
    });
}

/// py: steward_lessons.prune_lessons
#[test]
fn prune_lessons_vectors() {
    run_c8a("steward_lessons.prune_lessons", |c| json!(prune_lessons(&c.str("text"), c.or("keep", FILE_MAX))));
}

/// py: steward_lessons.pending
#[test]
fn pending_vectors() {
    run_c8a("steward_lessons.pending", |c| {
        let state: Doc = c.arg("state");
        outcome(c, pending(&lessons_of(c), &state), |p| json!(p))
    });
}

/// py: steward_lessons.plan_lesson_deliveries
#[test]
fn plan_lesson_deliveries_vectors() {
    run_c8a("steward_lessons.plan_lesson_deliveries", |c| {
        let (views, projects): (Vec<SessionView>, IndexMap<String, Project>) = (c.arg("views"), c.arg("projects"));
        let (state, planned): (Doc, Vec<Action>) = (c.arg("state"), c.arg("planned"));
        let world: Option<World> = c.opt("world");
        let (now, project): (f64, String) = (c.arg("now"), c.str("project"));
        let got =
            plan_lesson_deliveries(&views, &projects, &lessons_of(c), &state, now, &project, &planned, world.as_ref());
        outcome(c, got, |p| serde_json::to_value(p).expect("plan"))
    });
}

/// py: steward_lessons.build_lesson_message
#[test]
fn build_lesson_message_vectors() {
    run_c8a("steward_lessons.build_lesson_message", |c| {
        let (lines, lang): (Vec<String>, String) = (c.arg("lines"), c.or("lang", "tr".to_string()));
        let ids: Option<Vec<String>> = c.opt("ids");
        json!(build_lesson_message(&lines, &lang, ids.as_deref()))
    });
}

/// py: steward_lessons.parse_ack
#[test]
fn parse_ack_vectors() {
    run_c8a("steward_lessons.parse_ack", |c| json!(parse_ack(&c.str("text"))));
}

/// py: steward_lessons.lesson_rows
#[test]
fn lesson_rows_vectors() {
    run_c8a("steward_lessons.lesson_rows", |c| {
        let states: Vec<Doc> = c.arg("states");
        outcome(c, lesson_rows(&lessons_of(c), &states, c.arg("now")), |r| json!(r))
    });
}

/// py: steward_lessons.LESSONS_FILE, steward_lessons.AUTO_TAG, steward_lessons.SENT_MAX, steward_lessons.BATCH_MAX, steward_lessons.FAIL_MAX, steward_lessons.LINE_CHARS, steward_lessons.FILE_MAX, steward_lessons.ACK_STATUSES, steward_lessons.DONE_MAX, steward_lessons.STALE_HOURS, steward_lessons._SIG_TS_RE, steward_lessons._SIG_PROJECT_RE
#[test]
fn lessons_constants_match_python() {
    run_c8a("steward_lessons.consts", |_| {
        json!({
            "LESSONS_FILE": LESSONS_FILE, "AUTO_TAG": AUTO_TAG, "SENT_MAX": SENT_MAX, "BATCH_MAX": BATCH_MAX,
            "FAIL_MAX": FAIL_MAX, "LINE_CHARS": LINE_CHARS, "FILE_MAX": FILE_MAX, "ACK_STATUSES": ACK_STATUSES,
            "DONE_MAX": DONE_MAX, "STALE_HOURS": STALE_HOURS, "_SIG_TS_RE": SIG_TS_RE, "_SIG_PROJECT_RE": SIG_PROJECT_RE
        })
    });
}

/// Girdi state'i değişmez; yalnız `last_directive_at` yazılır ve eylem yokken state aynen döner.
#[test]
fn plan_keeps_input_state_and_writes_only_directive_time() {
    let line = format!("{AUTO_TAG}ders");
    let lessons = vec![(line_hash(&line), line)];
    let projects: IndexMap<String, Project> =
        [("cli".to_string(), Project { name: "cli".into(), ..Project::default() })].into_iter().collect();
    let view: SessionView =
        serde_json::from_value(json!({"name": "cli", "running": true, "busy": false})).expect("view");
    let state: Doc = serde_json::from_value(json!({"x": 1, "last_directive_at": {"b": 2.0}})).expect("state");
    let before = state.clone();
    let plan = |v: &[SessionView]| plan_lesson_deliveries(v, &projects, &lessons, &state, 7.0, "cli", &[], None);
    let (acts, st) = plan(std::slice::from_ref(&view)).expect("plan");
    assert_eq!(state, before);
    assert_eq!(acts.len(), 1);
    assert_eq!(st["last_directive_at"], json!({"b": 2.0, "cli": 7.0}));
    assert_eq!(st["x"], json!(1));
    let (none, same) = plan(&[]).expect("plan");
    assert!(none.is_empty() && same == state);
}
