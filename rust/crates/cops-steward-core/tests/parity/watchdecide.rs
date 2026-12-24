//! C8a watchdecide paritesi: `fixtures/c8a/web_steward.<işlev>.jsonl.gz` (`parity/c8a_watchdecide.py` GERÇEK `web_steward`
//! işlevlerinden üretir: G/Ç sahte, çağrı günlüğü ve modül durumu kaydedilir; `py/tests` sahneleri, elle kenarlar ve tohumlu
//! rastgele zincirler). Rust makineleri aynı girdi zincirinde aynı günlüğü ve durumu üretmelidir.
use crate::harness::run_c8a;
use cops_steward_core::launch::DEFAULT_CLI;
use cops_steward_core::watchdecide::*;
use serde_json::{json, Map, Value};

/// py: web_steward.QUOTA_COLD_REOPEN_SECONDS, web_steward.QUOTA_METERED_CLIS, web_steward._TODO_DIRECTIVE_SKIP_REASONS
#[test]
fn watchdecide_constants_match_python() {
    run_c8a("web_steward.watchdecide_consts", |_| {
        json!({"QUOTA_COLD_REOPEN_SECONDS": QUOTA_COLD_REOPEN_SECONDS, "QUOTA_METERED_CLIS": QUOTA_METERED_CLIS,
               "SKIP": TODO_DIRECTIVE_SKIP_REASONS, "DEFAULT_CLI": DEFAULT_CLI})
    });
}

fn opt_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(|x| x.as_bool().unwrap_or(false))
}

/// Vektördeki başlangıç `_COST_WATCH` sözlüğü (eksik anahtar = Python `.get` varsayılanı).
fn cost_from(v: &Value) -> CostWatch {
    CostWatch {
        day: v.get("day").and_then(Value::as_str).unwrap_or("").to_string(),
        cap: opt_f64(v.get("cap")),
        warned: truthy(v.get("warned")),
        stopped: truthy(v.get("stopped")),
        notified: truthy(v.get("notified")),
        warn_stage: v.get("warn_stage").and_then(Value::as_i64).unwrap_or(0),
    }
}

fn cost_state(w: &CostWatch) -> Value {
    json!({"day": w.day, "cap": w.cap, "warned": w.warned, "stopped": w.stopped, "notified": w.notified, "warn_stage": w.warn_stage})
}

/// `brain_stop(c).get("ok")` doğruluğu: vektördeki sahte davranış kodu (istisna/None/`ok0` = başarısız, `okstr` = başarılı).
fn brain_ok(spec: &Value) -> bool {
    match spec {
        Value::Bool(b) => *b,
        Value::String(s) => s == "okstr",
        _ => false,
    }
}

/// py: web_steward.ucli_cost_watch, web_steward._COST_WATCH
#[test]
fn ucli_cost_watch_vectors() {
    run_c8a("web_steward.ucli_cost_watch", |c| {
        let init: Option<Value> = c.opt("init");
        let ops: Vec<Value> = c.arg("ops");
        let mut w = init.as_ref().map_or_else(CostWatch::new, cost_from);
        let mut outs = Vec::new();
        for op in &ops {
            let day = op["day"].as_str().unwrap_or("");
            let (cap, usd) = (op["cap"].as_f64().unwrap_or(f64::NAN), op["usd"].as_f64().unwrap_or(f64::NAN));
            let brains: Vec<Value> = op.get("brains").and_then(Value::as_array).cloned().unwrap_or_default();
            let plan = w.plan(day, cap, usd);
            let mut log: Vec<Value> = Vec::new();
            match plan {
                CostPlan::NoCap | CostPlan::Quiet => {}
                CostPlan::StopBrains => {
                    log.push(json!(["brains"]));
                    let (mut stopped_n, mut failed) = (0, 0);
                    for (i, spec) in brains.iter().enumerate() {
                        log.push(json!(["brain_stop", i]));
                        if brain_ok(spec) {
                            stopped_n += 1;
                        } else {
                            failed += 1;
                        }
                    }
                    if let Some(cc) = w.finish_stop(stopped_n, failed, usd, cap) {
                        log.push(json!(["event", "ucli_cost_cap", {"paths": "all", "usd": cc.usd, "cap": cc.cap}]));
                        log.push(json!(["notify", cc.text, cc.title]));
                    }
                }
                CostPlan::Warn { stage } => {
                    log.push(json!(["brains"]));
                    log.push(json!(["notify", cost_warn_text(stage, usd, cap, !brains.is_empty()), COST_NOTIFY_TITLE]));
                }
            }
            outs.push(json!({"ret": cost_watch_result(&plan, cap, usd), "log": log, "state": cost_state(&w)}));
        }
        json!(outs)
    });
}

/// py: web_steward.quota_blocking
#[test]
fn quota_blocking_vectors() {
    run_c8a("web_steward.quota_blocking", |c| json!(quota_blocking(c.opt::<String>("action").as_deref())));
}

/// py: web_steward.quota_scoped
#[test]
fn quota_scoped_vectors() {
    run_c8a("web_steward.quota_scoped", |c| json!(quota_scoped(c.opt::<String>("brain_cli").as_deref())));
}

/// Vektördeki `_project_cli` sonucu: `"raise"` = istisna, `null` = cli yok.
fn cli_lookup(v: &Value) -> CliLookup {
    match v {
        Value::String(s) if s == "raise" => Err(()),
        Value::String(s) => Ok(Some(s.clone())),
        _ => Ok(None),
    }
}

/// py: web_steward.quota_held_projects
#[test]
fn quota_held_projects_vectors() {
    run_c8a("web_steward.quota_held_projects", |c| {
        let names: Vec<String> = c.arg("names");
        let clis: Map<String, Value> = c.arg("clis");
        let lookup = |n: &str| cli_lookup(clis.get(n).unwrap_or(&Value::Null));
        json!(quota_held_projects(names.iter().map(String::as_str), &lookup))
    });
}

/// py: web_steward.quota_blocks_target
#[test]
fn quota_blocks_target_vectors() {
    run_c8a("web_steward.quota_blocks_target", |c| {
        let blocking = quota_blocking(c.opt::<String>("action").as_deref());
        let scoped = quota_scoped(c.opt::<String>("brain_cli").as_deref());
        let cli = cli_lookup(c.args.get("cli").unwrap_or(&Value::Null));
        let needs = quota_blocks_needs_cli(blocking, scoped);
        json!({"ret": quota_blocks_target(blocking, scoped, if needs { &cli } else { &Ok(None) }), "pcli_called": needs})
    });
}

fn q_state(q: &QuotaClosed) -> Value {
    json!({"ok_polls": q.ok_polls, "closed": q.closed, "closed_at": q.closed_at})
}

/// py: web_steward._quota_reopen_check, web_steward.QUOTA_COLD_REOPEN_SECONDS
#[test]
fn quota_reopen_check_vectors() {
    run_c8a("web_steward._quota_reopen_check", |c| {
        let init: Value = c.arg("init");
        let ops: Vec<Value> = c.arg("ops");
        let mut q = QuotaClosed {
            ok_polls: init["ok_polls"].as_i64().unwrap_or(0),
            closed: init["closed"]
                .as_array()
                .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            closed_at: init["closed_at"].as_f64().unwrap_or(0.0),
        };
        let mut outs = Vec::new();
        for op in &ops {
            let action = op.get("action").and_then(Value::as_str).unwrap_or("");
            let now = op["now"].as_f64().unwrap_or(0.0);
            let week = op.get("week_pct");
            let (mut reopened, mut log) = (Vec::new(), Vec::new());
            if let Some(plan) = q.begin(action, now) {
                let enabled = op.get("enabled");
                let save = op.get("save");
                let io: Vec<SidIo> = plan
                    .closed
                    .iter()
                    .map(|sid| {
                        let en = enabled.and_then(|e| e.get(sid.as_str()));
                        if en.and_then(Value::as_str) == Some("raise") {
                            SidIo::Failed("RuntimeError('cfg')".into())
                        } else if en.and_then(Value::as_bool) == Some(true) {
                            SidIo::AlreadyEnabled
                        } else if op.get("human_off").and_then(Value::as_array).is_some_and(|a| a.contains(&json!(sid)))
                        {
                            SidIo::HumanOff
                        } else if save.and_then(|s| s.get(sid.as_str())).and_then(Value::as_str) == Some("raise") {
                            SidIo::Failed("RuntimeError('boom')".into())
                        } else {
                            SidIo::Enabled
                        }
                    })
                    .collect();
                let (r, calls) = q.finish(&plan, &io, week);
                reopened = r;
                log = calls.iter().map(ReopenCall::row).collect::<Vec<_>>();
            }
            outs.push(json!({"ret": reopened, "log": log, "state": q_state(&q)}));
        }
        json!(outs)
    });
}

/// py: web_steward._directive_is_nudge
#[test]
fn directive_is_nudge_vectors() {
    run_c8a("web_steward._directive_is_nudge", |c| json!(directive_is_nudge(&c.str("text"))));
}

/// py: web_steward._todo_record_directive
#[test]
fn todo_record_directive_vectors() {
    run_c8a("web_steward._todo_record_directive", |c| {
        let project: Option<Value> = c.opt("project");
        let name_arg = c.str("name");
        let (text, did, actor, reason) = (c.str("text"), c.str("did"), c.str("actor"), c.str("reason"));
        let (date, sid) = (c.str("date"), c.str("sid"));
        let todo: Value = c.arg("todo");
        let remote: Option<Value> = c.opt("remote");
        let mode = todo["mode"].as_str().unwrap_or("");
        let file_text = todo.get("text").and_then(Value::as_str).unwrap_or("");
        let host = project.as_ref().is_some_and(|p| p["host"].as_bool().unwrap_or(false));
        let _ = name_arg;
        let pname = project.as_ref().and_then(|p| p["name"].as_str()).unwrap_or("").to_string();
        let mut log: Vec<Value> = Vec::new();
        let mut append = String::new();
        let res = match plan_todo_directive(project.is_some(), host, &text, &actor, &reason) {
            DirectivePlan::Skip(r) => r,
            DirectivePlan::Insert { summary, host: true } => {
                let rm = remote.unwrap_or(Value::Null);
                let row = |tail: Value| json!(["remote", "ulak_31", pname, "TODO.md", sid, tail]);
                match rm["mode"].as_str().unwrap_or("") {
                    "raise" => {
                        log.push(row(json!("raise")));
                        directive_remote_result(None)
                    }
                    "fixed" => {
                        log.push(row(Value::Null));
                        directive_remote_result(rm["res"].as_str())
                    }
                    _ => match rm["text"].as_str() {
                        None => {
                            log.push(row(Value::Null));
                            directive_remote_result(Some("remote_unreadable"))
                        }
                        Some(t) => {
                            let new = cops_steward_core::inserts::todo_insert_directive(t, &did, &summary, &date);
                            log.push(row(json!(new)));
                            directive_remote_result(Some(if new.is_none() { "already" } else { "written" }))
                        }
                    },
                }
            }
            DirectivePlan::Insert { summary, host: false } => {
                let file = match mode {
                    "file" => TodoFile::Text(file_text),
                    "unreadable" => TodoFile::Unreadable,
                    _ => TodoFile::Missing,
                };
                let applied = directive_apply_local(&file, &did, &summary, &date);
                append = applied.append;
                applied.result
            }
        };
        let after =
            if mode == "file" || mode == "unreadable" { json!(format!("{file_text}{append}")) } else { Value::Null };
        json!({"res": res, "log": log, "after": after})
    });
}

/// py: web_steward._todo_directive_state
#[test]
fn todo_directive_state_vectors() {
    run_c8a("web_steward._todo_directive_state", |c| {
        json!(todo_directive_state(c.opt::<String>("todo").as_deref(), &c.str("did")))
    });
}

// ── Python'da vektörü olmayan elle sınamalar ──

/// `quota_blocks_target`ın tembel `_project_cli` kararı: yalnız engelliyor VE kapsam dar iken okunur.
///
/// py: web_steward.quota_blocks_target
#[test]
fn blocks_target_is_lazy_about_cli() {
    assert!(!quota_blocks_needs_cli(false, true));
    assert!(!quota_blocks_needs_cli(true, false));
    assert!(quota_blocks_needs_cli(true, true));
    assert!(quota_blocks_target(true, false, &Ok(Some("codex".into()))));
    assert!(!quota_blocks_target(true, true, &Ok(Some("codex".into()))));
    assert!(quota_blocks_target(true, true, &Err(())));
}

/// Plan bileşenleri: iki aşamalı maliyet bekçisi ve kota durumunun doğrudan akışı (zincir testlerinin kapsamadığı kısa yol).
///
/// py: web_steward.ucli_cost_watch, web_steward._quota_reopen_check
#[test]
fn state_machines_basic_flow() {
    let mut w = CostWatch::new();
    assert_eq!(w.plan("2026-12-01", 10.0, 10.5), CostPlan::StopBrains);
    let cc = w.finish_stop(0, 0, 10.5, 10.0).expect("ilk seferde bildirim");
    assert!(cc.text.contains("10.50/10 USD") && !cc.text.contains("Beyin"));
    assert_eq!(w.plan("2026-12-01", 10.0, 10.5), CostPlan::Quiet);
    let mut q = QuotaClosed { ok_polls: 0, closed: vec!["default".into()], closed_at: 1000.0 };
    assert!(q.begin("ok", 1000.0 + 4000.0).is_none());
    let plan = q.begin("ok", 1000.0 + 4000.0).expect("ikinci ok yoklaması açar");
    let (reopened, calls) = q.finish(&plan, &[SidIo::Enabled], Some(&json!(9.0)));
    assert_eq!(reopened, vec!["default".to_string()]);
    assert!(q.closed.is_empty() && q.closed_at == 0.0);
    assert!(matches!(calls.last(), Some(ReopenCall::NotifyReopened(t)) if t.contains("%9.0")));
}
