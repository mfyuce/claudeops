//! C8a launch paritesi: `fixtures/c8a/web_steward.<işlev>.jsonl.gz` (`parity/c8a_launch.py` GERÇEK `web_steward` işlevlerinden
//! üretir: `_last_launch`/`_project_cli`/`load_settings` sahte, `py/tests` sahneleri, elle kenarlar ve tohumlu rastgele kayıtlar).
use crate::harness::run_c8a;
use cops_steward_core::launch::*;
use serde_json::{json, Map, Value};

/// Vektördeki `rec`: `null` = kayıt yok; nesne olmayan değer `_launch_kwargs`ta üretilmez, diğer ikisinde `None` sayılır
/// (Python `rec.get` AttributeError -> `except` -> `None`).
fn rec_of(v: &Option<Value>) -> Option<&Map<String, Value>> {
    v.as_ref().and_then(Value::as_object)
}

/// py: providers.DEFAULT_CLI, web_steward._START_BACKOFF_STEPS
#[test]
fn launch_constants_match_python() {
    run_c8a("web_steward.launch_consts", |_| json!({"DEFAULT_CLI": DEFAULT_CLI, "STEPS": START_BACKOFF_STEPS}));
}

/// `pcli_called` = Python'un `_project_cli`yi çağırıp çağırmadığı; Rust'ta `launch_needs_project_cli` aynı kararı verir.
///
/// py: web_steward._launch_kwargs
#[test]
fn launch_kwargs_vectors() {
    run_c8a("web_steward._launch_kwargs", |c| {
        let rec: Option<Value> = c.opt("rec");
        let rec = rec_of(&rec);
        let pcli: String = c.str("project_cli");
        json!({"out": launch_kwargs(rec, &pcli), "pcli_called": launch_needs_project_cli(rec)})
    });
}

/// py: web_steward._model_endpoint_mismatch
#[test]
fn model_endpoint_mismatch_vectors() {
    run_c8a("web_steward._model_endpoint_mismatch", |c| {
        let rec: Option<Value> = c.opt("rec");
        json!(model_endpoint_mismatch(&c.str("name"), rec_of(&rec)))
    });
}

/// py: web_steward._api_blocked
#[test]
fn api_blocked_vectors() {
    run_c8a("web_steward._api_blocked", |c| {
        let rec: Option<Value> = c.opt("rec");
        let until: Value = c.opt("until").unwrap_or(Value::Null);
        json!(api_blocked(&c.str("name"), &until, &c.str("today"), rec_of(&rec)))
    });
}

/// `ops`: `["note", ad, ok, now]` | `["rem", ad, now]` | `["seed", ad, n, at]`; çıktı `rem` sonuçları.
///
/// py: web_steward._start_backoff_remaining, web_steward._start_backoff_note
#[test]
fn start_backoff_vectors() {
    run_c8a("web_steward._start_backoff", |c| {
        let ops: Vec<Vec<Value>> = c.arg("ops");
        let mut fails = StartFails::new();
        let mut out = Vec::new();
        for op in &ops {
            let name = op[1].as_str().expect("ad");
            match op[0].as_str().expect("işlem") {
                "note" => fails.note(name, op[2].as_bool().expect("ok"), op[3].as_f64().expect("now")),
                "rem" => out.push(json!(fails.remaining(name, op[2].as_f64().expect("now")))),
                _ => fails.seed(name, op[2].as_i64().expect("n"), op[3].as_f64().expect("at")),
            }
        }
        json!(out)
    });
}
