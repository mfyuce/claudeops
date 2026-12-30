//! C8d dilim 30: YEREL oturum eylemleri `handover` / `respawn` / `start` / `stop` / `idle_close` (`_apply` kolları; `_local_handover`,
//! `_respawn_local`, `_note_respawn`, `_undo_refused_handover`, `_waiting_refusal`, keepwarm/iş-yok durdurma zinciri). Spawn/kill/devir
//! gönderimi [`SessOps`] sahte kapısı (gerçek: C5b/C5c + `cops-ep-session` kill kuralı). Uzak kol YOK (RED). Anahtar KAPALI.
use super::*;
use crate::localsess::LocalSess;
use cops_steward_core::types::Action;

/// py `RESPAWN_FAIL_ALERT`.
pub const RESPAWN_FAIL_ALERT: i64 = 3;

/// Oturumu açan/kapatan/devir ileten dış bağımlılıklar.
pub trait SessOps {
    /// `_running(name)` (TAM ad).
    fn running(&mut self, name: &str) -> Option<LocalSess>;
    /// `_session_waiting(s)`: "" = beklemiyor.
    fn session_waiting(&mut self, s: &LocalSess) -> String;
    /// `_resolved_local_name(name, sid)`.
    fn resolved_local_name(&mut self, name: &str) -> String;
    /// `_act("handover", real, lang=, extra=)`.
    fn act_handover(&mut self, name: &str, extra: &str) -> Value;
    /// `_act("stop", name, lang=, exact=True)`.
    fn act_stop(&mut self, name: &str, exact: bool) -> Value;
    /// `brain_start(cfg, fresh=True)`.
    fn brain_start_fresh(&mut self) -> Value;
    /// `_main_model_effort(project, cfg, name)`.
    fn main_model_effort(&mut self, project: &str, name: &str) -> (String, String);
    /// `_ensure_running(name, model=, effort=, lang=, fresh=True, sid=, exact=True)`.
    fn ensure_running_fresh_exact(&mut self, name: &str, model: &str, effort: &str) -> Value;
    /// `sw.mark_card_stale(project)`.
    fn mark_card_stale(&mut self, project: &str);
    /// `"periodic" in labels.labels_of(project)`.
    fn has_periodic_label(&mut self, project: &str) -> bool;
    /// `_give_directive` yerine geçecek kanca (test); `None` = gerçek akış.
    fn give_directive(&mut self, _req: &DirectiveReq) -> Option<Value> {
        None
    }
}

fn truthy(v: &Value, k: &str) -> bool {
    v.get(k).is_some_and(cops_steward_core::pyc::truthy)
}

fn s_of(v: &Value, k: &str) -> String {
    v.get(k)
        .filter(|x| cops_steward_core::pyc::truthy(x))
        .map(cops_steward_core::pyc::str_of)
        .unwrap_or_default()
}

impl RealEffects {
    pub(super) fn session_kind_impl(&mut self, a: &Action) -> Value {
        let Some(mut ops) = self.sess.take() else {
            return unbound("session_kind");
        };
        let out = self.session_kind_with(a, ops.as_mut());
        self.sess = Some(ops);
        out
    }

    fn waiting_refusal(
        &mut self,
        ops: &mut dyn SessOps,
        name: &str,
        kind: &str,
        now: f64,
    ) -> Option<Value> {
        let s = ops.running(name)?;
        let waiting = ops.session_waiting(&s);
        if waiting.is_empty() {
            return None;
        }
        self.w.log(
            "close_refused_waiting",
            vec![
                ("name", Json::from(s.name.as_str())),
                ("reason", Json::from(waiting.as_str())),
                ("kind", Json::from(kind)),
            ],
            now,
        );
        Some(
            json!({"ok": false, "code": "waiting_for", "name": s.name, "waiting_for": waiting,
            "error": format!("waiting_for: {} is waiting on a dialog ({waiting}); not closed or restarted. The owner has to answer it in the session's terminal.", s.name)}),
        )
    }

    fn session_kind_with(&mut self, a: &Action, ops: &mut dyn SessOps) -> Value {
        let now = (self.clock)();
        let (k, name) = (a.kind.as_str(), a.name.as_str());
        let cfg = self.gate.as_ref().map(|g| g.cfg.clone());
        let Some(cfg) = cfg else {
            return unbound("session_kind");
        };
        if k == "idle_close" {
            let mode = s_of(&json!(a.payload), "mode");
            if !matches!(mode.as_str(), "handover" | "respawn" | "stop")
                || !self.locate_host(name).is_empty()
            {
                return json!({"ok": false, "error": "unsupported idle_close"});
            }
            let sub = Action {
                kind: mode.clone(),
                name: name.into(),
                reason: a.reason.clone(),
                payload: Map::new(),
            };
            let res = self.session_kind_with(&sub, ops);
            let pl = &a.payload;
            let g = |k2: &str| pl.get(k2).cloned().unwrap_or(Value::Null);
            let ok = truthy(&res, "ok");
            self.w.log(
                "idle_close",
                vec![
                    ("name", Json::from(name)),
                    ("ok", Json::from(ok)),
                    ("mode", Json::from(mode.as_str())),
                    ("project", jv(&g("project"))),
                    ("idle_secs", jv(&g("idle_secs"))),
                    ("marker", jv(&g("marker"))),
                    ("pause", jv(&g("pause"))),
                    ("next", jv(&g("next"))),
                ],
                now,
            );
            let project = s_of(&json!(pl), "project");
            if ok
                && pl.get("pause").is_some_and(cops_steward_core::pyc::truthy)
                && !project.is_empty()
            {
                let mut f = Map::new();
                f.insert("phase".into(), json!("paused"));
                let _ = self.w.upsert_project_fields(&project, f, now);
            }
            if ok
                && pl.get("marker").and_then(Value::as_str) == Some("turn_failed")
                && !project.is_empty()
            {
                let what = if pl.get("pause").is_some_and(cops_steward_core::pyc::truthy) {
                    "dürtmeyi kestim, oturumu kapattım ve projeyi paused yaptım (aksi halde cadence aynı hatalı oturumu yeniden açardı). Model/uç nokta/anahtar ayarı mı bozuk? Öneri: ayarı düzelt, sonra `steward set <proje> --phase planned`."
                } else {
                    "oturumu kapattım; proje 'yalnız görev' olduğu için fazı değiştirmedim, sıradaki periyodik tur yeniden açar. Model/uç nokta/anahtar ayarı mı bozuk? Öneri: ayarı düzelt."
                };
                let n = cops_steward_core::pyc::str_of(pl.get("n").unwrap_or(&Value::Null));
                let text = format!("{name} oturumu ardışık {n} başarısız model turu verdi (HTTP hatası/'This turn failed'); {what}");
                Effects::add_question(self, &project, &text, "engine", false);
            }
            return res;
        }
        if matches!(k, "handover" | "respawn" | "stop") {
            if let Some(d) = Effects::target_denied(self, name, k) {
                if k == "handover" {
                    self.undo_handover(name); // kapı reddetti: mesaj gitmedi
                }
                return d;
            }
        }
        if matches!(k, "stop" | "respawn") {
            if let Some(h) = self.waiting_refusal(ops, name, k, now) {
                return h;
            }
        }
        match k {
            "handover" => {
                let real = ops.resolved_local_name(name);
                let project = self.gate.as_ref().and_then(|g| {
                    g.with_env(&self.projects, now, |env| {
                        crate::gate::project_for_session(env, &real).map(|p| p.name.clone())
                    })
                });
                let questions = self.w.reader().questions(&self.sid).unwrap_or_default();
                let extra = cops_steward_core::notify::handover_questions_note(
                    &questions,
                    &real,
                    &self.lang,
                    project.as_deref().unwrap_or(name),
                );
                let res = ops.act_handover(&real, &extra);
                self.undo_refused_handover(name, &res);
                res
            }
            "respawn" => {
                let note = s_of(&json!(a.payload), "card_note");
                let res = self.respawn_local(ops, name, &cfg, &note, now);
                self.note_respawn(ops, name, &res, now);
                res
            }
            "start" => {
                let Some(p) = self.projects.get(name).cloned() else {
                    return json!({"ok": false, "error": "not a steward project"});
                };
                let qid = s_of(&json!(a.payload), "question_id");
                let req = DirectiveReq {
                    project: p.name.clone(),
                    text: String::new(),
                    answer: (!qid.is_empty()).then_some(qid),
                    more: vec![],
                    start_if_stopped: true,
                    reason: a.reason.clone(),
                    session_name: String::new(),
                    host: String::new(),
                    actor: "engine".into(),
                    verify: false,
                };
                match ops.give_directive(&req) {
                    Some(v) => v,
                    None => Effects::give_directive(self, &req),
                }
            }
            "stop" => self.stop_arm(ops, a, now),
            _ => json!({"ok": false, "error": format!("unknown action {k}")}),
        }
    }

    /// py `_undo_refused_handover` (yerel kol; uzak devir Python'da). Oturumun bulunamadığı ret (`not_running`) burada YOK:
    /// iz kalır, sonraki tick "oturum gitti" kolundan yeniden açar. `handover_send_failed` de yok (metin kutuda olabilir).
    fn undo_refused_handover(&mut self, name: &str, res: &Value) {
        let code = res.get("code").and_then(Value::as_str).unwrap_or("");
        if matches!(
            code,
            "question_open"
                | "handover_switch_blocked"
                | "not_tmux_backed"
                | "no_conversation"
                | "ambiguous_name"
                | "ambiguous_sessions"
                | "manual_session_running"
                | "secret_prompt"
                | "input_draft"
        ) {
            self.undo_handover(name);
        } else if code == "send_busy" {
            self.mark_handover_unsure(name);
        }
    }

    /// py `_mark_handover_unsure`: kilidi tutan çağrı devir de compact da olabilir; iz durur, süre dolunca bir kez yeniden istenir.
    fn mark_handover_unsure(&mut self, name: &str) {
        let now = (self.clock)();
        let _ = self.w.edit_state(|st| {
            if st.get("ho_pending").and_then(|m| m.get(name)).is_none() {
                return;
            }
            let mut unsure = st
                .get("ho_unsure")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            unsure.insert(name.to_string(), json!(now));
            st.insert("ho_unsure".to_string(), Value::Object(unsure));
        });
    }

    /// Devir mesajı gitmedi: planlayıcının bekleme izi silinir (yoksa süre dolunca notsuz yeniden açılırdı).
    fn undo_handover(&mut self, name: &str) {
        let now = (self.clock)();
        let _ = self.w.edit_state(|st| {
            let closing = st
                .get("ho_close")
                .and_then(|m| m.get(name))
                .filter(|v| cops_steward_core::pyc::truthy(v))
                .map(cops_steward_core::pyc::str_of);
            if let Some(c) = closing {
                let _ = cops_steward_core::closing::request_pause_close(st, &c, now);
            }
            for key in ["ho_pending", "ho_close", "ho_pause"] {
                if let Some(Value::Object(m)) = st.get_mut(key) {
                    m.shift_remove(name);
                }
            }
        });
    }

    /// py `_respawn_local`.
    fn respawn_local(
        &mut self,
        ops: &mut dyn SessOps,
        name: &str,
        cfg: &cops_steward_core::types::Config,
        note: &str,
        now: f64,
    ) -> Value {
        if ops.running(name).is_some() {
            let res = ops.act_stop(name, true);
            if !truthy(&res, "ok") {
                let mut o = res.as_object().cloned().unwrap_or_default();
                o.insert("stop_failed".into(), json!(true));
                return Value::Object(o);
            }
        }
        if name == cfg.brain_name {
            return ops.brain_start_fresh();
        }
        let proj = self.gate.as_ref().and_then(|g| {
            g.with_env(&self.projects, now, |env| {
                crate::gate::project_for_session(env, name).cloned()
            })
        });
        let (model, effort) = match &proj {
            Some(p) => ops.main_model_effort(&p.name, name),
            None => (String::new(), String::new()),
        };
        let res = ops.ensure_running_fresh_exact(name, &model, &effort);
        let Some(p) = proj else {
            return res;
        };
        if !truthy(&res, "ok") {
            return res;
        }
        ops.mark_card_stale(&p.name);
        if !note.is_empty() {
            self.w.log(
                "ho_expired_card_note",
                vec![
                    ("name", Json::from(name)),
                    ("chars", Json::from(note.chars().count() as i64)),
                ],
                now,
            );
        }
        let req = DirectiveReq {
            project: p.name.clone(),
            text: cops_steward_core::prompts::respawn_note(Some(&p), note, &self.lang),
            answer: None,
            more: vec![],
            start_if_stopped: true,
            reason: "respawn".into(),
            session_name: name.into(),
            host: String::new(),
            actor: String::new(),
            verify: false,
        };
        match ops.give_directive(&req) {
            Some(v) => v,
            None => Effects::give_directive(self, &req),
        }
    }

    /// py `_note_respawn`.
    fn note_respawn(&mut self, ops: &mut dyn SessOps, name: &str, res: &Value, now: f64) {
        let ok = truthy(res, "ok");
        let alive = !ok && !truthy(res, "stop_failed") && ops.running(name).is_some();
        let mut tries = 0i64;
        let code = res
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let r = self.w.edit_state(|st| {
            let mut fails: Map<String, Value> = st
                .get("respawn_fail")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if ok || alive {
                fails.shift_remove(name);
            } else {
                let mut hp: Map<String, Value> = st
                    .get("ho_pending")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                hp.insert(name.into(), json!(0.0));
                st.insert("ho_pending".into(), Value::Object(hp));
                if code != "start_backoff" {
                    tries = fails.get(name).and_then(Value::as_i64).unwrap_or(0) + 1;
                    fails.insert(name.into(), json!(tries));
                }
            }
            st.insert("respawn_fail".into(), Value::Object(fails));
        });
        if r.is_err() || ok {
            return;
        }
        let error: String = s_of(res, "error").chars().take(200).collect();
        self.w.log(
            "respawn_failed",
            vec![
                ("name", Json::from(name)),
                ("running", Json::from(alive)),
                ("tries", Json::from(tries)),
                ("error", Json::from(error.as_str())),
            ],
            now,
        );
        let sid = self.sid.clone();
        let tr = self.lang != "en";
        if alive {
            let t = if tr {
                format!("[{sid}] {name} yeniden açıldı ama devir yönergesi gitmedi ({error}); oturuma elle bak.")
            } else {
                format!("[{sid}] {name} was reopened but the handover directive was not delivered ({error}); check the session.")
            };
            Effects::notify(self, &t);
        } else if tries == RESPAWN_FAIL_ALERT {
            let t = if tr {
                format!("[{sid}] {name} {tries} denemedir yeniden AÇILAMIYOR ({error}); denemeye devam ediliyor.")
            } else {
                format!("[{sid}] {name} could NOT be reopened after {tries} tries ({error}); still retrying.")
            };
            Effects::notify(self, &t);
        }
    }

    /// py `_apply` `stop` kolu (keepwarm/iş-yok `pause` zinciri dahil).
    fn stop_arm(&mut self, ops: &mut dyn SessOps, a: &Action, now: f64) -> Value {
        let name = a.name.as_str();
        let pz = a.payload.get("pause").and_then(Value::as_object).cloned();
        // ad görünümden gelen TAM oturum adıdır: ad benzeri (`unique_base`) oturum durdurulmasın
        let res = ops.act_stop(name, true);
        let Some(pz) = pz else {
            return res;
        };
        let pproj = s_of(&Value::Object(pz.clone()), "project");
        if pproj.is_empty() || !truthy(&res, "ok") {
            return res;
        }
        let reason = s_of(&Value::Object(pz), "reason");
        // tick başındaki kopya bayat olabilir (sahip bu arada not/faz yazmış olabilir): yazmadan hemen önce yeniden oku
        let fresh = self.w.reader().projects(&self.sid).ok();
        let cur = match &fresh {
            Some(m) => m.get(&pproj).cloned(),
            None => self.projects.get(&pproj).cloned(),
        };
        let no_work = reason == cops_steward_core::nowork::NO_WORK_REASON;
        let periodic = no_work
            && cur.as_ref().is_some_and(|c| {
                c.cadence_minutes > 0 && (c.only_task || ops.has_periodic_label(&pproj))
            });
        let to_paused = no_work && !periodic;
        let st0 = self.w.reader().state(&self.sid).unwrap_or_default();
        let in_nw = st0
            .get("no_work_paused")
            .and_then(|m| m.get(&pproj))
            .is_some();
        let owner_paused = cur.as_ref().is_some_and(|c| c.phase == "paused") && !in_nw;
        let tag = if to_paused { "paused" } else { "kapandı" };
        let stamp = {
            use chrono::TimeZone;
            chrono::Local
                .timestamp_opt(now as i64, 0)
                .single()
                .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_default()
        };
        let prev_notes = cur.as_ref().map(|c| c.notes.clone()).unwrap_or_default();
        let note = format!(
            "{}[{tag} {stamp}] {reason}",
            if prev_notes.is_empty() {
                String::new()
            } else {
                format!("{prev_notes}\n")
            }
        );
        let mut f = Map::new();
        if to_paused {
            f.insert("phase".into(), json!("paused"));
        }
        f.insert("notes".into(), json!(note));
        let _ = self.w.upsert_project_fields(&pproj, f, now);
        self.w.log(
            "keepwarm_chain_pause",
            vec![
                ("name", Json::from(name)),
                ("project", Json::from(pproj.as_str())),
                ("reason", Json::from(reason.as_str())),
            ],
            now,
        );
        if periodic {
            let p2 = pproj.clone();
            let _ = self.w.edit_state(|st| {
                let mut fs: Map<String, Value> = st
                    .get("fresh_start")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                fs.insert(p2, json!(now));
                st.insert("fresh_start".into(), Value::Object(fs));
            });
        }
        if to_paused && !owner_paused {
            let cwd_of = &self.cwd_of;
            let sha = crate::todofs::TodoFs::new(&self.projects, cwd_of.as_ref()).todo_sha(&pproj);
            let p2 = pproj.clone();
            let _ = self.w.edit_state(|st| {
                let mut npz: Map<String, Value> = st
                    .get("no_work_paused")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                npz.insert(p2, json!({"at": now, "sha": sha}));
                st.insert("no_work_paused".into(), Value::Object(npz));
            });
        }
        res
    }
}
