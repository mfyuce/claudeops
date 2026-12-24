//! C8d dilim 15: Python `_tick_once_inner`in planlamadan SONRAKİ adımları (canlı tick): planlayıcı günlükleri, state kaydı
//! (`act_journal` 'bekliyor' girdileri dahil), `would:` kayıtları, eylem başına `_journal_done` + `_remember` (`action` olayı,
//! 30 dk tekrar bastırma), doğrulama kuyruğu (`_register_outcomes`) ve `tick` olayı. Eylemin kendisini `apply` kapanışı koşar.
//! `_defer_destructive`/`_requeue_waiting` (uygulama sonucu `code`) burada. BİLİNÇLİ YOK: `ctx.recent` (bellek), `_audit_*`.
use crate::storewrite::{py_str, StoreWriter};
use cops_state::Json;
use cops_steward_core::compose::LogLine;
use cops_steward_core::types::{Action, SessionView};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

type Doc = Map<String, Value>;

/// py `FAIL_LOG_REPEAT_SECONDS`.
const FAIL_LOG_REPEAT_SECONDS: f64 = 30.0 * 60.0;
/// py `_JOURNAL_KINDS`.
pub const JOURNAL_KINDS: &[&str] = &[
    "ask_user",
    "idea",
    "set_phase",
    "close_stale_answer",
    "close_negative_answer",
];

/// Planlama çıktısının uygulama sonrası adımlara taşınan kısmı (yalnız canlı tick doldurur).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PostPlan {
    /// planlayıcının gördüğü state
    pub state_before: Doc,
    /// kaydedilecek state (`act_journal` dahil)
    pub state_after: Doc,
    pub logs: Vec<LogLine>,
    pub dry: Vec<Action>,
    pub views: Vec<SessionView>,
    /// planlamada kullanılan dünya (`project_key` için); yoksa proje anahtarı boş sayılır
    pub world: Option<cops_steward_core::types::World>,
    /// `_audit_upper_main` girdileri (yoksa denetim atlanır)
    pub projects: indexmap::IndexMap<String, cops_steward_core::types::Project>,
    pub cfg: Option<cops_steward_core::types::Config>,
    pub main_default: String,
}

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

type FailKey = (String, String, String, String);

fn fail_logged() -> &'static Mutex<HashMap<FailKey, f64>> {
    static M: OnceLock<Mutex<HashMap<FailKey, f64>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// py `StewardContext.recent`: kimlik başına son [`RECENT_ACTIONS`] eylem kaydı (bellekte; panel "son eylemler"). En yeni başta.
pub const RECENT_ACTIONS: usize = 12;

fn recents() -> &'static Mutex<HashMap<String, Vec<Value>>> {
    static M: OnceLock<Mutex<HashMap<String, Vec<Value>>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

/// py `_remember_dry` bellek yarısı, HTTP ucundan (`http_job_submit`).
pub fn remember_entry(store: &StoreWriter, entry: Value) {
    recent_push(&store.root_str(), entry);
}

fn recent_push(root: &str, entry: Value) {
    let mut m = recents().lock().unwrap_or_else(|e| e.into_inner());
    let v = m.entry(root.to_string()).or_default();
    v.insert(0, entry);
    v.truncate(RECENT_ACTIONS);
}

/// Kimliğin (kök yolu) son eylem kayıtları, en yeni başta.
pub fn recent_of(store: &StoreWriter) -> Vec<Value> {
    recents()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&store.root_str())
        .cloned()
        .unwrap_or_default()
}

fn truthy(v: &Value) -> bool {
    cops_steward_core::pyc::truthy(v)
}

/// py `_remember_dry` günlük yarısı (`would:<kind>`).
pub fn log_dry(store: &StoreWriter, a: &Action, now: f64) {
    let text_of = |k: &str| {
        a.payload
            .get(k)
            .filter(|v| truthy(v))
            .map(py_str)
            .unwrap_or_default()
    };
    let n = |k: &str| {
        a.payload
            .get(k)
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    };
    let pv = |k: &str| {
        a.payload
            .get(k)
            .map(py_str)
            .unwrap_or_else(|| "None".into())
    };
    let mut detail: String = if a.kind == "tour" {
        format!("{} madde", n("items"))
    } else {
        text_of("text").chars().take(200).collect()
    };
    match a.kind.as_str() {
        "deliver_job" => detail = format!("job {}#{} {}", pv("service"), pv("job_id"), pv("stage")),
        "deliver_findings" => detail = format!("findings x{} -> {}", n("rows"), pv("project")),
        "deliver_lesson" => detail = format!("lesson x{} -> {}", n("hashes"), pv("project")),
        _ => {}
    }
    let mut f: Vec<(&str, Json)> = vec![
        ("name", Json::from(a.name.as_str())),
        ("reason", Json::from(a.reason.as_str())),
        ("detail", Json::from(detail.as_str())),
    ];
    if let Some(q) = a.payload.get("question_id").filter(|v| truthy(v)) {
        f.push(("question_id", jv(q)));
    }
    if let Some(j) = a.payload.get("job_id").filter(|v| !v.is_null()) {
        f.push(("job_id", jv(j)));
    }
    store.log(&format!("would:{}", a.kind), f, now);
    recent_push(
        &store.root_str(),
        serde_json::json!({"ts": now, "kind": a.kind, "name": a.name, "reason": a.reason, "ok": true, "dry": true, "detail": detail}),
    );
}

/// py `_remember` günlük yarısı (`action` olayı; aynı başarısız eylem + neden 30 dk'da bir).
pub fn remember(store: &StoreWriter, a: &Action, res: &Value, now: f64) {
    let ok = truthy(res.get("ok").unwrap_or(&Value::Null));
    let detail = ["error", "detail"]
        .iter()
        .filter_map(|k| res.get(*k))
        .find(|v| truthy(v))
        .map(py_str)
        .unwrap_or_default();
    let host = cops_steward_core::identity::normalize_host(res.get("host").unwrap_or(&Value::Null));
    let key: FailKey = (
        store.root_str(),
        a.kind.clone(),
        a.name.clone(),
        detail.clone(),
    );
    {
        let mut m = fail_logged().lock().unwrap_or_else(|e| e.into_inner());
        if ok {
            m.retain(|k, _| !(k.0 == key.0 && k.1 == key.1 && k.2 == key.2));
        } else if m
            .get(&key)
            .is_some_and(|t| now - t < FAIL_LOG_REPEAT_SECONDS)
        {
            return;
        } else {
            m.retain(|_, t| now - *t < FAIL_LOG_REPEAT_SECONDS);
            m.insert(key, now);
        }
    }
    let mut f: Vec<(&str, Json)> = vec![
        ("kind", Json::from(a.kind.as_str())),
        ("name", Json::from(a.name.as_str())),
        ("reason", Json::from(a.reason.as_str())),
        ("ok", Json::from(ok)),
        ("detail", Json::from(detail.as_str())),
    ];
    if !host.is_empty() {
        f.push(("host", Json::from(host.as_str())));
    }
    store.log("action", f, now);
    let mut e = serde_json::json!({"ts": now, "kind": a.kind, "name": a.name, "reason": a.reason, "ok": ok, "detail": detail});
    if !host.is_empty() {
        e["host"] = Value::from(host.as_str());
    }
    recent_push(&store.root_str(), e);
}

/// Kayıt eylemi geçici depo hatasıyla (kilit, disk) düştüyse hata metni (`apply::store_failed`; py `LockTimeout`/`OSError`).
pub fn transient_of(res: &Value) -> Option<&str> {
    (res.get("code").and_then(Value::as_str) == Some(crate::apply::STORE_FAILED))
        .then(|| res.get("error").and_then(Value::as_str).unwrap_or(""))
}

/// Sonuç: (uygulanan eylem sayısı, `tick` olayına yazılan hata).
pub struct Finished {
    pub applied: Vec<(Action, Value)>,
    pub error: String,
}

/// py planlama-sonrası döngü. `apply(eylem) -> sonuç` eylemi koşar. State çakışırsa HİÇBİR eylem uygulanmaz.
pub fn finish(
    store: &StoreWriter,
    plan: &PostPlan,
    actions: &[Action],
    mode: &str,
    trigger: &str,
    now: f64,
    apply: &mut dyn FnMut(&Action) -> Value,
) -> Finished {
    if let Err(e) = store.commit_plan(&plan.state_before, &plan.state_after) {
        store.log("tick", tick_fields(trigger, mode, 0, 0, &e), now);
        return Finished {
            applied: vec![],
            error: e,
        };
    }
    for (ev, d) in &plan.logs {
        let f: Vec<(&str, Json)> = d.iter().map(|(k, v)| (k.as_str(), jv(v))).collect();
        store.log(ev, f, now);
    }
    for a in &plan.dry {
        log_dry(store, a, now);
    }
    let mut verify: Vec<Doc> = Vec::new();
    let mut applied = Vec::new();
    for a in actions {
        let res = apply(a);
        if JOURNAL_KINDS.contains(&a.kind.as_str()) {
            let jid = cops_steward_core::compose::journal_id(a);
            let _ = store.journal_settle(a, &jid, transient_of(&res), now);
        }
        if a.kind == "tour" && !truthy(res.get("ok").unwrap_or(&Value::Null)) {
            let items = a.payload.get("items").and_then(Value::as_array);
            let _ =
                store.undo_failed_tour(items.map_or(&[][..], Vec::as_slice), &plan.state_before);
        }
        let project = || {
            plan.world
                .as_ref()
                .map(|w| w.project_key(&a.name))
                .unwrap_or_default()
        };
        match res.get("code").and_then(Value::as_str) {
            Some("destructive_budget") => {
                store.defer_destructive(
                    &a.kind,
                    &a.name,
                    &a.reason,
                    &project(),
                    &plan.state_before,
                    now,
                );
            }
            Some("waiting_for") => {
                let _ =
                    store.requeue_waiting(&a.kind, &a.name, &plan.state_before, &project(), now);
            }
            _ => {}
        }
        remember(store, a, &res, now);
        if cops_steward_core::consts_gen::VERIFY_KINDS.contains(&a.kind.as_str())
            && truthy(res.get("ok").unwrap_or(&Value::Null))
            && res.get("started") != Some(&Value::Bool(false))
        {
            verify.push(cops_steward_core::recovery::outcome_baseline(
                &a.kind,
                &a.name,
                &plan.views,
                now,
            ));
        }
        applied.push((a.clone(), res));
    }
    let _ = store.register_outcomes(&verify);
    if let (Some(cfg), Some(world)) = (&plan.cfg, &plan.world) {
        if cfg.enabled {
            crate::audit::audit_upper_main(
                store,
                &crate::audit::UpperIn {
                    cfg,
                    views: &plan.views,
                    projects: &plan.projects,
                    world,
                    main_default: &plan.main_default,
                },
                now,
            );
        }
    }
    store.log(
        "tick",
        tick_fields(trigger, mode, applied.len(), plan.dry.len(), ""),
        now,
    );
    Finished {
        applied,
        error: String::new(),
    }
}

fn tick_fields<'a>(
    trigger: &'a str,
    mode: &'a str,
    n: usize,
    dry: usize,
    error: &'a str,
) -> Vec<(&'static str, Json)> {
    vec![
        ("trigger", Json::from(trigger)),
        ("mode", Json::from(mode)),
        ("n", Json::from(n as i64)),
        ("dry", Json::from(dry as i64)),
        ("error", Json::from(error)),
    ]
}
