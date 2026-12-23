//! C8a compose paritesi: `fixtures/c8a/web_steward.*.jsonl.gz` (`parity/c8a_compose.py` GERÇEK `tick_once`u koşup
//! planlama zincirinin girdilerini ve çıktılarını yakalar). `compose_golden`: altın tick (`py/tests/steward_golden_tick.json`)
//! sahnesi; Rust çıktısı ayrıca altın dosyayla DOĞRUDAN karşılaştırılır. `compose_tick`: tohumlu rastgele zincirler.
//! Geri çağrı tablosunda olmayan çağrı (Python'un yapmadığı) test hatasıdır.
use crate::harness::{by_name, ready_lookup, run_c8a, same, Case, Lookup};
use cops_steward_core::compose::{
    compose_tick, journal_entries, ComposeCallbacks, ComposeInput, ComposeOut, JOURNAL_KINDS,
};
use cops_steward_core::lessons::Lesson;
use cops_steward_core::nowork::NoWorkCtx;
use cops_steward_core::pyc;
use cops_steward_core::types::{Action, Config, Idea, Project, Question, SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::path::PathBuf;

type Doc = Map<String, Value>;

/// Altın kayıt karşılaştırmasında atılan state anahtarları: `TestEngineGolden`ın attıkları, `_ser`in attığı
/// `pending_list` ve uygulamadan sonra `_journal_done` ile boşalan `act_journal`.
const NOT_IN_GOLDEN: [&str; 6] =
    ["loop_guard", "outcome_pending", "no_work_close", "no_work_report", "pending_list", "act_journal"];

fn lookup(c: &Case, name: &'static str) -> Lookup {
    by_name(c, name)
        .unwrap_or_else(|| Box::new(move |arg: &str| -> Value { panic!("kayıtsız çağrı: {name}({arg})") }))
}

/// `str` dönen geri çağrı: `None`/`False` (istisna dahil) = bilinmiyor.
fn text_of(v: Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s),
        Value::Null | Value::Bool(false) => None,
        other => Some(pyc::str_of(&other)),
    }
}

fn acts(a: &[Action]) -> Value {
    Value::Array(a.iter().map(|a| json!([a.kind, a.name, a.reason, a.payload])).collect())
}

fn run(c: &Case) -> ComposeOut {
    let views: Vec<SessionView> = c.arg("views");
    let projects: IndexMap<String, Project> = c.arg("projects");
    let planning: IndexMap<String, Project> = c.arg("planning");
    let state: Doc = c.arg("state");
    let cfg: Config = c.arg("cfg");
    let questions: Vec<Question> = c.arg("questions");
    let ideas: Vec<Idea> = c.arg("ideas");
    let world: Option<World> = c.opt("world");
    let jobs: Vec<Doc> = c.arg("jobs");
    let lessons: Vec<Lesson> = c.arg("lessons");
    let advance: Vec<Doc> = c.arg("advance");
    let dialog_stuck: Doc = c.arg("dialog_stuck");
    let send_fail: Doc = c.arg("send_fail");
    let (work, real, tbd) = (lookup(c, "open_work"), lookup(c, "open_work_real"), lookup(c, "open_tbd"));
    let (claims, sha, gated) = (lookup(c, "claim_check"), lookup(c, "todo_sha"), lookup(c, "open_work_gated"));
    let (owner, oldest, close) = (lookup(c, "owner_todo"), lookup(c, "oldest_open"), lookup(c, "open_work_close"));
    let open_work = |p: &str| work(p).as_i64();
    let open_work_real = |p: &str| real(p).as_i64();
    let open_tbd = |p: &str| tbd(p).as_i64();
    let open_work_gated = |p: &str| gated(p).as_i64();
    let open_work_close = |p: &str| close(p).as_i64();
    let owner_todo = |p: &str| owner(p).as_i64();
    let claim_check = |p: &str| serde_json::from_value::<Vec<String>>(claims(p)).unwrap_or_default();
    let todo_sha = |p: &str| text_of(sha(p));
    let oldest_open = |p: &str| text_of(oldest(p));
    let ready = ready_lookup(c);
    let ready_check = |v: &SessionView, paths: &[String]| match &ready {
        Some(f) => f(v, paths),
        None => panic!("kayıtsız çağrı: ready_check({})", v.name),
    };
    let close: Option<Doc> = c.opt("close_ctx");
    let close_ctx = || {
        let d = close.clone().unwrap_or_else(|| panic!("kayıtsız çağrı: _close_ctx"));
        let errors: Vec<String> =
            serde_json::from_value(d.get("errors").cloned().unwrap_or_else(|| json!([]))).expect("errors");
        let ctx: NoWorkCtx = serde_json::from_value(Value::Object(d)).expect("_close_ctx");
        (ctx, errors)
    };
    compose_tick(ComposeInput {
        views: &views,
        projects: &projects,
        planning: &planning,
        state: &state,
        cfg: &cfg,
        now: c.arg("now"),
        questions: &questions,
        ideas: &ideas,
        world: world.as_ref(),
        jobs: &jobs,
        lessons: &lessons,
        advance: &advance,
        close_ctx: &close_ctx,
        dialog_stuck: &dialog_stuck,
        send_fail: &send_fail,
        calls: ComposeCallbacks {
            open_work: &open_work,
            open_work_real: &open_work_real,
            open_tbd: &open_tbd,
            claim_check: &claim_check,
            todo_sha: &todo_sha,
            ready_check: &ready_check,
            open_work_gated: &open_work_gated,
            open_work_close: &open_work_close,
            owner_todo: &owner_todo,
            oldest_open: &oldest_open,
        },
    })
}

/// Vektör biçimi: uygulanan/kuru eylemler `[kind, name, reason, payload]`, kaydedilen state, günlük olayları
/// `[olay, alanlar]`, `idle_why["by"]`; zincir hatasında eylem ve state yok, o ana dek yazılan olaylar var.
fn outcome(out: &ComposeOut) -> Value {
    let logs: Vec<Value> = out.logs.iter().map(|(e, d)| json!([e, d])).collect();
    match &out.result {
        Ok(r) => json!({"actions": acts(&r.actions), "dry": acts(&r.dry), "state": r.state, "logs": logs,
            "idle_why": r.idle_why, "error": false}),
        Err(_) => json!({"actions": [], "dry": [], "state": null, "logs": logs, "idle_why": null, "error": true}),
    }
}

/// `_golden_world()`: `degnekci_kitap` görünümünün eylemi ve `seen_assistant` kaydı yok (P9 O4).
fn golden_world() -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../py/tests/steward_golden_tick.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut recs: Vec<Value> = serde_json::from_str(&text).expect("altın kayıt");
    for rec in &mut recs {
        if let Some(a) = rec["actions"].as_array_mut() {
            a.retain(|x| x[1] != "degnekci_kitap");
        }
        if let Some(seen) = rec["state"].get_mut("seen_assistant").and_then(Value::as_object_mut) {
            seen.shift_remove("degnekci_kitap");
        }
    }
    recs
}

/// Altın tick (`TestEngineGolden`, 3 yapılandırma x 3 tick): Python zinciriyle birebir VE uygulanan eylemler + state
/// (uygulama sonrası değişen anahtarlar hariç) `steward_golden_tick.json` ile aynı.
///
/// py: web_steward._tick_once_inner, test_steward_engine_multi.TestEngineGolden.test_default_tick_once_matches_golden
#[test]
fn compose_golden_vectors() {
    let golden = golden_world();
    assert_eq!(golden.len(), 9, "altın kayıt sayısı");
    run_c8a("web_steward.compose_golden", |c| {
        let out = run(c);
        let i: usize = c.arg("golden_index");
        let want = &golden[i];
        let r = out.result.as_ref().unwrap_or_else(|e| panic!("altın tick #{i}: {e}"));
        let got = acts(&r.actions);
        assert!(same(&got, &want["actions"]), "#{i} eylem\n  altın: {}\n  rust:  {got}", want["actions"]);
        let mut st = r.state.clone();
        for k in NOT_IN_GOLDEN {
            st.shift_remove(k);
        }
        let st = Value::Object(st);
        assert!(same(&st, &want["state"]), "#{i} state\n  altın: {}\n  rust:  {st}", want["state"]);
        outcome(&out)
    });
}

/// Rastgele zincirler: kipler (act/observe, keepwarm/zincir/`iş yok`/boşta off-dry-act), iş/ders/ilerletme iletimi,
/// `_close_ctx` hatası, bozuk tipli state (zincir hatası, olaylar yine sırasıyla).
///
/// py: web_steward._tick_once_inner
#[test]
fn compose_tick_vectors() {
    run_c8a("web_steward.compose_tick", |c| outcome(&run(c)));
}

/// py: web_steward._journal_entries, web_steward._journal_id
#[test]
fn journal_entries_vectors() {
    run_c8a("web_steward._journal_entries", |c| {
        let rows: Vec<(String, String, String, Doc)> = c.arg("actions");
        let actions: Vec<Action> =
            rows.into_iter().map(|(kind, name, reason, payload)| Action { kind, name, reason, payload }).collect();
        json!(journal_entries(&actions, c.arg("now")))
    });
}

/// py: web_steward._JOURNAL_KINDS
#[test]
fn compose_constants_match_python() {
    run_c8a("web_steward.compose_consts", |_| json!({"JOURNAL_KINDS": JOURNAL_KINDS}));
}
