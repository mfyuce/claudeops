//! C8a todoscan paritesi: `fixtures/c8a/web_steward.<işlev>.jsonl.gz` (`parity/c8a_todoscan.py` GERÇEK `web_steward`
//! işlevlerinden üretir: yalıtılmış dizinde gerçek TODO.md/DONE.md dosyaları, üç yerleşim, elle kenarlar, `py/tests`
//! sahneleri ve tohumlu rastgele belgeler). Rust tarafı aynı metin + bayraklarla saf çekirdeği çağırır.
use crate::harness::run_c8a;
use cops_steward_core::todoscan::*;
use serde_json::{json, Map, Value};
use std::cell::RefCell;

/// py: web_steward._TODO_DONE_RE, web_steward._TODO_OPEN_TAG_RE, steward_advance.TODO_MAX_BYTES
#[test]
fn todoscan_constants_match_python() {
    run_c8a("web_steward.todoscan_consts", |_| {
        json!({
            "DONE": TODO_DONE_RE.trim_start_matches("(?i)"), "DONE_FLAGS": 34, "TAG": TODO_OPEN_TAG_RE, "TAG_FLAGS": 32,
            "TODO_MAX_BYTES": cops_steward_core::advance::TODO_MAX_BYTES
        })
    });
}

/// py: web_steward._todo_line_tagged
#[test]
fn todo_line_tagged_vectors() {
    run_c8a("web_steward._todo_line_tagged", |c| json!(todo_line_tagged(&c.str("ln"), &c.str("proj"))));
}

/// py: web_steward._scan_todo
#[test]
fn scan_todo_vectors() {
    run_c8a("web_steward._scan_todo", |c| {
        let got = scan_todo_text(&c.str("text"), &c.str("proj"), c.arg("shared"), c.arg("skip_cila"));
        json!(got.map(|(open, owner)| [open, owner]))
    });
}

/// py: web_steward._oldest_open_of
#[test]
fn oldest_open_vectors() {
    run_c8a("web_steward._oldest_open_of", |c| {
        json!(oldest_open_text(&c.str("text"), &c.str("proj"), c.arg("shared")))
    });
}

/// py: web_steward._todo_owned_by_other
#[test]
fn owned_by_other_vectors() {
    run_c8a("web_steward._todo_owned_by_other", |c| {
        let others: Vec<(String, String)> = c.arg("others");
        json!(owned_by_other(&c.str("proj"), &c.str("own_real"), &c.str("home"), &others))
    });
}

/// py: web_steward._open_work_gated_of
#[test]
fn gated_open_work_vectors() {
    run_c8a("web_steward._open_work_gated_of", |c| json!(gated_open_work(c.arg("real"), c.arg("all"), c.arg("tbd"))));
}

/// `todo`/`done` `null` = dosya yok (okunamayan = ""); vektör çağrı kayıtlarını (`pids`, `gate_calls`) da karşılaştırır.
///
/// py: web_steward._claim_check_of
#[test]
fn claim_check_vectors() {
    run_c8a("web_steward._claim_check_of", |c| {
        let alive: Map<String, Value> = c.arg("alive");
        let gate: Option<i64> = c.arg("gate");
        let (pids, gate_calls) = (RefCell::new(Vec::new()), RefCell::new(0));
        let text = |name: &str| pyc_text(&c.opt::<String>(name).unwrap_or_default());
        let out = claim_check(
            &c.str("notes"),
            &text("todo"),
            &text("done"),
            &|pid| {
                pids.borrow_mut().push(pid);
                alive.get(&pid.to_string()).and_then(Value::as_bool)
            },
            &|| {
                *gate_calls.borrow_mut() += 1;
                gate
            },
        );
        json!({"out": out, "pids": pids.into_inner(), "gate_calls": gate_calls.into_inner()})
    });
}

/// Çağıranın dosya okuması: `read()` metin kipinde satır sonlarını çevirir.
fn pyc_text(raw: &str) -> String {
    cops_steward_core::pyc::universal_newlines(raw)
}

/// py: web_steward.open_text_lines
#[test]
fn text_mode_lines_vectors() {
    run_c8a("web_steward.open_text_lines", |c| json!(cops_steward_core::pyc::readlines(&c.str("text"))));
}
