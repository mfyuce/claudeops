//! C8a keepwarm paritesi: `fixtures/c8a/steward_keepwarm.*.jsonl.gz` (`parity/c8a_keepwarm.py` GERÇEK Python'dan
//! üretir: elle kenar durumları, tohumlu rastgele sahneler, Python testlerinin çok tick'li zincirleri).
use crate::harness::{by_name, run_c8a, Case};
use crate::idle::Owned;
use cops_steward_core::cards::BadValue;
use cops_steward_core::idle::IdlePlan;
use cops_steward_core::keepwarm::*;
use cops_steward_core::tour::OpenWork;
use cops_steward_core::types::{Project, SessionView};
use serde_json::{json, Value};

/// `open_work` geri çağrısı: tablo yoksa Python'daki `None`.
pub fn with_open_work<R>(c: &Case, f: impl FnOnce(Option<OpenWork<'_>>) -> R) -> R {
    let table = by_name(c, "open_work");
    let open_work = |p: &str| table.as_ref().and_then(|t| t(p).as_i64());
    let ow: Option<OpenWork<'_>> = if table.is_some() { Some(&open_work) } else { None };
    f(ow)
}

fn names(c: &Case, arg: &str) -> Vec<String> {
    c.opt(arg).unwrap_or_default()
}

fn plan_value(c: &Case, got: Result<IdlePlan, BadValue>) -> Value {
    match got {
        Ok(p) => serde_json::to_value(p).expect("plan"),
        Err(e) if c.ret.get("__error__").is_none() => panic!("hata: {e}"),
        Err(_) => c.ret.clone(), // Python istisnası: Rust `Err` yeterli (sınıf/ileti karşılaştırılmaz)
    }
}

/// py: steward_keepwarm.plan_keepwarm
#[test]
fn plan_keepwarm_vectors() {
    run_c8a("steward_keepwarm.plan_keepwarm", |c| {
        let owned = Owned::new(c, "planned");
        let (owners, pending) = (names(c, "owner_projects"), names(c, "answer_pending"));
        let got = with_open_work(c, |ow| plan_keepwarm(owned.input(), ow, &owners, &pending));
        plan_value(c, got)
    });
}

/// py: steward_keepwarm._skip_reason
#[test]
fn p_skip_reason_vectors() {
    run_c8a("steward_keepwarm._skip_reason", |c| {
        json!(skip_reason(&c.arg("v"), &c.arg("projects"), &c.arg("cfg"), c.arg("now")))
    });
}

/// py: steward_keepwarm._waits_on_owner
#[test]
fn p_waits_on_owner_vectors() {
    run_c8a("steward_keepwarm._waits_on_owner", |c| json!(waits_on_owner(&c.arg("v"), &names(c, "owner_projects"))));
}

/// py: steward_keepwarm.chain_exempt
#[test]
fn chain_exempt_vectors() {
    run_c8a("steward_keepwarm.chain_exempt", |c| json!(chain_exempt(&c.arg("proj"), &c.arg("cfg"))));
}

/// py: steward_keepwarm.keepwarm_text
#[test]
fn keepwarm_text_vectors() {
    run_c8a("steward_keepwarm.keepwarm_text", |c| {
        let (proj, v): (Option<Project>, SessionView) = (c.opt("proj"), c.arg("v"));
        json!(with_open_work(c, |ow| keepwarm_text(proj.as_ref(), &v, ow)))
    });
}

/// py: steward_keepwarm.has_work
#[test]
fn has_work_vectors() {
    run_c8a("steward_keepwarm.has_work", |c| {
        let (proj, v): (Option<Project>, SessionView) = (c.opt("proj"), c.arg("v"));
        let pending = names(c, "answer_pending");
        json!(with_open_work(c, |ow| has_work(proj.as_ref(), &v, ow, &pending)))
    });
}

/// py: steward_keepwarm.TTL_SECONDS, steward_keepwarm.DEADLINE_SECONDS, steward_keepwarm.RENOTICE_SECONDS, steward_keepwarm.REAL_ACTIVITY_SLACK, steward_keepwarm.KEEPWARM_TEXT, steward_keepwarm.SKIP_PHASES, steward_keepwarm.CHAIN_PAUSE_REASON
#[test]
fn constants_match_python() {
    run_c8a("steward_keepwarm.consts", |_| {
        json!({
            "TTL_SECONDS": TTL_SECONDS, "DEADLINE_SECONDS": DEADLINE_SECONDS, "RENOTICE_SECONDS": RENOTICE_SECONDS,
            "REAL_ACTIVITY_SLACK": REAL_ACTIVITY_SLACK, "KEEPWARM_TEXT": KEEPWARM_TEXT, "SKIP_PHASES": SKIP_PHASES,
            "CHAIN_PAUSE_REASON": CHAIN_PAUSE_REASON
        })
    });
}
