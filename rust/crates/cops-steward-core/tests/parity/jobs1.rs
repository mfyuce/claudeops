//! C8a jobs1 paritesi: `fixtures/c8a/steward_jobs.*.jsonl.gz` (`parity/c8a_jobs1.py` GERÇEK Python'dan üretir: elle
//! kenar durumları, `test_steward_jobs`/`test_steward_audit_p9`/`test_tmux_send_raw_semicolon` sahneleri, tohumlu
//! rastgele sahneler ve GERÇEK `save_record`/`update_records`/`mark_delivered`/`mark_attempt` ile kayıtları tick'ten
//! tick'e taşıyan zincirler).
use crate::harness::{run_c8a, Case};
use crate::nowork::outcome;
use cops_steward_core::jobs::*;
use cops_steward_core::types::{Action, Project, SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};

type Doc = Map<String, Value>;

/// py: steward_jobs.find_job
#[test]
fn find_job_vectors() {
    run_c8a("steward_jobs.find_job", |c: &Case| {
        let (jobs, id): (Vec<Doc>, Value) = (c.arg("jobs"), c.arg("job_id"));
        let service: String = c.or("service", String::new());
        json!(find_job(&jobs, &id, &service))
    });
}

/// py: steward_jobs.is_open
#[test]
fn is_open_vectors() {
    run_c8a("steward_jobs.is_open", |c| json!(is_open(&c.arg::<Doc>("job"))));
}

/// py: steward_jobs.is_known_state
#[test]
fn is_known_state_vectors() {
    run_c8a("steward_jobs.is_known_state", |c| json!(is_known_state(&c.arg::<Value>("state"))));
}

/// py: steward_jobs.new_record
#[test]
fn new_record_vectors() {
    run_c8a("steward_jobs.new_record", |c| {
        let id: Value = c.arg("remote_id");
        let (service, project, kind) = (c.str("service"), c.str("project"), c.str("kind"));
        let (state, key) = (c.str("state"), c.str("idem_key"));
        json!(new_record(&service, &id, &project, &kind, &state, &key, c.arg("now")))
    });
}

/// py: steward_jobs.job_view
#[test]
fn job_view_vectors() {
    run_c8a("steward_jobs.job_view", |c| json!(job_view(&c.arg::<Doc>("j"))));
}

/// py: steward_jobs._approval_state
#[test]
fn approval_state_vectors() {
    run_c8a("steward_jobs._approval_state", |c| json!(approval_state(&c.arg::<Doc>("remote"))));
}

/// py: steward_jobs.apply_remote
#[test]
fn apply_remote_vectors() {
    run_c8a("steward_jobs.apply_remote", |c| {
        let (rec, remote): (Doc, Doc) = (c.arg("rec"), c.arg("remote"));
        json!(apply_remote(&rec, &remote, c.arg("now")))
    });
}

/// py: steward_jobs.requester_mismatch
#[test]
fn requester_mismatch_vectors() {
    run_c8a("steward_jobs.requester_mismatch", |c| {
        let (rec, remote): (Doc, Doc) = (c.arg("rec"), c.arg("remote"));
        json!(requester_mismatch(&rec, &remote))
    });
}

/// py: steward_jobs.pending_stage
#[test]
fn pending_stage_vectors() {
    run_c8a("steward_jobs.pending_stage", |c| outcome(c, pending_stage(&c.arg::<Doc>("job")), |s| json!(s)));
}

/// py: steward_jobs.plan_job_deliveries
#[test]
fn plan_job_deliveries_vectors() {
    run_c8a("steward_jobs.plan_job_deliveries", |c| {
        let (views, projects): (Vec<SessionView>, IndexMap<String, Project>) = (c.arg("views"), c.arg("projects"));
        let (jobs, state, planned): (Vec<Doc>, Doc, Vec<Action>) = (c.arg("jobs"), c.arg("state"), c.arg("planned"));
        let world: Option<World> = c.opt("world");
        let got = plan_job_deliveries(
            &views,
            &projects,
            &jobs,
            &planned,
            &state,
            c.arg("now"),
            world.as_ref(),
            c.or("limit", 3),
        );
        outcome(c, got, |p| serde_json::to_value(p).expect("plan"))
    });
}

/// py: steward_jobs.build_job_message
#[test]
fn build_job_message_vectors() {
    run_c8a("steward_jobs.build_job_message", |c| {
        let (job, stage, lang): (Doc, String, String) = (c.arg("job"), c.str("stage"), c.or("lang", "tr".to_string()));
        outcome(c, build_job_message(&job, &stage, &lang), |m| json!(m))
    });
}

/// py: steward_jobs.job_interval
#[test]
fn job_interval_vectors() {
    run_c8a("steward_jobs.job_interval", |c| json!(job_interval(&c.arg::<Doc>("j"))));
}

/// py: steward_jobs.due_jobs
#[test]
fn due_jobs_vectors() {
    run_c8a("steward_jobs.due_jobs", |c| {
        let jobs: Vec<Doc> = c.arg("jobs");
        let got = due_jobs(&jobs, c.arg("now"), c.opt("interval"), c.or("force", false));
        outcome(c, got, |d| json!(d))
    });
}

/// py: steward_jobs.OPEN_STATES, steward_jobs.RETRYABLE_STATES, steward_jobs.TERMINAL_STATES, steward_jobs.JOB_POLL_SECONDS, steward_jobs.JOB_POLL_FAST_SECONDS, steward_jobs.POLL_MAX_PER_RUN, steward_jobs.HTTP_TIMEOUT, steward_jobs.SUBMIT_TIMEOUT, steward_jobs.SUMMARY_CHARS, steward_jobs.ERROR_CHARS, steward_jobs.MAX_FILES, steward_jobs.BACKOFF_BASE, steward_jobs.BACKOFF_MAX, steward_jobs.DELIVER_MAX_ATTEMPTS, steward_jobs.DEFAULT_SERVICE
#[test]
fn jobs_constants_match_python() {
    run_c8a("steward_jobs.consts", |_| {
        json!({
            "OPEN_STATES": OPEN_STATES, "RETRYABLE_STATES": RETRYABLE_STATES, "TERMINAL_STATES": TERMINAL_STATES,
            "JOB_POLL_SECONDS": JOB_POLL_SECONDS, "JOB_POLL_FAST_SECONDS": JOB_POLL_FAST_SECONDS,
            "POLL_MAX_PER_RUN": POLL_MAX_PER_RUN, "HTTP_TIMEOUT": HTTP_TIMEOUT, "SUBMIT_TIMEOUT": SUBMIT_TIMEOUT,
            "SUMMARY_CHARS": SUMMARY_CHARS, "ERROR_CHARS": ERROR_CHARS, "MAX_FILES": MAX_FILES,
            "BACKOFF_BASE": BACKOFF_BASE, "BACKOFF_MAX": BACKOFF_MAX, "DELIVER_MAX_ATTEMPTS": DELIVER_MAX_ATTEMPTS,
            "DEFAULT_SERVICE": DEFAULT_SERVICE
        })
    });
}

fn d(v: Value) -> Doc {
    serde_json::from_value(v).expect("nesne")
}

/// Girdi state'i değişmez; yalnız `last_directive_at` yazılır, teslim yoksa state aynen döner; `limit <= 0`da bozuk
/// kayıt hiç okunmaz (Python'da sıralama üreteci çekilmez).
#[test]
fn plan_keeps_input_state_and_is_lazy() {
    let job = d(json!({"id": 7, "service": "varaka", "project": "mkt", "state": "done"}));
    let broken = d(json!({"id": 8, "project": "mkt", "created_at": [1]}));
    let projects: IndexMap<String, Project> =
        [("mkt".to_string(), Project { name: "mkt".into(), ..Project::default() })].into_iter().collect();
    let view: SessionView =
        serde_json::from_value(json!({"name": "mkt", "running": true, "busy": false})).expect("view");
    let state = d(json!({"x": 1, "last_directive_at": {"b": 2.0}}));
    let before = state.clone();
    let views = std::slice::from_ref(&view);
    let plan = |jobs: &[Doc], limit| plan_job_deliveries(views, &projects, jobs, &[], &state, 50.0, None, limit);
    let (acts, st) = plan(std::slice::from_ref(&job), 3).expect("plan");
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0].payload, d(json!({"job_id": 7, "service": "varaka", "stage": "result"})));
    assert_eq!(st["last_directive_at"], json!({"b": 2.0, "mkt": 50.0}));
    assert_eq!(state, before);
    let both = [job, broken];
    assert!(plan(&both, 3).is_err()); // sıralama anahtarı `float([1])`: TypeError
    let (none, same) = plan(&both, 0).expect("limit 0");
    assert!(none.is_empty() && same == state);
}
