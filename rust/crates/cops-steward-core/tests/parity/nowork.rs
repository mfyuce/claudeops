//! C8a nowork paritesi: `fixtures/c8a/steward_nowork.*.jsonl.gz` (`parity/c8a_nowork.py` GERÇEK Python'dan üretir:
//! elle kenar durumları, `test_steward_nowork` sahneleri, tohumlu rastgele sahneler, state'i taşıyan çok tick'li zincirler).
use crate::harness::{by_name, run_c8a, Case};
use crate::idle::Owned;
use crate::keepwarm::with_open_work;
use cops_steward_core::cards::BadValue;
use cops_steward_core::idle::TextOf;
use cops_steward_core::nowork::*;
use cops_steward_core::types::{Action, Config, Project, SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};

type Doc = Map<String, Value>;

/// Python'da `ctx=None` = boş bağlam.
fn ctx_of(c: &Case) -> NoWorkCtx {
    c.opt("ctx").unwrap_or_default()
}

/// `Ok` değeri ya da (Python da istisna attıysa) kaydedilen hata; sınıf/ileti karşılaştırılmaz.
pub fn outcome<T>(c: &Case, got: Result<T, BadValue>, ok: impl FnOnce(T) -> Value) -> Value {
    match got {
        Ok(x) => ok(x),
        Err(e) if c.ret.get("__error__").is_none() => panic!("hata: {e}"),
        Err(_) => c.ret.clone(),
    }
}

/// py: steward_nowork.plan_no_work_close
#[test]
fn plan_no_work_close_vectors() {
    run_c8a("steward_nowork.plan_no_work_close", |c| {
        let owned = Owned::new(c, "planned");
        let ctx = ctx_of(c);
        let got = with_open_work(c, |ow| plan_no_work_close(owned.input(), ow, &ctx));
        outcome(c, got, |p| serde_json::to_value(p).expect("plan"))
    });
}

/// py: steward_nowork.check_session
#[test]
fn check_session_vectors() {
    run_c8a("steward_nowork.check_session", |c| {
        let (v, proj): (SessionView, Option<Project>) = (c.arg("v"), c.opt("proj"));
        let (state, cfg): (Doc, Config) = (c.arg("state"), c.arg("cfg"));
        let (now, inactive): (f64, bool) = (c.arg("now"), c.or("inactive", false));
        let ctx = ctx_of(c);
        let got = with_open_work(c, |ow| check_session(&v, proj.as_ref(), &state, &cfg, now, ow, &ctx, inactive));
        outcome(c, got, |r| Value::Object(r.to_doc()))
    });
}

/// py: steward_nowork.plan_no_work_reopen
#[test]
fn plan_no_work_reopen_vectors() {
    run_c8a("steward_nowork.plan_no_work_reopen", |c| {
        let (projects, state): (IndexMap<String, Project>, Doc) = (c.arg("projects"), c.arg("state"));
        let ctx = ctx_of(c);
        let table = by_name(c, "todo_sha");
        let sha = |p: &str| table.as_ref().and_then(|t| t(p).as_str().map(str::to_string));
        let todo_sha: Option<TextOf<'_>> = if table.is_some() { Some(&sha) } else { None };
        let (cfg, world): (Option<Config>, Option<World>) = (c.opt("cfg"), c.opt("world"));
        let views: Vec<SessionView> = c.opt("views").unwrap_or_default();
        let actions: Vec<Action> = c.opt("actions").unwrap_or_default();
        let limits = cfg.as_ref().map(|cfg| ReopenLimits {
            cfg,
            views: &views,
            now: c.arg("now"),
            actions: &actions,
            world: world.as_ref(),
        });
        let got = plan_no_work_reopen(&projects, &state, &ctx, todo_sha, limits.as_ref());
        outcome(c, got, |a| serde_json::to_value(a).expect("eylemler"))
    });
}

/// py: steward_nowork.verified_is_stale
#[test]
fn verified_is_stale_vectors() {
    run_c8a("steward_nowork.verified_is_stale", |c| {
        let rec: Doc = c.arg("rec");
        json!(verified_is_stale(&rec, c.arg("now")))
    });
}

/// py: steward_nowork.verified_stuck_reason
#[test]
fn verified_stuck_reason_vectors() {
    run_c8a("steward_nowork.verified_stuck_reason", |c| {
        let rec: Doc = c.arg("rec");
        json!(verified_stuck_reason(c.arg("level"), &rec, c.arg("sensitive")))
    });
}

/// py: steward_nowork.NO_WORK_REASON, steward_nowork.EXEMPT_NAMES, steward_nowork.SESSION_ASK_MARKERS, steward_nowork.RUNNING_REVIEW, steward_nowork.VERIFIED_STALE_SECS
#[test]
fn nowork_constants_match_python() {
    run_c8a("steward_nowork.consts", |_| {
        json!({
            "NO_WORK_REASON": NO_WORK_REASON, "EXEMPT_NAMES": EXEMPT_NAMES, "SESSION_ASK_MARKERS": SESSION_ASK_MARKERS,
            "RUNNING_REVIEW": RUNNING_REVIEW, "VERIFIED_STALE_SECS": VERIFIED_STALE_SECS
        })
    });
}

/// Girdi state'i değişmez; bağlam `ctx` verilmezse Python'daki `ctx or {}` (boş kümeler).
#[test]
fn input_state_untouched_and_ctx_defaults_empty() {
    let ctx: NoWorkCtx = serde_json::from_value(json!({"errors": ["x"]})).expect("ctx");
    assert_eq!(ctx, NoWorkCtx::default());
    let state: Doc = serde_json::from_value(json!({"no_work_paused": {"p": {"sha": "a"}}})).expect("state");
    let before = state.clone();
    let projects: IndexMap<String, Project> =
        [("p".to_string(), Project { name: "p".into(), phase: "paused".into(), ..Project::default() })]
            .into_iter()
            .collect();
    let sha = |_: &str| Some("b".to_string());
    let acts = plan_no_work_reopen(&projects, &state, &ctx, Some(&sha), None).expect("reopen");
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0].payload["trigger"], "todo_changed");
    assert_eq!(state, before);
}
