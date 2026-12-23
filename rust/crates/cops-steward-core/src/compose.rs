//! Bir tick'in planlama zinciri (C8a `compose_tick`): `web_steward._tick_once_inner`in `steward_lock` altındaki 4.
//! adımının SAF karşılığı, Python'la AYNI sırada: `plan_tick` -> `start_decision_event` -> iş iletimi -> ders iletimi
//! -> keepwarm (+ `idle_close` zinciri) -> `iş yok` kapatma/yeniden açma -> ilerletme -> boşta ucli -> boşta claude ->
//! `observe_filter` -> `loop_guard` -> `explain_idle_all` -> kayıt günlüğü (`act_journal`).
//!
//! G/Ç çağırandadır: görünümler, proje kaydı ve planlama kopyası (`_fresh_note_project`), önceki state, sorular,
//! fikirler, varaka işleri, dersler, ilerletme adayları, `iş yok` bağlamı (`_close_ctx`, yalnız gerekirse çağrılır) ve
//! süreç belleğindeki `_DIALOG_STUCK`/`_SEND_FAILS` girdi olarak gelir; TODO/TBD okuyan sayaçlar geri çağrıdır. Çıktı:
//! uygulanacak ve kuru (`would:`) eylemler, kaydedilecek state, panelin "neden boşta" tablosu ve zincirin yazdığı
//! günlük olayları (sırasıyla; tekilleştirme `log_event`te, çağıranda). Zincir hata verirse (Python'da istisna: state
//! kaydedilmez, eylem uygulanmaz) o ana dek yazılan olaylar yine döner.

use crate::advance::plan_advance_deliveries;
use crate::cards::BadValue;
use crate::explain::{explain_idle_all, ExplainInput};
use crate::idle::{plan_claude_idle, plan_ucli_idle, IdleCallbacks, IdleInput, TextOf};
use crate::jobs::plan_job_deliveries;
use crate::keepwarm::plan_keepwarm;
use crate::lessons::{plan_lesson_deliveries, target_project, Lesson};
use crate::nowork::{plan_no_work_close, plan_no_work_reopen, NoWorkCtx, ReopenLimits};
use crate::observe::observe_filter;
use crate::prompts::bad;
use crate::pyc;
use crate::questions::{open_questions, undelivered_answers};
use crate::recovery::loop_guard;
use crate::tbd::engine_view;
use crate::tick::{plan_tick, TickInput, TodoSha};
use crate::tour::{start_decision_event, ClaimCheck, OpenWork, ReadyCheck};
use crate::types::{Action, Config, Idea, Project, Question, SessionView, World};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

type Doc = Map<String, Value>;

/// Kayıt eylemi türleri: tetikleyicisi (yanıt özeti) tick'te tüketildiği için uygulanmadan önce state'le AYNI yazımda
/// `act_journal`a "bekliyor" diye girer.
///
/// py: web_steward._JOURNAL_KINDS
pub const JOURNAL_KINDS: [&str; 5] = ["ask_user", "idea", "set_phase", "close_stale_answer", "close_negative_answer"];

/// Zincirin yazdığı günlük olayı: (olay, alanlar). `log_event(olay, **alanlar)` sırasıyla.
pub type LogLine = (String, Doc);

/// `_close_ctx(cfg, paths)`: `iş yok` bekleyen-şey kümeleri ve okuma hataları (`errors`).
pub type CloseCtx<'a> = &'a dyn Fn() -> (NoWorkCtx, Vec<String>);

/// Zincirin geri çağrıları (Python `_tick_once_inner`deki üreticiler; hepsi her zaman verilir). `None` dönüşü =
/// bilinmiyor (Python'da istisna dahil).
#[derive(Clone, Copy)]
pub struct ComposeCallbacks<'a> {
    /// `_open_work_of(projects)`: ham açık TODO sayısı (`plan_tick`).
    pub open_work: OpenWork<'a>,
    /// `_open_work_of(projects, skip_cila=True)` (`plan_tick` `open_work_real`).
    pub open_work_real: OpenWork<'a>,
    /// `_open_tbd_of(projects)`
    pub open_tbd: OpenWork<'a>,
    /// `_claim_check_of(projects)`
    pub claim_check: ClaimCheck<'a>,
    /// `_todo_sha_of(projects)` (`plan_tick`, `iş yok` yeniden açma, boşta claude)
    pub todo_sha: TodoSha<'a>,
    /// `_ready_check_of(projects, sid)`
    pub ready_check: ReadyCheck<'a>,
    /// `_open_work_gated_of(projects)`: Fable cila kapılı sayı (keepwarm, boşta planları, "neden boşta").
    pub open_work_gated: OpenWork<'a>,
    /// `_open_work_close_of(projects)`: `iş yok` kapatmasının sayısı; `None` yalnız TODO.md var ama okunamıyorsa (P5-03).
    pub open_work_close: OpenWork<'a>,
    /// `_owner_todo_of(projects)`
    pub owner_todo: OpenWork<'a>,
    /// `_oldest_open_of(projects)`
    pub oldest_open: TextOf<'a>,
}

/// Zincirin girdileri. `projects` kayıt (`load_projects`; iş/ders/ilerletme iletimi ve yeniden açma bunu görür),
/// `planning` `sıradaki:` notu tazelenmiş kopyalar (`plan_tick`, keepwarm, `iş yok`, boşta planları, "neden boşta").
/// `cfg` bu tick'in ETKİN ayarı (kota bekçisi/ACİL DURDURMA uygulanmış). `questions` diskteki tüm sorular (motor
/// görünümü burada süzülür).
pub struct ComposeInput<'a> {
    pub views: &'a [SessionView],
    pub projects: &'a IndexMap<String, Project>,
    pub planning: &'a IndexMap<String, Project>,
    pub state: &'a Doc,
    pub cfg: &'a Config,
    pub now: f64,
    pub questions: &'a [Question],
    pub ideas: &'a [Idea],
    pub world: Option<&'a World>,
    /// `sj.load_jobs(paths)`
    pub jobs: &'a [Doc],
    /// `_lessons(cfg)`
    pub lessons: &'a [Lesson],
    /// `_advance_candidates(cfg)`
    pub advance: &'a [Doc],
    /// `_close_ctx(cfg, paths)`: yalnız `no_work_close` dry/act iken çağrılır.
    pub close_ctx: CloseCtx<'a>,
    /// `_DIALOG_STUCK` ("neden boşta" state'ine `dialog_stuck` olarak eklenir)
    pub dialog_stuck: &'a Doc,
    /// `_SEND_FAILS` (`send_fail` olarak)
    pub send_fail: &'a Doc,
    pub calls: ComposeCallbacks<'a>,
}

/// Zincirin sonucu.
#[derive(Debug, Clone, PartialEq)]
pub struct Composed {
    /// Uygulanacak eylemler (sırasıyla `_apply`).
    pub actions: Vec<Action>,
    /// Gözlem kipinde uygulanmayan (`would:`) eylemler.
    pub dry: Vec<Action>,
    /// Kaydedilecek state (`act_journal` girdileri dahil).
    pub state: Doc,
    /// `ctx.idle_why["by"]`; `explain_idle_all` hata verdiyse `None` (Python'da önceki değer kalır).
    pub idle_why: Option<IndexMap<String, Doc>>,
}

/// Günlük olayları (hata olsa da o ana dek yazılanlar) ve zincirin sonucu.
#[derive(Debug, Clone, PartialEq)]
pub struct ComposeOut {
    pub logs: Vec<LogLine>,
    pub result: Result<Composed, BadValue>,
}

/// Python `==` (JSON değerleri): `True == 1 == 1.0`, sözlükte sıra önemsiz.
fn py_eq(a: &Value, b: &Value) -> bool {
    let int_of = |v: &Value| match v {
        Value::Bool(x) => Some(i128::from(*x)),
        Value::Number(n) if !n.is_f64() => n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from)),
        _ => None,
    };
    let num_of = |v: &Value| match v {
        Value::Bool(x) => Some(f64::from(u8::from(*x))),
        Value::Number(n) => n.as_f64(),
        _ => None,
    };
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, p)| y.get(k).is_some_and(|q| py_eq(p, q)))
        }
        _ => match (int_of(a), int_of(b)) {
            (Some(x), Some(y)) => x == y,
            _ => match (num_of(a), num_of(b)) {
                (Some(x), Some(y)) => x == y,
                _ => a == b,
            },
        },
    }
}

/// `dict.get(k)`: eksik anahtar ve `None` aynı.
fn get_or_null<'a>(d: &'a Doc, k: &str) -> &'a Value {
    d.get(k).unwrap_or(&Value::Null)
}

/// `**d`: sözlük olmayan değer `TypeError`.
fn kwargs(v: &Value) -> Result<Doc, BadValue> {
    v.as_object().cloned().ok_or_else(|| bad(v))
}

/// `log_event(olay, name=a.name, **{k: a.payload.get(k) for k in keys})`
fn would(event: String, a: &Action, keys: &[&str]) -> LogLine {
    let mut d = Doc::new();
    d.insert("name".into(), json!(a.name));
    for k in keys {
        d.insert((*k).into(), a.payload.get(*k).cloned().unwrap_or(Value::Null));
    }
    (event, d)
}

/// `list(x or [])`: sözlüğün anahtarları, dizgenin karakterleri; sayı/`True` `TypeError`.
fn py_list(v: Option<&Value>) -> Result<Vec<Value>, BadValue> {
    match v {
        None => Ok(Vec::new()),
        Some(x) if !pyc::truthy(x) => Ok(Vec::new()),
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(Value::Object(o)) => Ok(o.keys().map(|k| json!(k)).collect()),
        Some(Value::String(s)) => Ok(s.chars().map(|c| json!(c.to_string())).collect()),
        Some(other) => Err(bad(other)),
    }
}

/// Kayıt eyleminin kimliği: `[kind, name, reason, payload]`in `sort_keys` JSON'unun SHA-1'inin ilk 12 hanesi.
///
/// py: web_steward._journal_id
pub fn journal_id(a: &Action) -> String {
    let raw = pyc::json_dumps_sorted(&json!([a.kind, a.name, a.reason, a.payload]));
    pyc::head(&pyc::sha1_hex(raw.as_bytes()), 12).to_string()
}

/// Kayıt eylemlerinin (`JOURNAL_KINDS`) "bekliyor" girdileri: `{id, kind, name, reason, payload, at}`.
///
/// py: web_steward._journal_entries
pub fn journal_entries(actions: &[Action], now: f64) -> Vec<Value> {
    actions
        .iter()
        .filter(|a| JOURNAL_KINDS.contains(&a.kind.as_str()))
        .map(|a| {
            json!({"id": journal_id(a), "kind": a.kind, "name": a.name, "reason": a.reason, "payload": a.payload,
                "at": now})
        })
        .collect()
}

/// Bir tick'in planlama zinciri (Python'la aynı sıra, aynı state aktarımı, aynı kuru/`would:` kuralları; bkz. modül).
///
/// py: web_steward._tick_once_inner
pub fn compose_tick(input: ComposeInput<'_>) -> ComposeOut {
    let mut logs = Vec::new();
    let result = chain(&input, &mut logs);
    ComposeOut { logs, result }
}

fn chain(input: &ComposeInput<'_>, logs: &mut Vec<LogLine>) -> Result<Composed, BadValue> {
    let ComposeInput { views, projects, planning, state: prev, cfg, now, questions, world, calls, .. } = *input;
    let engine: Vec<Question> = engine_view(questions).into_iter().cloned().collect();
    let gated = Some(calls.open_work_gated);
    let (mut actions, mut st) = plan_tick(TickInput {
        views,
        projects: planning,
        state: prev,
        cfg,
        now,
        questions: &engine,
        ideas: input.ideas,
        world,
        open_work: Some(calls.open_work),
        open_tbd: Some(calls.open_tbd),
        claim_check: Some(calls.claim_check),
        todo_sha: Some(calls.todo_sha),
        open_work_real: Some(calls.open_work_real),
        ready_check: Some(calls.ready_check),
    })?;
    // değişince bir kez: anahtar yoksa karşılaştırma `None != None`
    let blocked = get_or_null(&st, "start_blocked");
    if st.contains_key("start_blocked") && !py_eq(blocked, get_or_null(prev, "start_blocked")) {
        logs.push(("start_blocked".into(), kwargs(blocked)?));
    }
    let sd = start_decision_event(&actions, &st)?;
    if !sd.is_empty() {
        logs.push(("start_decision".into(), sd));
    }
    let (job_actions, s) = plan_job_deliveries(views, projects, input.jobs, &actions, &st, now, world, 3)?;
    st = s;
    actions.extend(job_actions);
    let target = target_project(&json!(cfg.lessons_project));
    let (lesson_actions, planned) =
        plan_lesson_deliveries(views, projects, input.lessons, &st, now, &target, &actions, world)?;
    if cfg.mode != "observe" {
        st = planned; // observe durumu değiştirmez: her tick `would:` üretebilir
    }
    actions.extend(lesson_actions);
    // keepwarm: sahip sorusu bekleyen projeler (rutin değil, dosya soruları hariç) ve iletilecek cevabı olanlar
    let open: Vec<Question> = open_questions(questions).into_iter().cloned().collect();
    let owner: BTreeSet<&str> =
        engine_view(&open).into_iter().filter(|q| !q.routine).map(|q| q.project.as_str()).collect();
    let answered: BTreeSet<&str> = undelivered_answers(questions)
        .into_iter()
        .filter(|q| q.undeliverable.is_empty())
        .map(|q| q.project.as_str())
        .collect();
    let owner: Vec<String> = owner.into_iter().map(String::from).collect();
    let pending: Vec<String> = answered.iter().map(|p| p.to_string()).collect();
    let (kw_actions, kw_state) = plan_keepwarm(idle_input(input, &st, &actions), gated, &owner, &pending)?;
    if !kw_actions.is_empty() {
        st = kw_state; // aynı boşta dönemi için tekrar yazılmaz (dry'da da)
        let (chain_close, kw): (Vec<Action>, Vec<Action>) =
            kw_actions.into_iter().partition(|a| a.kind == "idle_close");
        for a in chain_close {
            if cfg.keepwarm_chain_close == "dry" {
                let keys = ["project", "idle_secs", "threshold", "n", "mode", "marker", "pause_reason"];
                logs.push(would("would:idle_close".into(), &a, &keys));
            } else {
                actions.push(a);
            }
        }
        if cfg.keepwarm == "dry" {
            for a in &kw {
                logs.push(would("would:keepwarm".into(), a, &["project", "age_min", "tokens", "n", "text"]));
            }
        } else {
            actions.extend(kw);
        }
    }
    if matches!(cfg.no_work_close.as_str(), "dry" | "act") {
        let (ctx, errors) = (input.close_ctx)();
        if errors.is_empty() {
            let (nw_actions, s) =
                plan_no_work_close(idle_input(input, &st, &actions), Some(calls.open_work_close), &ctx)?;
            st = s;
            for a in nw_actions {
                if cfg.no_work_close == "dry" {
                    let keys = ["project", "idle_secs", "threshold", "mode", "marker", "pause_reason", "checks"];
                    logs.push(would("would:idle_close".into(), &a, &keys));
                } else {
                    actions.push(a);
                }
            }
            let limits = ReopenLimits { cfg, views, now, actions: &actions, world };
            let reopened = plan_no_work_reopen(projects, &st, &ctx, Some(calls.todo_sha), Some(&limits))?;
            actions.extend(reopened);
        } else {
            // bekleyen-şey bilgisi eksik: bu tick'te hiçbir şey kapatılmaz
            let mut d = Doc::new();
            d.insert("errors".into(), json!(errors.iter().take(3).collect::<Vec<_>>()));
            logs.push(("no_work_ctx_error".into(), d));
        }
    }
    let (adv_actions, planned) = plan_advance_deliveries(views, projects, input.advance, &st, now, &actions, world, 1)?;
    if cfg.mode != "observe" {
        st = planned;
    }
    actions.extend(adv_actions);
    let (idle_actions, s) = plan_ucli_idle(idle_input(input, &st, &actions), gated)?;
    st = s;
    if cfg.ucli_idle == "dry" {
        for a in &idle_actions {
            let keys = ["project", "idle_secs", "threshold", "n", "next", "mode", "marker"];
            logs.push(would(format!("would:{}", a.kind), a, &keys));
        }
    } else {
        actions.extend(idle_actions);
    }
    // `_has_question_of`: kayıtlı açık soru (motor görünümü) ya da iletilmemiş cevap
    let mut have: BTreeSet<&str> = engine.iter().filter(|q| q.status == "open").map(|q| q.project.as_str()).collect();
    have.extend(answered.iter().copied());
    let has_question = |p: &str| Some(have.contains(p));
    let cl = IdleCallbacks {
        open_work: gated,
        owner_todo: Some(calls.owner_todo),
        todo_sha: Some(calls.todo_sha),
        oldest_open: Some(calls.oldest_open),
        has_question: Some(&has_question),
    };
    let (cl_actions, s) = plan_claude_idle(idle_input(input, &st, &actions), cl)?;
    st = s;
    if cfg.claude_idle == "dry" {
        for a in &cl_actions {
            let keys = ["project", "idle_secs", "threshold", "n", "next", "cli"];
            logs.push(would(format!("would:{}", a.kind), a, &keys));
        }
    } else {
        actions.extend(cl_actions);
    }
    let (actions, dry, st) = observe_filter(&actions, &cfg.mode, &st, now)?;
    let (actions, mut st) = loop_guard(&actions, views, &st, now)?;
    // "neden ilerlemiyor": `dict(new_state, dialog_stuck=..., send_fail=...)`; hata tick'i düşürmez
    let mut why_state = st.clone();
    why_state.insert("dialog_stuck".into(), Value::Object(input.dialog_stuck.clone()));
    why_state.insert("send_fail".into(), Value::Object(input.send_fail.clone()));
    let explain = ExplainInput {
        views,
        projects: planning,
        state: &why_state,
        cfg,
        now,
        questions: &engine,
        actions: &actions,
        world,
        open_work: gated,
    };
    let idle_why = explain_idle_all(&explain, Some(calls.owner_todo)).ok();
    let journal = journal_entries(&actions, now);
    if !journal.is_empty() {
        let mut all = py_list(st.get("act_journal"))?;
        all.extend(journal);
        st.insert("act_journal".into(), Value::Array(all));
    }
    Ok(Composed { actions, dry, state: st, idle_why })
}

fn idle_input<'a>(input: &ComposeInput<'a>, state: &'a Doc, planned: &'a [Action]) -> IdleInput<'a> {
    IdleInput {
        views: input.views,
        projects: input.planning,
        state,
        cfg: input.cfg,
        now: input.now,
        planned,
        world: input.world,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn py_eq_like_python() {
        assert!(py_eq(&json!({"a": 1, "b": [true]}), &json!({"b": [1.0], "a": 1.0})));
        assert!(!py_eq(&json!({"a": 1}), &json!({"a": 1, "b": null})));
        assert!(!py_eq(&json!("1"), &json!(1)));
        assert!(py_eq(&Value::Null, &Value::Null));
        assert!(!py_eq(&json!(false), &Value::Null));
    }

    #[test]
    fn py_list_like_python() {
        assert_eq!(py_list(None), Ok(vec![]));
        assert_eq!(py_list(Some(&json!(0))), Ok(vec![]));
        assert_eq!(py_list(Some(&json!({"x": 1}))), Ok(vec![json!("x")]));
        assert_eq!(py_list(Some(&json!("ab"))), Ok(vec![json!("a"), json!("b")]));
        assert!(py_list(Some(&json!(3))).is_err());
        assert!(py_list(Some(&json!(true))).is_err());
    }

    #[test]
    fn journal_id_is_sorted_json_sha1() {
        // python3 -c 'import json,hashlib; print(hashlib.sha1(json.dumps(["idea","a","r",{"z":1,"b":"ç"}],
        //   sort_keys=True, ensure_ascii=False).encode()).hexdigest()[:12])'
        let mut a = Action { kind: "idea".into(), name: "a".into(), reason: "r".into(), ..Default::default() };
        a.payload.insert("z".into(), json!(1));
        a.payload.insert("b".into(), json!("ç"));
        let raw = r#"["idea", "a", "r", {"b": "ç", "z": 1}]"#;
        assert_eq!(pyc::json_dumps_sorted(&json!([a.kind, a.name, a.reason, a.payload])), raw);
        assert_eq!(journal_id(&a), pyc::head(&pyc::sha1_hex(raw.as_bytes()), 12));
        let e = journal_entries(&[a, Action { kind: "start".into(), ..Default::default() }], 5.0);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0]["at"], json!(5.0));
    }
}
