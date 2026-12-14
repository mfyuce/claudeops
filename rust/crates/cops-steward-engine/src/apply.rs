//! C8d dilim 1: `_apply` uygulayıcılarının PORT tabanlı iskeleti (`py/claudeops/commands/web_steward.py` `_apply` 3889).
//!
//! Bu crate hâlâ gerçek tmux/ağ/db yazımı İÇERMEZ: her yan etki [`Effects`] portundan geçer. Test ve Y6 kuru koşusu
//! [`Recorder`] kullanır (çağrı günlüğü Python ile bayt bayt karşılaştırılır); gerçek bağlama (C2 tmux, C5b/C5c start/stop,
//! kimlik deposu yazımı) sonraki dilimlerdir. Bu dilimin kapsadığı türler: yalnız kayıt/bildirim olanlar (`auto_answer`,
//! `close_negative_answer`, `idea`, `set_phase`, `api_*`, `loop_break`, `ho_halted`, `wait_notice`, `handover_deferred`)
//! ve yerel tmux'a TEK satır gönderenler (`keepwarm`, `idle_nudge`/`owner_todo_move`/`todo_triage`, `nudge`).
//! Henüz bağlanmayanlar `{"ok": false, "error": "unimplemented kind <k>"}` döner (Python'daki "unknown action" DEĞİL).
use cops_steward_core::consts_gen::API_NUDGE_TEXT;
use cops_steward_core::consts_gen::{BLOCKED_TEXT_PREFIX, JOB_REQUEST_PREFIX};
use cops_steward_core::idletext::one_line;
use cops_steward_core::keepwarm::KEEPWARM_TEXT;
use cops_steward_core::lessons::parse_ack;
use cops_steward_core::markers::reply_language_line;
use cops_steward_core::notify::ask_hint;
use cops_steward_core::types::Action;
use serde_json::{json, Map, Value};

/// Yan etki portu. Her yöntem Python'daki tek bir çağrıya karşılık gelir.
pub trait Effects {
    /// `sw.log_event(event, paths=..., **fields)`.
    fn log_event(&mut self, event: &str, fields: Vec<(String, Value)>);
    /// `_notify(cfg, text)`: gönderildi mi.
    fn notify(&mut self, text: &str) -> bool;
    /// `sw.answer_question(id, answer, by="motor")`: soru var mıydı; varsa `Some(id)`.
    fn answer_question(&mut self, id: &str, answer: &str, by: &str) -> Option<String>;
    fn mark_delivered(&mut self, id: &str);
    /// `sw.add_question(project, text, source=, routine=)`.
    fn add_question(&mut self, project: &str, text: &str, source: &str, routine: bool);
    /// `sw.add_idea(text, source=)`: yeni fikir kimliği.
    fn add_idea(&mut self, text: &str, source: &str) -> String;
    /// `sw.upsert_project(name, phase=)`.
    fn set_phase(&mut self, project: &str, phase: &str);
    /// Yerel çalışan tmux destekli oturum var mı (`_running` + `is_tmux_backed`).
    fn local_tmux_session(&mut self, name: &str) -> bool;
    /// `_dialog_refusal`: açık diyalog varsa Python'un döndürdüğü sonuç.
    fn dialog_refusal(&mut self, name: &str) -> Option<Value>;
    /// `_box_has_typed_input`.
    fn box_has_typed_input(&mut self, name: &str) -> bool;
    /// `_send(name, cli, text, sid=)`.
    fn send(&mut self, name: &str, text: &str) -> bool;
    /// `_send_fail_result(name)`.
    fn send_fail_result(&mut self, name: &str) -> Value;
    /// `sw.add_question_ex(...)`: (kayıt, sonuç `new|same|merged|...`).
    fn add_question_ex(&mut self, req: &QuestionReq) -> (QuestionRec, String);
    /// `_auto_detail(q)`: detaysız soru için arka plan detayı.
    fn auto_detail(&mut self, id: &str);
    /// `_job_marker_gate(action, ...)`: `Some(sonuç)` = iş isteği geçersiz, soru açılmaz.
    fn job_marker_gate(&mut self, action: &Action) -> Option<Value>;
    /// `_job_fast_path(action, q)`.
    fn job_fast_path(&mut self, action: &Action, q: &QuestionRec) -> Option<Value>;
    /// `_ask_prefix(project, sid)` (uzak projede `proje@host`).
    fn ask_prefix(&mut self, project: &str) -> String;
    /// `sw.escalate_routine(id)`.
    fn escalate_routine(&mut self, id: &str) -> Option<QuestionRec>;
    /// Cevaplanmış ama iletilmemiş soru var mı (`close_stale_answer` için).
    fn undelivered_answer(&mut self, id: &str) -> bool;
    /// `_preserve_undelivered_answer`: `written|already|<hata>`.
    fn preserve_undelivered_answer(&mut self, id: &str) -> String;
    fn mark_undeliverable(&mut self, id: &str, why: &str);
    /// `sl.mark_done(id, status, note, session, now)`: yazıldı mı.
    fn lesson_mark_done(&mut self, id: &str, status: &str, note: &str, session: &str) -> bool;
    /// `_target(name, "engine", ...)` kapısı: `Some(sonuç)` = reddedildi.
    fn target_denied(&mut self, name: &str, kind: &str) -> Option<Value>;
}

/// `add_question_ex` isteği.
#[derive(Debug, Clone)]
pub struct QuestionReq {
    pub project: String,
    pub text: String,
    pub source: String,
    pub options: Value,
    pub routine: bool,
    pub detail: String,
}

/// Soru kaydının uygulayıcıların okuduğu kısmı.
#[derive(Debug, Clone)]
pub struct QuestionRec {
    pub id: String,
    pub project: String,
    pub text: String,
    pub status: String,
    pub routine: bool,
}

/// `Config` alanlarından yalnız uygulayıcıların okuduğu kısım.
#[derive(Debug, Clone)]
pub struct ApplyCfg {
    pub sid: String,
    pub lang: String,
    pub brain_name: String,
}

fn s<'a>(m: &'a Map<String, Value>, k: &str) -> &'a str {
    m.get(k).and_then(Value::as_str).unwrap_or("")
}

fn fields(pairs: &[(&str, Value)]) -> Vec<(String, Value)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

fn pick(m: &Map<String, Value>, keys: &[&str]) -> Vec<(String, Value)> {
    keys.iter()
        .map(|k| (k.to_string(), m.get(*k).cloned().unwrap_or(Value::Null)))
        .collect()
}

fn int_of(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        _ => 0,
    }
}

/// Oturuma dokunan tek satır gönderim türlerinin ortak yolu (keepwarm / idle_nudge / nudge).
/// `skip_event`: kutu doluyken yazılan olay adı.
fn guarded_send(
    fx: &mut dyn Effects,
    name: &str,
    text: &str,
    skip_event: &str,
) -> Result<bool, Value> {
    if !fx.local_tmux_session(name) {
        return Err(json!({"ok": false, "error": "not a local running tmux session"}));
    }
    if let Some(r) = fx.dialog_refusal(name) {
        return Err(r);
    }
    if fx.box_has_typed_input(name) {
        fx.log_event(
            skip_event,
            fields(&[
                ("name", json!(name)),
                ("reason", json!("input_box_not_empty")),
            ]),
        );
        return Err(json!({"ok": false, "error": "input box has unsent text"}));
    }
    Ok(fx.send(name, text))
}

/// Tek eylemi uygula (yerel hedef). Uzak (`host`) yollar sonraki dilim.
pub fn apply(action: &Action, cfg: &ApplyCfg, fx: &mut dyn Effects) -> Value {
    let k = action.kind.as_str();
    let name = action.name.as_str();
    let pl = &action.payload;
    let tr = cfg.lang != "en";
    match k {
        "auto_answer" => {
            let qid = s(pl, "question_id");
            match fx.answer_question(qid, s(pl, "answer"), "motor") {
                None => json!({"ok": false, "error": "question gone"}),
                Some(id) => {
                    let ho = pl.get("handover").map(truthy).unwrap_or(false);
                    if ho {
                        fx.mark_delivered(&id);
                    }
                    json!({"ok": true, "id": id, "handover": ho})
                }
            }
        }
        "close_negative_answer" => {
            let held = s(pl, "held");
            if !held.is_empty() {
                fx.add_question(name, held, "motor", true);
            }
            fx.mark_delivered(s(pl, "question_id"));
            let mut f = fields(&[
                ("id", pl.get("question_id").cloned().unwrap_or(Value::Null)),
                ("project", json!(name)),
            ]);
            if !held.is_empty() {
                f.push(("to_brain".into(), json!(true)));
            }
            fx.log_event("negative_answer_closed", f);
            json!({"ok": true})
        }
        "ask_user" => {
            if action.reason == "STEWARD-JOB" && s(pl, "text").starts_with(JOB_REQUEST_PREFIX) {
                if let Some(g) = fx.job_marker_gate(action) {
                    return g;
                }
            }
            let project = match s(pl, "project") {
                "" => name,
                p => p,
            };
            let req = QuestionReq {
                project: project.to_string(),
                text: s(pl, "text").to_string(),
                source: name.to_string(),
                options: pl.get("options").cloned().unwrap_or(Value::Null),
                routine: pl.get("routine").map(truthy).unwrap_or(false),
                detail: s(pl, "detail").to_string(),
            };
            let (q, outcome) = fx.add_question_ex(&req);
            if outcome == "new" && q.status == "open" && !q.routine {
                fx.auto_detail(&q.id);
            }
            if q.status == "open" && q.routine {
                if outcome != "same" && outcome != "merged" {
                    if let Some(f) = fx.job_fast_path(action, &q) {
                        return f;
                    }
                }
                return json!({"ok": true, "id": q.id, "notified": false, "routine": true});
            }
            if q.status != "open" {
                return json!({"ok": true, "id": q.id, "notified": false, "reasked": true});
            }
            if outcome == "same" || outcome == "merged" {
                return json!({"ok": true, "id": q.id, "notified": false, "merged": true});
            }
            let text = format!(
                "{} {}\n→ {}",
                fx.ask_prefix(&q.project),
                q.text,
                ask_hint(&q.id, &cfg.sid)
            );
            let notified = fx.notify(&text);
            json!({"ok": true, "id": q.id, "notified": notified})
        }
        "escalate_routine" => match fx.escalate_routine(s(pl, "question_id")) {
            None => json!({"ok": false, "error": "not an open routine question"}),
            Some(q) => {
                let lead = if q.text.starts_with(BLOCKED_TEXT_PREFIX) {
                    "Beyin çözemedi: "
                } else {
                    ""
                };
                let text = format!(
                    "{} {}{}\n→ {}",
                    fx.ask_prefix(&q.project),
                    lead,
                    q.text,
                    ask_hint(&q.id, &cfg.sid)
                );
                let notified = fx.notify(&text);
                json!({"ok": true, "id": q.id, "notified": notified})
            }
        },
        "close_stale_answer" => {
            let qid = s(pl, "question_id");
            let mut why = s(pl, "reason").to_string();
            if fx.undelivered_answer(qid) {
                let kept = fx.preserve_undelivered_answer(qid);
                if why.is_empty() {
                    why = "bayat blokaj kaydı".into();
                }
                if kept == "written" || kept == "already" {
                    why.push_str("; cevap TOBEDECIDED.md'ye yazıldı");
                } else {
                    why.push_str(&format!("; cevap yazılamadı ({kept})"));
                }
            }
            if !why.is_empty() {
                fx.mark_undeliverable(qid, &why);
            } else {
                fx.mark_delivered(qid);
            }
            let mut f = fields(&[
                ("id", pl.get("question_id").cloned().unwrap_or(Value::Null)),
                ("project", json!(name)),
            ]);
            if !why.is_empty() {
                f.push(("reason".into(), json!(why)));
            }
            fx.log_event("stale_answer_closed", f);
            json!({"ok": true})
        }
        "lesson_ack" => match parse_ack(s(pl, "text")) {
            None => json!({"ok": true, "skipped": "bad ack"}),
            Some((id, status, note)) => {
                let wrote = fx.lesson_mark_done(&id, &status, &note, name);
                if wrote {
                    fx.log_event(
                        "lesson_acked",
                        fields(&[
                            ("id", json!(id)),
                            ("status", json!(status)),
                            ("session", json!(name)),
                        ]),
                    );
                }
                json!({"ok": true, "recorded": wrote})
            }
        },
        "idea" => {
            let id = fx.add_idea(s(pl, "text"), name);
            json!({"ok": true, "id": id})
        }
        "set_phase" => {
            fx.set_phase(name, s(pl, "phase"));
            json!({"ok": true})
        }
        "keepwarm" => {
            let text = match s(pl, "text") {
                "" => KEEPWARM_TEXT,
                t => t,
            };
            if let Some(d) = fx.target_denied(name, k) {
                return d;
            }
            match guarded_send(fx, name, text, "keepwarm_skipped") {
                Err(r) => r,
                Ok(ok) => {
                    let mut f = fields(&[("name", json!(name)), ("ok", json!(ok))]);
                    f.extend(pick(pl, &["project", "age_min", "tokens", "n", "text"]));
                    fx.log_event("keepwarm", f);
                    if ok {
                        json!({"ok": true})
                    } else {
                        fx.send_fail_result(name)
                    }
                }
            }
        }
        "idle_nudge" | "owner_todo_move" | "todo_triage" => {
            if let Some(d) = fx.target_denied(name, k) {
                return d;
            }
            let base = match s(pl, "text") {
                "" => "devam",
                t => t,
            };
            let text = format!("{} {}", one_line(base, 400), reply_language_line(&cfg.lang));
            let skip = format!("{k}_skipped");
            match guarded_send(fx, name, &text, &skip) {
                Err(r) => r,
                Ok(ok) => {
                    let mut f = fields(&[("name", json!(name)), ("ok", json!(ok))]);
                    f.extend(pick(
                        pl,
                        &["project", "idle_secs", "threshold", "n", "next"],
                    ));
                    fx.log_event(k, f);
                    if ok {
                        json!({"ok": true})
                    } else {
                        fx.send_fail_result(name)
                    }
                }
            }
        }
        "nudge" => {
            if let Some(d) = fx.target_denied(name, k) {
                return d;
            }
            if !fx.local_tmux_session(name) {
                return json!({"ok": false, "error": "not running or not tmux-backed"});
            }
            if let Some(r) = fx.dialog_refusal(name) {
                return r;
            }
            if fx.box_has_typed_input(name) {
                fx.log_event(
                    "api_nudge_skipped",
                    fields(&[
                        ("name", json!(name)),
                        ("reason", json!("input_box_not_empty")),
                    ]),
                );
                return json!({"ok": false, "error": "input box has unsent text"});
            }
            let text = match s(pl, "text") {
                "" => API_NUDGE_TEXT,
                t => t,
            };
            let ok = fx.send(name, text);
            let ev = if pl.get("confirm").map(truthy).unwrap_or(false) {
                "done_confirm_asked"
            } else {
                "api_nudge"
            };
            fx.log_event(
                ev,
                fields(&[
                    ("name", json!(name)),
                    ("n", pl.get("n").cloned().unwrap_or(Value::Null)),
                    ("reason", json!(action.reason)),
                    ("ok", json!(ok)),
                ]),
            );
            if name == cfg.brain_name
                && int_of(pl.get("n")) == 1
                && !pl.get("confirm").map(truthy).unwrap_or(false)
            {
                let t = if tr {
                    format!("[{}] beyin API'ye ulaşamıyor (tur yarım kaldı); otomatik 'devam' deneniyor.", cfg.sid)
                } else {
                    format!("[{}] steward brain cannot reach the API (tour cut); retrying with 'devam'.", cfg.sid)
                };
                fx.notify(&t);
            }
            if ok {
                json!({"ok": true})
            } else {
                json!({"ok": false, "error": "send failed"})
            }
        }
        "api_outage" | "api_recovered" | "api_giveup" => {
            let text = match k {
                "api_outage" => {
                    let names: Vec<&str> = pl
                        .get("names")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    let names = names.join(", ");
                    if tr {
                        format!("API kesintisi: {names} aynı anda hata veriyor. Tek tek uyandırma yok; 10 dk'da bir tek oturumla yoklanır.")
                    } else {
                        format!("API outage: {names} are failing at once. No per-session nudges; probing one session every 10 min.")
                    }
                }
                "api_recovered" => {
                    if tr {
                        format!("API düzeldi ({name} ilerledi); takılı oturumlar 4'lü gruplarla uyandırılıyor.")
                    } else {
                        format!("API recovered ({name} progressed); waking stuck sessions in groups of 4.")
                    }
                }
                _ => {
                    let n = cops_steward_core::consts_gen::API_NUDGE_MAX;
                    if tr {
                        format!("{name}: API hatasında kaldı, {n} 'devam' işe yaramadı. Bıraktım; sana kalıyor.")
                    } else {
                        format!("{name}: stuck on an API error; {n} nudges did not help. Giving up; over to you.")
                    }
                }
            };
            fx.log_event(
                k,
                fields(&[("name", json!(name)), ("reason", json!(action.reason))]),
            );
            let notified = fx.notify(&text);
            json!({"ok": true, "notified": notified})
        }
        "loop_break" => {
            fx.log_event(
                "loop_break",
                fields(&[
                    ("name", json!(name)),
                    ("kind", pl.get("kind").cloned().unwrap_or(Value::Null)),
                    ("n", pl.get("n").cloned().unwrap_or(Value::Null)),
                    (
                        "reason",
                        pl.get("last_reason").cloned().unwrap_or(Value::Null),
                    ),
                ]),
            );
            let kind = pl.get("kind").map(py_str).unwrap_or_else(|| "None".into());
            let n = pl.get("n").map(py_str).unwrap_or_else(|| "None".into());
            let last = pl
                .get("last_reason")
                .map(py_str)
                .unwrap_or_else(|| "None".into());
            let pm = pl.get("pause_min").map(truthy).unwrap_or(false);
            let mins = if pm {
                py_str(&pl["pause_min"])
            } else {
                (int_of(pl.get("pause_h")) * 60).to_string()
            };
            let text = if tr {
                format!("[{sid}] döngü durduruldu: {name} için '{kind}' {n} kez yapıldı, oturumda değişiklik yok. {mins} dk uygulanmayacak (yeni madde gelirse hemen yeniden denenir). Son gerekçe: {last}", sid = cfg.sid)
            } else {
                format!("[{sid}] loop stopped: '{kind}' on {name} ran {n} times with no change. Paused {mins} min (a new item resumes at once). Last reason: {last}", sid = cfg.sid)
            };
            let text: String = text.chars().take(600).collect();
            let notified = fx.notify(&text);
            json!({"ok": true, "notified": notified})
        }
        "ho_halted" => {
            fx.log_event(
                "ho_halted",
                fields(&[
                    ("name", json!(name)),
                    ("reason", json!(action.reason)),
                    ("phase", json!(s(pl, "phase"))),
                    ("step", json!(s(pl, "step"))),
                ]),
            );
            json!({"ok": true})
        }
        "wait_notice" => {
            let minutes = int_of(pl.get("minutes"));
            let what: String = action.reason.chars().take(80).collect();
            fx.log_event(
                "wait_notice",
                fields(&[
                    ("name", json!(name)),
                    ("reason", json!(what)),
                    ("minutes", json!(minutes)),
                ]),
            );
            let sid = &cfg.sid;
            let text = if tr {
                format!("[{sid}] {name}: {minutes} dk'dır onay/girdi kutusunda bekliyor ({what}). Oturum kapatılmıyor; terminalini açıp cevaplayın.")
            } else {
                format!("[{sid}] {name}: waiting on a dialog for {minutes} min ({what}). The session is not being closed; open its terminal and answer.")
            };
            let notified = fx.notify(&text);
            json!({"ok": true, "notified": notified})
        }
        "handover_deferred" => {
            fx.log_event(
                "handover_deferred",
                fields(&[
                    ("name", json!(name)),
                    ("reason", json!(action.reason)),
                    ("handover", json!(s(pl, "handover_reason"))),
                ]),
            );
            json!({"ok": true})
        }
        other => json!({"ok": false, "error": format!("unimplemented kind {other}")}),
    }
}

/// Python doğruluk değeri (`bool(x)`).
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// f-string biçimi (`str(x)`): dize çıplak, `None`, sayılar.
fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => other.to_string(),
    }
}

/// Kuru koşu/test portu: her çağrıyı sırayla `calls`a yazar, davranış alanlarıyla ayarlanır.
#[derive(Default)]
pub struct Recorder {
    pub calls: Vec<String>,
    pub known_questions: Vec<String>,
    pub tmux_sessions: Vec<String>,
    pub dialog: Option<Value>,
    pub typed: bool,
    pub send_ok: Option<bool>,
    pub denied: Option<Value>,
    pub notify_ok: bool,
    /// `add_question_ex` sonucu: (durum, routine, sonuç).
    pub ask_result: Option<(String, bool, String)>,
    pub gate: Option<Value>,
    pub fast: Option<Value>,
    pub escalate_text: Option<String>,
    pub undelivered: bool,
    pub kept: String,
    pub lesson_wrote: bool,
}

impl Effects for Recorder {
    fn log_event(&mut self, event: &str, fields: Vec<(String, Value)>) {
        let m: Map<String, Value> = fields.into_iter().collect();
        self.calls.push(format!("log {event} {}", Value::Object(m)));
    }
    fn notify(&mut self, text: &str) -> bool {
        self.calls.push(format!("notify {text}"));
        self.notify_ok
    }
    fn answer_question(&mut self, id: &str, answer: &str, by: &str) -> Option<String> {
        self.calls.push(format!("answer {id} {answer} {by}"));
        self.known_questions
            .iter()
            .any(|q| q == id)
            .then(|| id.to_string())
    }
    fn mark_delivered(&mut self, id: &str) {
        self.calls.push(format!("delivered {id}"));
    }
    fn add_question(&mut self, project: &str, text: &str, source: &str, routine: bool) {
        self.calls
            .push(format!("add_question {project} {text} {source} {routine}"));
    }
    fn add_idea(&mut self, text: &str, source: &str) -> String {
        self.calls.push(format!("add_idea {text} {source}"));
        "i1".into()
    }
    fn set_phase(&mut self, project: &str, phase: &str) {
        self.calls.push(format!("phase {project} {phase}"));
    }
    fn local_tmux_session(&mut self, name: &str) -> bool {
        self.tmux_sessions.iter().any(|n| n == name)
    }
    fn dialog_refusal(&mut self, _name: &str) -> Option<Value> {
        self.dialog.clone()
    }
    fn box_has_typed_input(&mut self, _name: &str) -> bool {
        self.typed
    }
    fn send(&mut self, name: &str, text: &str) -> bool {
        self.calls.push(format!("send {name} {text}"));
        self.send_ok.unwrap_or(true)
    }
    fn send_fail_result(&mut self, name: &str) -> Value {
        json!({"ok": false, "error": format!("send failed {name}")})
    }
    fn target_denied(&mut self, _name: &str, _kind: &str) -> Option<Value> {
        self.denied.clone()
    }
    fn add_question_ex(&mut self, req: &QuestionReq) -> (QuestionRec, String) {
        self.calls.push(format!(
            "add_question_ex {} {} {} {} {}",
            req.project, req.text, req.source, req.routine, req.detail
        ));
        let (status, routine, out) =
            self.ask_result
                .clone()
                .unwrap_or(("open".into(), req.routine, "new".into()));
        (
            QuestionRec {
                id: "q9".into(),
                project: req.project.clone(),
                text: req.text.clone(),
                status,
                routine,
            },
            out,
        )
    }
    fn auto_detail(&mut self, id: &str) {
        self.calls.push(format!("auto_detail {id}"));
    }
    fn job_marker_gate(&mut self, _a: &Action) -> Option<Value> {
        self.gate.clone()
    }
    fn job_fast_path(&mut self, _a: &Action, _q: &QuestionRec) -> Option<Value> {
        self.fast.clone()
    }
    fn ask_prefix(&mut self, project: &str) -> String {
        format!("[{project}]")
    }
    fn escalate_routine(&mut self, id: &str) -> Option<QuestionRec> {
        self.calls.push(format!("escalate {id}"));
        self.escalate_text.clone().map(|t| QuestionRec {
            id: id.into(),
            project: "p".into(),
            text: t,
            status: "open".into(),
            routine: false,
        })
    }
    fn undelivered_answer(&mut self, _id: &str) -> bool {
        self.undelivered
    }
    fn preserve_undelivered_answer(&mut self, id: &str) -> String {
        self.calls.push(format!("preserve {id}"));
        self.kept.clone()
    }
    fn mark_undeliverable(&mut self, id: &str, why: &str) {
        self.calls.push(format!("undeliverable {id} {why}"));
    }
    fn lesson_mark_done(&mut self, id: &str, status: &str, note: &str, session: &str) -> bool {
        self.calls
            .push(format!("lesson_done {id} {status} {note} {session}"));
        self.lesson_wrote
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(kind: &str, name: &str, reason: &str, payload: Value) -> Action {
        Action {
            kind: kind.into(),
            name: name.into(),
            reason: reason.into(),
            payload: payload.as_object().cloned().unwrap_or_default(),
        }
    }
    fn cfg() -> ApplyCfg {
        ApplyCfg {
            sid: "default".into(),
            lang: "tr".into(),
            brain_name: "degnekci".into(),
        }
    }

    #[test]
    fn auto_answer_gone_and_handover() {
        let mut r = Recorder {
            known_questions: vec!["q1".into()],
            ..Default::default()
        };
        let a = act(
            "auto_answer",
            "p",
            "x",
            json!({"question_id": "q2", "answer": "a"}),
        );
        assert_eq!(
            apply(&a, &cfg(), &mut r),
            json!({"ok": false, "error": "question gone"})
        );
        let a = act(
            "auto_answer",
            "p",
            "x",
            json!({"question_id": "q1", "answer": "a", "handover": true}),
        );
        assert_eq!(
            apply(&a, &cfg(), &mut r),
            json!({"ok": true, "id": "q1", "handover": true})
        );
        assert!(r.calls.contains(&"delivered q1".to_string()));
    }

    #[test]
    fn close_negative_answer_held_goes_to_brain() {
        let mut r = Recorder::default();
        let a = act(
            "close_negative_answer",
            "proj",
            "",
            json!({"question_id": "q1", "held": "bekle"}),
        );
        apply(&a, &cfg(), &mut r);
        assert_eq!(r.calls[0], "add_question proj bekle motor true");
        assert_eq!(r.calls[1], "delivered q1");
        assert!(r.calls[2].starts_with(
            "log negative_answer_closed {\"id\":\"q1\",\"project\":\"proj\",\"to_brain\":true}"
        ));
    }

    #[test]
    fn keepwarm_paths() {
        let mut r = Recorder {
            tmux_sessions: vec!["s".into()],
            ..Default::default()
        };
        let a = act("keepwarm", "s", "", json!({"project": "p"}));
        assert_eq!(apply(&a, &cfg(), &mut r), json!({"ok": true}));
        assert_eq!(r.calls[0], format!("send s {KEEPWARM_TEXT}"));
        let mut r = Recorder {
            tmux_sessions: vec!["s".into()],
            typed: true,
            ..Default::default()
        };
        assert_eq!(
            apply(&a, &cfg(), &mut r),
            json!({"ok": false, "error": "input box has unsent text"})
        );
        assert!(r.calls[0].starts_with("log keepwarm_skipped"));
        let mut r = Recorder::default();
        assert_eq!(
            apply(&a, &cfg(), &mut r)["error"],
            "not a local running tmux session"
        );
        let mut r = Recorder {
            tmux_sessions: vec!["s".into()],
            denied: Some(json!({"ok": false, "error": "no"})),
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r)["error"], "no");
        assert!(r.calls.is_empty());
    }

    #[test]
    fn idle_nudge_one_line_and_lang() {
        let mut r = Recorder {
            tmux_sessions: vec!["s".into()],
            ..Default::default()
        };
        let a = act("idle_nudge", "s", "", json!({"text": "a\n  b"}));
        apply(&a, &cfg(), &mut r);
        assert_eq!(
            r.calls[0],
            format!("send s a b {}", reply_language_line("tr"))
        );
    }

    #[test]
    fn nudge_brain_first_notifies_and_failure() {
        let mut r = Recorder {
            tmux_sessions: vec!["degnekci".into()],
            send_ok: Some(false),
            ..Default::default()
        };
        let a = act("nudge", "degnekci", "why", json!({"n": 1}));
        assert_eq!(
            apply(&a, &cfg(), &mut r),
            json!({"ok": false, "error": "send failed"})
        );
        assert!(r
            .calls
            .iter()
            .any(|c| c.starts_with("notify [default] beyin API'ye")));
        assert!(r.calls.iter().any(|c| c.starts_with("log api_nudge ")));
    }

    #[test]
    fn notices_text() {
        let mut r = Recorder::default();
        let a = act("wait_notice", "s", "izin kutusu", json!({"minutes": 42}));
        assert_eq!(
            apply(&a, &cfg(), &mut r),
            json!({"ok": true, "notified": false})
        );
        assert_eq!(
            r.calls[1],
            "notify [default] s: 42 dk'dır onay/girdi kutusunda bekliyor (izin kutusu). Oturum kapatılmıyor; terminalini açıp cevaplayın."
        );
        let a = act("api_outage", "x", "", json!({"names": ["a", "b"]}));
        let mut r = Recorder::default();
        apply(
            &a,
            &ApplyCfg {
                lang: "en".into(),
                ..cfg()
            },
            &mut r,
        );
        assert!(r.calls[1].starts_with("notify API outage: a, b are failing"));
    }

    #[test]
    fn loop_break_text_and_unimplemented() {
        let mut r = Recorder::default();
        let a = act(
            "loop_break",
            "s",
            "",
            json!({"kind": "keepwarm", "n": 3, "pause_h": 2, "last_reason": "r"}),
        );
        apply(&a, &cfg(), &mut r);
        assert_eq!(
            r.calls[1],
            "notify [default] döngü durduruldu: s için 'keepwarm' 3 kez yapıldı, oturumda değişiklik yok. 120 dk uygulanmayacak (yeni madde gelirse hemen yeniden denenir). Son gerekçe: r"
        );
        let a = act("start", "s", "", json!({}));
        assert_eq!(
            apply(&a, &cfg(), &mut Recorder::default())["error"],
            "unimplemented kind start"
        );
    }

    #[test]
    fn ask_user_paths() {
        let a = act("ask_user", "s", "", json!({"text": "ne?", "project": "p"}));
        let mut r = Recorder::default();
        let v = apply(&a, &cfg(), &mut r);
        assert_eq!(v, json!({"ok": true, "id": "q9", "notified": false}));
        assert_eq!(r.calls[1], "auto_detail q9");
        assert_eq!(
            r.calls[2],
            "notify [p] ne?\n→ py/cops steward answer q9 \"...\""
        );
        let mut r = Recorder {
            ask_result: Some(("open".into(), false, "same".into())),
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r)["merged"], true);
        let mut r = Recorder {
            ask_result: Some(("answered".into(), false, "new".into())),
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r)["reasked"], true);
        let ar = act("ask_user", "s", "", json!({"text": "x", "routine": true}));
        assert_eq!(
            apply(&ar, &cfg(), &mut Recorder::default()),
            json!({"ok": true, "id": "q9", "notified": false, "routine": true})
        );
        let mut r = Recorder {
            fast: Some(json!({"ok": true, "fast": 1})),
            ..Default::default()
        };
        assert_eq!(apply(&ar, &cfg(), &mut r)["fast"], 1);
        let aj = act(
            "ask_user",
            "s",
            "STEWARD-JOB",
            json!({"text": format!("{JOB_REQUEST_PREFIX}x")}),
        );
        let mut r = Recorder {
            gate: Some(json!({"ok": false})),
            ..Default::default()
        };
        assert_eq!(apply(&aj, &cfg(), &mut r), json!({"ok": false}));
        assert!(r.calls.is_empty());
    }

    #[test]
    fn stale_and_escalate_and_lesson() {
        let a = act(
            "close_stale_answer",
            "p",
            "",
            json!({"question_id": "q1", "reason": "eski"}),
        );
        let mut r = Recorder {
            undelivered: true,
            kept: "written".into(),
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert_eq!(
            r.calls[1],
            "undeliverable q1 eski; cevap TOBEDECIDED.md'ye yazıldı"
        );
        let a = act("close_stale_answer", "p", "", json!({"question_id": "q1"}));
        let mut r = Recorder::default();
        apply(&a, &cfg(), &mut r);
        assert_eq!(r.calls[0], "delivered q1");
        let a = act("escalate_routine", "p", "", json!({"question_id": "q1"}));
        let mut r = Recorder {
            escalate_text: Some(format!("{BLOCKED_TEXT_PREFIX}x")),
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert!(r.calls[1].starts_with("notify [p] Beyin çözemedi: Takıldım: x"));
        assert_eq!(
            apply(&a, &cfg(), &mut Recorder::default())["error"],
            "not an open routine question"
        );
        let a = act("lesson_ack", "s", "", json!({"text": "zzz"}));
        assert_eq!(
            apply(&a, &cfg(), &mut Recorder::default())["skipped"],
            "bad ack"
        );
    }
}
