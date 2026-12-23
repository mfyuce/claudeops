//! C8d dilim 1: `_apply` uygulayıcılarının PORT tabanlı iskeleti (`py/claudeops/commands/web_steward.py` `_apply` 3889).
//!
//! Bu crate hâlâ gerçek tmux/ağ/db yazımı İÇERMEZ: her yan etki [`Effects`] portundan geçer. Test ve Y6 kuru koşusu
//! [`Recorder`] kullanır (çağrı günlüğü Python ile bayt bayt karşılaştırılır); gerçek bağlama (C2 tmux, C5b/C5c start/stop,
//! kimlik deposu yazımı) sonraki dilimlerdir. Bu dilimin kapsadığı türler: yalnız kayıt/bildirim olanlar (`auto_answer`,
//! `close_negative_answer`, `idea`, `set_phase`, `api_*`, `loop_break`, `ho_halted`, `wait_notice`, `handover_deferred`)
//! ve yerel tmux'a TEK satır gönderenler (`keepwarm`, `idle_nudge`/`owner_todo_move`/`todo_triage`, `nudge`).
//! Henüz bağlanmayanlar `{"ok": false, "error": "unimplemented kind <k>"}` döner (Python'daki "unknown action" DEĞİL).
use cops_steward_core::consts_gen::API_NUDGE_TEXT;
use cops_steward_core::consts_gen::OBSERVE_SKIPPED;
use cops_steward_core::consts_gen::{BLOCKED_TEXT_PREFIX, JOB_REQUEST_PREFIX};
use cops_steward_core::idletext::one_line;
use cops_steward_core::keepwarm::KEEPWARM_TEXT;
use cops_steward_core::lessons::{self, parse_ack};
use cops_steward_core::markers::reply_language_line;
use cops_steward_core::notify::ask_hint;
use cops_steward_core::types::Action;
use cops_steward_core::{advance, jobs};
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
    /// `Err` = depo yazılamadı (kayıt eylemi günlükte kalır, yeniden denenir).
    fn set_phase(&mut self, project: &str, phase: &str) -> Result<(), String>;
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
    fn job_marker_gate(&mut self, action: &Action, host: &str) -> Option<Value>;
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
    /// `_locate(name, projects, world)[0]`: oturumun uzak host'u ("" = yerel).
    fn locate_host(&mut self, name: &str) -> String;
    /// Uzak hedef için `_target(..., host=host, rt=rt)` kapıları: `Some(sonuç)` = reddedildi.
    fn remote_denied(&mut self, name: &str, kind: &str, host: &str) -> Option<Value>;
    /// `_remote_nudge(...)`.
    fn remote_nudge(&mut self, action: &Action, host: &str) -> Value;
    fn project_exists(&mut self, name: &str) -> bool;
    /// `sj.find_job(sj.load_jobs(paths), jid, svc)`.
    fn job_find(&mut self, jid: &Value, svc: &str) -> Option<Map<String, Value>>;
    /// `_already_sent(mark, sid, kind, ident)`: aynı şey daha önce gittiyse (mark çağrılarak) true.
    fn already_sent(&mut self, mark: &SentMark, kind: &str, ident: &str) -> bool;
    /// `_mark_after_send(mark, sid, kind, ident)`.
    fn mark_after_send(&mut self, mark: &SentMark, kind: &str, ident: &str);
    /// `_give_directive(...)`.
    fn give_directive(&mut self, req: &DirectiveReq) -> Value;
    /// `sj.mark_attempt(jid, svc)`: yeni deneme sayısı.
    fn job_mark_attempt(&mut self, jid: &Value, svc: &str) -> i64;
    /// `state.lessons_sent`.
    fn lessons_sent(&mut self) -> Vec<String>;
    fn lesson_mark_failed(&mut self, hashes: &[String]);
    /// Soru kaydı (cevap teslimi için).
    fn question(&mut self, id: &str) -> Option<AnswerQ>;
    fn now(&mut self) -> f64;
    /// `time.strftime("%Y-%m-%d", localtime(ts))`.
    fn fmt_day(&mut self, ts: f64) -> String;
    /// Cevap teslim hatası sayacı (`_ANSWER_FAILS` + geçici host hatası kısıtı): (deneme, bildirim gerekli).
    fn answer_fail_note(&mut self, id: &str, res: &Value) -> (i64, bool);
    fn answer_fail_clear(&mut self, id: &str);
    /// `no_work_reopen` durum yazımı: `no_work_paused`dan sil, `fresh_start` yaz, phase=planned.
    fn reopen_state(&mut self, project: &str);
    /// `run_tour(items, ...)`.
    fn run_tour(&mut self, items: &Value) -> Value;
    fn tour_fail_get(&mut self) -> i64;
    fn tour_fail_set(&mut self, n: i64);
    /// `brain_restart_for_stuck_input(cfg)`.
    fn brain_restart_for_stuck_input(&mut self) -> Value;
    /// YEREL oturum eylemi `handover|respawn|start|stop|idle_close` (spawn/kill/devir: gerçek bağ C5b/C5c; varsayılan RED).
    fn session_kind(&mut self, _action: &Action) -> Value {
        json!({"ok": false, "error": "unbound: session_kind"})
    }
    /// `_remote_snapshot(set(world.hosts.values()), now)`: uzak host devre kesicisi bu tick'i saymaya başlar.
    fn remote_tick_begin(&mut self, _now: f64) {}
    /// `_remote_tick_done(rt, paths)`.
    fn remote_tick_end(&mut self, _now: f64) {}
    /// `_persist_retry_step(sid)`: sahip cevabının kuyrukta bekleyen uzak yazımından vadesi gelmiş bir maddeyi dener.
    fn persist_retry_step(&mut self) {}
    /// Kontrollü kapatmanın yerel devir/durdurma kapıları bağlı mı (`shutdown_tick` yalnız o zaman koşar).
    fn shutdown_bound(&self) -> bool {
        false
    }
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
    /// son ek metin ("" = yok): ertelenmiş soruya yeni ek gelince bildirimde görünür
    pub extra: String,
}

/// `_already_sent`/`_mark_after_send` işaretçisi (Python'daki `mark` kapanışı).
#[derive(Debug, Clone, PartialEq)]
pub enum SentMark {
    Job {
        id: Value,
        service: String,
        stage: String,
    },
    Lesson {
        hashes: Vec<String>,
        lines: Vec<String>,
    },
    Advance {
        ids: Vec<String>,
    },
}

/// `_give_directive` çağrı bilgisi.
#[derive(Debug, Clone, PartialEq)]
pub struct DirectiveReq {
    pub project: String,
    pub text: String,
    pub answer: Option<String>,
    pub more: Vec<String>,
    pub start_if_stopped: bool,
    pub reason: String,
    pub session_name: String,
    pub host: String,
    pub actor: String,
    /// py `verify` (`_bg` kuyruklu teslim): `_send_verified`.
    pub verify: bool,
}

/// Cevap teslimi için soru kaydı.
#[derive(Debug, Clone)]
pub struct AnswerQ {
    pub id: String,
    pub project: String,
    pub answer: String,
    pub delivered_at: f64,
    pub answered_at: f64,
}

/// Cevap direktifi kapanış cümlesi (py `_answer_extra`): en eski bayat cevabın tarihi eklenir. 24 sa.
pub const STALE_ANSWER_SECONDS: f64 = 24.0 * 3600.0;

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

/// Kayıt eylemi depoya yazılamadı (kilit, disk): `tickpost` girdiyi günlükte tutar, sonraki tick yeniden dener.
pub const STORE_FAILED: &str = "store_failed";

fn store_failed(error: &str) -> Value {
    json!({"ok": false, "error": error, "code": STORE_FAILED})
}

/// Tek eylemi uygula (yerel hedef). Uzak (`host`) yollar sonraki dilim.
pub fn apply(action: &Action, cfg: &ApplyCfg, fx: &mut dyn Effects) -> Value {
    let k = action.kind.as_str();
    let name = action.name.as_str();
    let pl = &action.payload;
    let tr = cfg.lang != "en";
    let is_session_kind = OBSERVE_SKIPPED.contains(&k) && k != "tour";
    let host = if is_session_kind {
        fx.locate_host(name)
    } else {
        String::new()
    };
    if !host.is_empty() {
        if let Some(d) = fx.remote_denied(name, k, &host) {
            return d;
        }
    }
    let local = host.is_empty();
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
                if let Some(g) = fx.job_marker_gate(action, &host) {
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
            if outcome == "error" {
                return store_failed(&q.text); // soru YAZILMADI: "yeniden soruldu" sayılmaz, günlükte kalır
            }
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
            let extra = if q.extra.is_empty() {
                String::new()
            } else {
                format!("\n+ {}", q.extra)
            };
            let text = format!(
                "{} {}{extra}\n→ {}",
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
        "deliver_answer" => {
            let Some(q) = fx.question(s(pl, "question_id")) else {
                return json!({"ok": false, "error": "question gone"});
            };
            let more_ids: Vec<String> = pl
                .get("more_ids")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let mut all = vec![q.clone()];
            let mut more = Vec::new();
            for i in &more_ids {
                if let Some(m) = fx.question(i) {
                    if !m.answer.is_empty() && m.delivered_at == 0.0 {
                        more.push(m.id.clone());
                        all.push(m);
                    }
                }
            }
            let now = fx.now();
            let old: Vec<f64> = all
                .iter()
                .filter(|x| x.answered_at != 0.0 && now - x.answered_at > STALE_ANSWER_SECONDS)
                .map(|x| x.answered_at)
                .collect();
            let en = !tr;
            let mut extra = if en {
                "Continue according to the answer.".to_string()
            } else {
                "Cevaba göre devam et.".to_string()
            };
            if !old.is_empty() {
                let min = old.iter().cloned().fold(f64::INFINITY, f64::min);
                let day = fx.fmt_day(min);
                extra.push_str(&if en {
                    format!(" The answer dates from {day}: if it was already carried out since, do not redo it.")
                } else {
                    format!(" Cevap {day} tarihli: o günden beri uygulandıysa yeniden yapma.")
                });
            }
            if local {
                // deliver_answer kayıtsız oturuma da gider: yerel hedefte kapı yalnız uzakta (yukarıda) çalışır
            }
            let known = fx.project_exists(&q.project);
            let res = fx.give_directive(&DirectiveReq {
                project: q.project.clone(),
                text: extra,
                answer: Some(q.id.clone()),
                more,
                start_if_stopped: false,
                reason: "answer".into(),
                session_name: name.to_string(),
                host: host.clone(),
                actor: "engine".into(),
                verify: false,
            });
            if res.get("code").and_then(Value::as_str) == Some("question_open") {
                return res;
            }
            let ok = res.get("ok").map(truthy).unwrap_or(false);
            let err = res.get("error").map(py_str_or_empty).unwrap_or_default();
            let a120: String = q.answer.chars().take(120).collect();
            if !ok && !known {
                let kept = fx.preserve_undelivered_answer(&q.id);
                let why = if err.is_empty() {
                    "undeliverable".to_string()
                } else {
                    err.clone()
                };
                let why = why
                    + if kept == "written" || kept == "already" {
                        "; TOBEDECIDED.md'ye yazıldı"
                    } else {
                        ""
                    };
                fx.mark_undeliverable(&q.id, &why);
                fx.log_event(
                    "answer_undeliverable",
                    fields(&[
                        ("id", json!(q.id)),
                        ("session", json!(name)),
                        ("error", json!(err)),
                    ]),
                );
                let t = if tr {
                    format!(
                        "Cevabın {name} oturumuna İLETİLEMEDİ ({err}): [{}] {a120}",
                        q.id
                    )
                } else {
                    format!(
                        "Your answer could NOT be delivered to {name} ({err}): [{}] {a120}",
                        q.id
                    )
                };
                fx.notify(&t);
            }
            if !ok && known {
                let (n, alert) = fx.answer_fail_note(&q.id, &res);
                if alert {
                    fx.log_event(
                        "answer_delivery_failing",
                        fields(&[
                            ("id", json!(q.id)),
                            ("session", json!(name)),
                            ("tries", json!(n)),
                            ("error", json!(err)),
                        ]),
                    );
                    let t = if tr {
                        format!("Cevap {name} oturumuna {n} denemedir İLETİLEMİYOR ({err}): [{}] {a120}", q.id)
                    } else {
                        format!("Answer to {name} still NOT delivered after {n} tries ({err}): [{}] {a120}", q.id)
                    };
                    fx.notify(&t);
                }
            } else if ok {
                fx.answer_fail_clear(&q.id);
            }
            res
        }
        "deliver_job" => {
            if local {
                if let Some(d) = fx.target_denied(name, k) {
                    return d;
                }
            }
            let jid = pl.get("job_id").cloned().unwrap_or(Value::Null);
            let svc = s(pl, "service").to_string();
            let stage = match s(pl, "stage") {
                "" => "result".to_string(),
                x => x.to_string(),
            };
            let Some(job) = fx.job_find(&jid, &svc) else {
                return json!({"ok": false, "error": "job gone"});
            };
            match jobs::pending_stage(&job) {
                Ok(st) if st == stage => {}
                Ok(_) => return json!({"ok": true, "skipped": "already delivered"}),
                Err(e) => return json!({"ok": false, "error": e.to_string()}),
            }
            let project = job.get("project").map(py_str_or_empty).unwrap_or_default();
            if !fx.project_exists(&project) {
                return json!({"ok": false, "error": "not a steward project"});
            }
            let mark = SentMark::Job {
                id: jid.clone(),
                service: svc.clone(),
                stage: stage.clone(),
            };
            let ident = format!("{svc}#{}", py_str(&jid));
            let kind = format!("job:{stage}");
            if fx.already_sent(&mark, &kind, &ident) {
                return json!({"ok": true, "skipped": "already sent"});
            }
            let text = match jobs::build_job_message(&job, &stage, &cfg.lang) {
                Ok(t) => t,
                Err(e) => return json!({"ok": false, "error": e.to_string()}),
            };
            let res = fx.give_directive(&DirectiveReq {
                project: project.clone(),
                text,
                answer: None,
                more: vec![],
                start_if_stopped: false,
                reason: "job".into(),
                session_name: name.to_string(),
                host: host.clone(),
                actor: "engine".into(),
                verify: false,
            });
            let ok = res.get("ok").map(truthy).unwrap_or(false);
            if ok {
                fx.mark_after_send(&mark, &kind, &ident);
                fx.log_event(
                    "job_delivered",
                    fields(&[
                        ("service", json!(svc)),
                        ("id", jid.clone()),
                        ("project", json!(project)),
                        ("stage", json!(stage)),
                        ("session", json!(name)),
                    ]),
                );
            } else if res.get("code").and_then(Value::as_str) != Some("question_open")
                && fx.job_mark_attempt(&jid, &svc) >= jobs::DELIVER_MAX_ATTEMPTS
            {
                fx.log_event(
                    "job_undeliverable",
                    fields(&[
                        ("service", json!(svc)),
                        ("id", jid.clone()),
                        ("project", json!(project)),
                        (
                            "error",
                            json!(res.get("error").map(py_str_or_empty).unwrap_or_default()),
                        ),
                    ]),
                );
            }
            res
        }
        "deliver_lesson" => {
            if local {
                if let Some(d) = fx.target_denied(name, k) {
                    return d;
                }
            }
            let strs = |key: &str| -> Vec<String> {
                pl.get(key)
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(py_str).collect())
                    .unwrap_or_default()
            };
            let (mut hashes, mut lines) = (strs("hashes"), strs("lines"));
            let project = s(pl, "project").to_string();
            if !fx.project_exists(&project) || hashes.is_empty() || lines.is_empty() {
                return json!({"ok": false, "error": "not a steward project"});
            }
            let mut ident = hashes.join(",");
            let mut mark = SentMark::Lesson {
                hashes: hashes.clone(),
                lines: lines.clone(),
            };
            if fx.already_sent(&mark, "lesson", &ident) {
                return json!({"ok": true, "skipped": "already sent"});
            }
            let sent_now = fx.lessons_sent();
            let keep: Vec<(String, String)> = hashes
                .iter()
                .cloned()
                .zip(lines.iter().cloned())
                .filter(|(h, _)| !sent_now.contains(h))
                .collect();
            if keep.is_empty() {
                return json!({"ok": true, "skipped": "already sent"});
            }
            if keep.len() != hashes.len() {
                hashes = keep.iter().map(|(h, _)| h.clone()).collect();
                lines = keep.iter().map(|(_, l)| l.clone()).collect();
                ident = hashes.join(",");
                mark = SentMark::Lesson {
                    hashes: hashes.clone(),
                    lines: lines.clone(),
                };
            }
            let text = lessons::build_lesson_message(&lines, &cfg.lang, Some(&hashes));
            let res = fx.give_directive(&DirectiveReq {
                project: project.clone(),
                text,
                answer: None,
                more: vec![],
                start_if_stopped: false,
                reason: "lesson".into(),
                session_name: name.to_string(),
                host: host.clone(),
                actor: "engine".into(),
                verify: false,
            });
            if res.get("ok").map(truthy).unwrap_or(false) {
                fx.mark_after_send(&mark, "lesson", &ident);
                fx.log_event(
                    "lesson_delivered",
                    fields(&[
                        ("project", json!(project)),
                        ("session", json!(name)),
                        ("n", json!(hashes.len())),
                    ]),
                );
            } else if res.get("code").and_then(Value::as_str) != Some("question_open") {
                fx.lesson_mark_failed(&hashes);
            }
            res
        }
        "deliver_findings" => {
            if local {
                if let Some(d) = fx.target_denied(name, k) {
                    return d;
                }
            }
            let rows: Vec<Map<String, Value>> = pl
                .get("rows")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|r| r.as_object())
                        .filter(|r| r.get("id").map(truthy).unwrap_or(false))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let project = s(pl, "project").to_string();
            if !fx.project_exists(&project) || rows.is_empty() {
                return json!({"ok": false, "error": "not a steward project"});
            }
            let fids: Vec<String> = rows.iter().map(|r| py_str(&r["id"])).collect();
            let ident = fids.join(",");
            let mark = SentMark::Advance { ids: fids.clone() };
            if fx.already_sent(&mark, "advance", &ident) {
                return json!({"ok": true, "skipped": "already sent"});
            }
            let text = match advance::build_advance_message(&rows, &cfg.lang) {
                Ok(t) => t,
                Err(e) => return json!({"ok": false, "error": e.to_string()}),
            };
            let res = fx.give_directive(&DirectiveReq {
                project: project.clone(),
                text,
                answer: None,
                more: vec![],
                start_if_stopped: false,
                reason: "advance".into(),
                session_name: name.to_string(),
                host: host.clone(),
                actor: "engine".into(),
                verify: false,
            });
            if res.get("ok").map(truthy).unwrap_or(false) {
                fx.mark_after_send(&mark, "advance", &ident);
                fx.log_event(
                    "findings_advanced",
                    fields(&[
                        ("project", json!(project)),
                        ("session", json!(name)),
                        ("n", json!(fids.len())),
                        ("ids", json!(fids)),
                    ]),
                );
            }
            res
        }
        "no_work_reopen" => {
            let project = match s(pl, "project") {
                "" => name,
                p => p,
            };
            if !fx.project_exists(project) {
                return json!({"ok": false, "error": "not a steward project"});
            }
            fx.reopen_state(project);
            fx.log_event(
                "no_work_reopen",
                fields(&[
                    ("name", json!(project)),
                    ("project", json!(project)),
                    ("trigger", json!(s(pl, "trigger"))),
                ]),
            );
            let qid = s(pl, "question_id");
            let answer = if qid.is_empty() {
                None
            } else {
                fx.question(qid).map(|q| q.id)
            };
            fx.give_directive(&DirectiveReq {
                project: project.to_string(),
                text: String::new(),
                answer,
                more: vec![],
                start_if_stopped: true,
                reason: "no_work_reopen".into(),
                session_name: String::new(),
                host: host.clone(),
                actor: "engine".into(),
                verify: false,
            })
        }
        "tour" => {
            let res = fx.run_tour(pl.get("items").unwrap_or(&Value::Null));
            if res.get("ok").map(truthy).unwrap_or(false) {
                if fx.tour_fail_get() != 0 {
                    fx.tour_fail_set(0);
                }
                return res;
            }
            if matches!(
                res.get("code").and_then(Value::as_str),
                Some("question_open") | Some("waiting_for")
            ) {
                return res;
            }
            let fails = fx.tour_fail_get() + 1;
            fx.tour_fail_set(fails);
            if fails >= TOUR_FAILS_BEFORE_RESTART {
                fx.log_event(
                    "brain_unstick",
                    fields(&[
                        ("fails", json!(fails)),
                        (
                            "error",
                            json!(res.get("error").map(py_str_or_empty).unwrap_or_default()),
                        ),
                    ]),
                );
                let rb = fx.brain_restart_for_stuck_input();
                fx.tour_fail_set(0);
                let mut r = res.as_object().cloned().unwrap_or_default();
                r.insert(
                    "restarted".into(),
                    json!(rb.get("ok").map(truthy).unwrap_or(false)),
                );
                return Value::Object(r);
            }
            res
        }
        "idea" => {
            let id = fx.add_idea(s(pl, "text"), name);
            if id.is_empty() {
                return store_failed("idea was not saved");
            }
            json!({"ok": true, "id": id})
        }
        "set_phase" => match fx.set_phase(name, s(pl, "phase")) {
            Ok(()) => json!({"ok": true}),
            Err(e) => store_failed(&e),
        },
        "keepwarm" => {
            let text = match s(pl, "text") {
                "" => KEEPWARM_TEXT,
                t => t,
            };
            if local {
                if let Some(d) = fx.target_denied(name, k) {
                    return d;
                }
            } else {
                return json!({"ok": false, "error": "not a local running tmux session"});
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
            if local {
                if let Some(d) = fx.target_denied(name, k) {
                    return d;
                }
            } else {
                return json!({"ok": false, "error": "not a local running tmux session"});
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
            if !local {
                return fx.remote_nudge(action, &host);
            }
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
        "handover" | "respawn" | "start" | "stop" | "idle_close" => {
            if local {
                fx.session_kind(action)
            } else {
                json!({"ok": false, "error": "unbound: remote session action", "host": host})
            }
        }
        other => json!({"ok": false, "error": format!("unimplemented kind {other}")}),
    }
}

/// Python `str(x or "")`.
fn py_str_or_empty(v: &Value) -> String {
    if truthy(v) {
        py_str(v)
    } else {
        String::new()
    }
}

/// py: `TOUR_FAILS_BEFORE_RESTART`.
pub const TOUR_FAILS_BEFORE_RESTART: i64 = 2;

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
    /// sorunun son ek metni
    pub ask_extra: String,
    pub gate: Option<Value>,
    pub fast: Option<Value>,
    pub escalate_text: Option<String>,
    pub undelivered: bool,
    pub kept: String,
    pub lesson_wrote: bool,
    pub host: String,
    pub remote_denied: Option<Value>,
    pub remote_nudge_res: Option<Value>,
    pub unknown_projects: Vec<String>,
    pub jobs: Vec<Map<String, Value>>,
    pub already: bool,
    pub directive_res: Option<Value>,
    pub attempts: i64,
    pub lessons_sent_v: Vec<String>,
    pub questions: Vec<AnswerQ>,
    pub now_v: f64,
    pub fail_note: (i64, bool),
    pub tour_res: Option<Value>,
    pub tour_fail: i64,
    pub brain_ok: bool,
    /// Yapısal çağrı günlüğü (Python `_apply` sahte yan etki günlüğüyle bayt bayt karşılaştırılır).
    pub j: Vec<Value>,
}

impl Recorder {
    /// `fixtures/apply_golden.json` vaka kurulumundan.
    pub fn from_setup(v: &Value) -> Recorder {
        let b = |k: &str| v[k].as_bool().unwrap_or(false);
        let strs = |k: &str| -> Vec<String> {
            v[k].as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default()
        };
        let opt = |k: &str| {
            if v[k].is_null() {
                None
            } else {
                Some(v[k].clone())
            }
        };
        let qs = v["questions"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|q| AnswerQ {
                        id: q["id"].as_str().unwrap_or("").into(),
                        project: q["project"].as_str().unwrap_or("").into(),
                        answer: q["answer"].as_str().unwrap_or("").into(),
                        delivered_at: q["delivered_at"].as_f64().unwrap_or(0.0),
                        answered_at: q["answered_at"].as_f64().unwrap_or(0.0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let ar = &v["ask_result"];
        Recorder {
            known_questions: strs("known_questions"),
            tmux_sessions: strs("tmux"),
            dialog: opt("dialog"),
            typed: b("typed"),
            send_ok: Some(v.get("send_ok").and_then(Value::as_bool).unwrap_or(true)),
            denied: opt("denied"),
            notify_ok: v.get("notify_ok").and_then(Value::as_bool).unwrap_or(true),
            ask_result: ar.as_array().map(|a| {
                (
                    a[0].as_str().unwrap_or("").into(),
                    a[1].as_bool().unwrap_or(false),
                    a[2].as_str().unwrap_or("").into(),
                )
            }),
            ask_extra: v["ask_extra"].as_str().unwrap_or("").into(),
            gate: opt("gate"),
            fast: opt("fast"),
            escalate_text: v["escalate_text"].as_str().map(String::from),
            undelivered: b("undelivered"),
            kept: v["kept"].as_str().unwrap_or("").into(),
            lesson_wrote: b("lesson_wrote"),
            host: v["host"].as_str().unwrap_or("").into(),
            remote_denied: opt("remote_denied"),
            unknown_projects: strs("unknown_projects"),
            directive_res: opt("directive_res"),
            questions: qs,
            now_v: v["now"].as_f64().unwrap_or(0.0),
            fail_note: (
                v["fail_note"][0].as_i64().unwrap_or(0),
                v["fail_note"][1].as_bool().unwrap_or(false),
            ),
            tour_res: opt("tour_res"),
            tour_fail: v["tour_fail"].as_i64().unwrap_or(0),
            brain_ok: b("brain_ok"),
            already: b("already"),
            attempts: v["attempts"].as_i64().unwrap_or(0),
            lessons_sent_v: strs("lessons_sent"),
            jobs: v["jobs"]
                .as_array()
                .map(|a| a.iter().filter_map(|j| j.as_object().cloned()).collect())
                .unwrap_or_default(),
            ..Default::default()
        }
    }
}

impl Effects for Recorder {
    fn log_event(&mut self, event: &str, fields: Vec<(String, Value)>) {
        {
            let m: Map<String, Value> = fields.iter().cloned().collect();
            self.j.push(json!(["log", event, m]));
        }
        let m: Map<String, Value> = fields.into_iter().collect();
        self.calls.push(format!("log {event} {}", Value::Object(m)));
    }
    fn notify(&mut self, text: &str) -> bool {
        self.j.push(json!(["notify", text]));
        self.calls.push(format!("notify {text}"));
        self.notify_ok
    }
    fn answer_question(&mut self, id: &str, answer: &str, by: &str) -> Option<String> {
        self.j.push(json!(["answer", id, answer, by]));
        self.calls.push(format!("answer {id} {answer} {by}"));
        self.known_questions
            .iter()
            .any(|q| q == id)
            .then(|| id.to_string())
    }
    fn mark_delivered(&mut self, id: &str) {
        self.j.push(json!(["delivered", id]));
        self.calls.push(format!("delivered {id}"));
    }
    fn add_question(&mut self, project: &str, text: &str, source: &str, routine: bool) {
        self.j
            .push(json!(["add_question", project, text, source, routine]));
        self.calls
            .push(format!("add_question {project} {text} {source} {routine}"));
    }
    fn add_idea(&mut self, text: &str, source: &str) -> String {
        self.j.push(json!(["add_idea", text, source]));
        self.calls.push(format!("add_idea {text} {source}"));
        "i1".into()
    }
    fn set_phase(&mut self, project: &str, phase: &str) -> Result<(), String> {
        self.j.push(json!(["phase", project, phase]));
        self.calls.push(format!("phase {project} {phase}"));
        Ok(())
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
        self.j.push(json!(["send", name, text]));
        self.calls.push(format!("send {name} {text}"));
        self.send_ok.unwrap_or(true)
    }
    fn send_fail_result(&mut self, name: &str) -> Value {
        json!({"ok": false, "error": format!("send failed {name}")})
    }
    fn target_denied(&mut self, _name: &str, _kind: &str) -> Option<Value> {
        self.denied.clone()
    }
    fn locate_host(&mut self, _name: &str) -> String {
        self.host.clone()
    }
    fn remote_denied(&mut self, _n: &str, _k: &str, _h: &str) -> Option<Value> {
        self.remote_denied.clone()
    }
    fn remote_nudge(&mut self, _a: &Action, host: &str) -> Value {
        self.j.push(json!(["remote_nudge", host]));
        self.calls.push(format!("remote_nudge {host}"));
        self.remote_nudge_res
            .clone()
            .unwrap_or(json!({"ok": true, "host": host}))
    }
    fn project_exists(&mut self, name: &str) -> bool {
        !self.unknown_projects.iter().any(|p| p == name)
    }
    fn job_find(&mut self, jid: &Value, _svc: &str) -> Option<Map<String, Value>> {
        self.jobs.iter().find(|j| j.get("id") == Some(jid)).cloned()
    }
    fn already_sent(&mut self, mark: &SentMark, kind: &str, ident: &str) -> bool {
        self.j.push(json!(["already_sent", kind, ident]));
        self.calls
            .push(format!("already_sent {kind} {ident} {mark:?}"));
        self.already
    }
    fn mark_after_send(&mut self, _mark: &SentMark, kind: &str, ident: &str) {
        self.j.push(json!(["mark_after_send", kind, ident]));
        self.calls.push(format!("mark_after_send {kind} {ident}"));
    }
    fn give_directive(&mut self, r: &DirectiveReq) -> Value {
        self.j.push(json!([
            "directive",
            r.project,
            r.text,
            r.answer,
            r.more,
            r.start_if_stopped,
            r.reason,
            r.session_name,
            r.host,
            r.actor
        ]));
        self.calls.push(format!(
            "directive {} {:?} {:?} {:?} {} {} {} {} {}",
            r.project,
            r.text,
            r.answer,
            r.more,
            r.start_if_stopped,
            r.reason,
            r.session_name,
            r.host,
            r.actor
        ));
        self.directive_res.clone().unwrap_or(json!({"ok": true}))
    }
    fn job_mark_attempt(&mut self, _jid: &Value, _svc: &str) -> i64 {
        self.attempts
    }
    fn lessons_sent(&mut self) -> Vec<String> {
        self.lessons_sent_v.clone()
    }
    fn lesson_mark_failed(&mut self, hashes: &[String]) {
        self.j.push(json!(["lesson_failed", hashes]));
        self.calls
            .push(format!("lesson_failed {}", hashes.join(",")));
    }
    fn question(&mut self, id: &str) -> Option<AnswerQ> {
        self.questions.iter().find(|q| q.id == id).cloned()
    }
    fn now(&mut self) -> f64 {
        self.now_v
    }
    fn fmt_day(&mut self, ts: f64) -> String {
        chrono::DateTime::from_timestamp(ts as i64, 0)
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    }
    fn answer_fail_note(&mut self, id: &str, _res: &Value) -> (i64, bool) {
        self.calls.push(format!("fail_note {id}"));
        self.fail_note
    }
    fn answer_fail_clear(&mut self, id: &str) {
        self.calls.push(format!("fail_clear {id}"));
    }
    fn reopen_state(&mut self, project: &str) {
        self.j.push(json!(["state_save"]));
        self.j.push(json!(["phase", project, "planned"]));
        self.calls.push(format!("reopen_state {project}"));
    }
    fn run_tour(&mut self, _items: &Value) -> Value {
        self.j.push(json!(["run_tour"]));
        self.calls.push("run_tour".into());
        self.tour_res.clone().unwrap_or(json!({"ok": true}))
    }
    fn tour_fail_get(&mut self) -> i64 {
        self.tour_fail
    }
    fn tour_fail_set(&mut self, n: i64) {
        self.j.push(json!(["tour_fail_set", n]));
        self.calls.push(format!("tour_fail_set {n}"));
        self.tour_fail = n;
    }
    fn brain_restart_for_stuck_input(&mut self) -> Value {
        self.j.push(json!(["brain_restart"]));
        self.calls.push("brain_restart".into());
        json!({"ok": self.brain_ok})
    }
    fn add_question_ex(&mut self, req: &QuestionReq) -> (QuestionRec, String) {
        self.j.push(json!([
            "add_question_ex",
            req.project,
            req.text,
            req.source,
            req.routine,
            req.detail
        ]));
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
                extra: self.ask_extra.clone(),
            },
            out,
        )
    }
    fn auto_detail(&mut self, id: &str) {
        self.j.push(json!(["auto_detail", id]));
        self.calls.push(format!("auto_detail {id}"));
    }
    fn job_marker_gate(&mut self, _a: &Action, _host: &str) -> Option<Value> {
        self.gate.clone()
    }
    fn job_fast_path(&mut self, _a: &Action, _q: &QuestionRec) -> Option<Value> {
        self.fast.clone()
    }
    fn ask_prefix(&mut self, project: &str) -> String {
        format!("[{project}]")
    }
    fn escalate_routine(&mut self, id: &str) -> Option<QuestionRec> {
        self.j.push(json!(["escalate", id]));
        self.calls.push(format!("escalate {id}"));
        self.escalate_text.clone().map(|t| QuestionRec {
            id: id.into(),
            project: "p".into(),
            text: t,
            status: "open".into(),
            routine: false,
            extra: String::new(),
        })
    }
    fn undelivered_answer(&mut self, _id: &str) -> bool {
        self.undelivered
    }
    fn preserve_undelivered_answer(&mut self, id: &str) -> String {
        self.j.push(json!(["preserve", id]));
        self.calls.push(format!("preserve {id}"));
        self.kept.clone()
    }
    fn mark_undeliverable(&mut self, id: &str, why: &str) {
        self.j.push(json!(["undeliverable", id, why]));
        self.calls.push(format!("undeliverable {id} {why}"));
    }
    fn lesson_mark_done(&mut self, id: &str, status: &str, note: &str, session: &str) -> bool {
        self.j
            .push(json!(["lesson_done", id, status, note, session]));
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
        let a = act("bogus", "s", "", json!({}));
        assert_eq!(
            apply(&a, &cfg(), &mut Recorder::default())["error"],
            "unimplemented kind bogus"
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

    fn q(id: &str, project: &str, answered_at: f64) -> AnswerQ {
        AnswerQ {
            id: id.into(),
            project: project.into(),
            answer: "evet".into(),
            delivered_at: 0.0,
            answered_at,
        }
    }

    #[test]
    fn deliver_answer_stale_date_and_failures() {
        let a = act(
            "deliver_answer",
            "s",
            "",
            json!({"question_id": "q1", "more_ids": ["q2", "qx"]}),
        );
        let mut r = Recorder {
            questions: vec![q("q1", "p", 100.0), q("q2", "p", 0.0)],
            now_v: 100.0 + 90000.0,
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r), json!({"ok": true}));
        assert!(r.calls[0].contains("\"Cevaba göre devam et. Cevap 1970-01-01 tarihli: o günden beri uygulandıysa yeniden yapma.\""));
        assert!(r.calls[0].contains("Some(\"q1\") [\"q2\"] false answer s  engine"));
        assert_eq!(r.calls[1], "fail_clear q1");
        // kayıtsız proje + başarısız
        let mut r = Recorder {
            questions: vec![q("q1", "p", 0.0)],
            unknown_projects: vec!["p".into()],
            directive_res: Some(json!({"ok": false, "error": "send failed"})),
            kept: "written".into(),
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert_eq!(r.calls[1], "preserve q1");
        assert_eq!(
            r.calls[2],
            "undeliverable q1 send failed; TOBEDECIDED.md'ye yazıldı"
        );
        assert!(r.calls[4]
            .starts_with("notify Cevabın s oturumuna İLETİLEMEDİ (send failed): [q1] evet"));
        // kayıtlı proje + eşik
        let mut r = Recorder {
            questions: vec![q("q1", "p", 0.0)],
            directive_res: Some(json!({"ok": false, "error": "x"})),
            fail_note: (3, true),
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert!(r.calls[3].starts_with("notify Cevap s oturumuna 3 denemedir"));
        // diyalog açık: dokunulmaz
        let mut r = Recorder {
            questions: vec![q("q1", "p", 0.0)],
            directive_res: Some(json!({"ok": false, "code": "question_open"})),
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert_eq!(r.calls.len(), 1);
        assert_eq!(
            apply(&a, &cfg(), &mut Recorder::default())["error"],
            "question gone"
        );
    }

    #[test]
    fn deliver_lesson_partial_and_fail() {
        let a = act(
            "deliver_lesson",
            "s",
            "",
            json!({"project": "p", "hashes": ["a", "b"], "lines": ["l1", "l2"]}),
        );
        let mut r = Recorder {
            lessons_sent_v: vec!["a".into()],
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r), json!({"ok": true}));
        assert!(r.calls[1].starts_with("directive p "));
        assert!(r.calls[1].contains("false lesson s  engine"));
        assert_eq!(r.calls[2], "mark_after_send lesson b");
        let mut r = Recorder {
            lessons_sent_v: vec!["a".into(), "b".into()],
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r)["skipped"], "already sent");
        let mut r = Recorder {
            directive_res: Some(json!({"ok": false})),
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert_eq!(r.calls.last().unwrap(), "lesson_failed a,b");
        let mut r = Recorder {
            already: true,
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r)["skipped"], "already sent");
    }

    #[test]
    fn deliver_job_stages() {
        let job = json!({"id": 7, "project": "p", "kind": "embed", "state": "done"})
            .as_object()
            .cloned()
            .unwrap();
        let a = act(
            "deliver_job",
            "s",
            "",
            json!({"job_id": 7, "service": "varaka", "stage": "result"}),
        );
        assert_eq!(
            apply(&a, &cfg(), &mut Recorder::default())["error"],
            "job gone"
        );
        let mut done = job.clone();
        done.insert("delivered".into(), json!(true));
        let mut r = Recorder {
            jobs: vec![done],
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r)["skipped"], "already delivered");
        let mut r = Recorder {
            jobs: vec![job.clone()],
            directive_res: Some(json!({"ok": false, "error": "e"})),
            attempts: 5,
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert!(r
            .calls
            .last()
            .unwrap()
            .starts_with("log job_undeliverable "));
        let mut r = Recorder {
            jobs: vec![job],
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert!(r
            .calls
            .iter()
            .any(|c| c == "mark_after_send job:result varaka#7"));
        assert!(r.calls.last().unwrap().starts_with("log job_delivered "));
    }

    #[test]
    fn no_work_reopen_and_tour() {
        let a = act(
            "no_work_reopen",
            "p",
            "",
            json!({"trigger": "todo", "question_id": "q1"}),
        );
        let mut r = Recorder {
            questions: vec![q("q1", "p", 0.0)],
            ..Default::default()
        };
        apply(&a, &cfg(), &mut r);
        assert_eq!(r.calls[0], "reopen_state p");
        assert!(r.calls[1].starts_with(
            "log no_work_reopen {\"name\":\"p\",\"project\":\"p\",\"trigger\":\"todo\"}"
        ));
        assert!(r.calls[2].contains("Some(\"q1\") [] true no_work_reopen  "));
        let mut r = Recorder {
            unknown_projects: vec!["p".into()],
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r)["error"], "not a steward project");
        let t = act("tour", "degnekci", "", json!({"items": []}));
        let mut r = Recorder {
            tour_res: Some(json!({"ok": false, "error": "e"})),
            tour_fail: 1,
            brain_ok: true,
            ..Default::default()
        };
        let v = apply(&t, &cfg(), &mut r);
        assert_eq!(v["restarted"], true);
        assert_eq!(r.calls[1], "tour_fail_set 2");
        assert!(r.calls.contains(&"tour_fail_set 0".to_string()));
        let mut r = Recorder {
            tour_res: Some(json!({"ok": false, "code": "waiting_for"})),
            ..Default::default()
        };
        apply(&t, &cfg(), &mut r);
        assert_eq!(r.calls, vec!["run_tour".to_string()]);
    }

    #[test]
    fn remote_gates() {
        let a = act("nudge", "s", "", json!({"n": 1}));
        let mut r = Recorder {
            host: "ulak".into(),
            ..Default::default()
        };
        assert_eq!(
            apply(&a, &cfg(), &mut r),
            json!({"ok": true, "host": "ulak"})
        );
        let mut r = Recorder {
            host: "ulak".into(),
            remote_denied: Some(json!({"ok": false, "error": "host_down"})),
            ..Default::default()
        };
        assert_eq!(apply(&a, &cfg(), &mut r)["error"], "host_down");
        let k = act("keepwarm", "s", "", json!({}));
        let mut r = Recorder {
            host: "ulak".into(),
            tmux_sessions: vec!["s".into()],
            ..Default::default()
        };
        assert_eq!(
            apply(&k, &cfg(), &mut r)["error"],
            "not a local running tmux session"
        );
        assert!(r.calls.is_empty());
    }
}
