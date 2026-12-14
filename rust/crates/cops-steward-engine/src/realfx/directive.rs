//! C8d dilim 29: `_give_directive` YEREL kol (`host` boş): hedef oturumu çöz, kapalıysa aç ([`DirectivePorts::ensure_running`] = sahte kapı;
//! gerçek spawn C5b/C5c), tam/kompakt başlık (`preamble_sent` + süreç yaşamı), uyandırma kapısı, diyalog reddi, gönderim, `delivered`/proje/state
//! kayıtları ve `directive` olayı. Uzak kol (`host` dolu) BAĞLANMADI (RED). `verify` kolu (`_send_verified`) + `qa_log.append_qa` (dilim 39). Anahtar KAPALI.
use super::*;
use crate::apply::DirectiveReq;
use crate::localsess::LocalSess;

/// py `_NON_ENTRY_REASONS`: yalnız bilgi/iş teslimatı (etiketler kalır).
pub const NON_ENTRY_REASONS: &[&str] = &["job", "lesson", "advance", "upper_main", "job-red"];

/// `_give_directive` dış bağımlılıkları (sahte ya da gerçek bağ).
pub trait DirectivePorts {
    /// `_live_sessions(target, sid)`.
    fn live_sessions(&mut self, target: &str) -> Vec<LocalSess>;
    /// `_running(name)` (TAM ad).
    fn running(&mut self, name: &str) -> Option<LocalSess>;
    /// `_session_waiting(s)`: oturum bir kutuda bekliyor mu.
    fn session_waiting(&mut self, s: &LocalSess) -> bool;
    /// `_live_ho_done(s)`: konuşma READY FOR HANDOVER ile bitmiş mi.
    fn live_ho_done(&mut self, s: &LocalSess) -> bool;
    /// `_stop_exact_and_wait(s.name, target, lang, sid)`: `Some` = durdurulamadı (red).
    fn stop_exact_and_wait(&mut self, name: &str, target: &str) -> Option<Value>;
    /// `_main_model_effort(project, cfg, target, "", model, effort)`.
    fn main_model_effort(&mut self, project: &str, target: &str) -> (String, String);
    /// `_ensure_running(target, model=, effort=, lang=, sid=, fresh=)` (SPAWN: C5b/C5c): `{ok, started?, ho_on_open?, error?}`.
    fn ensure_running(&mut self, target: &str, model: &str, effort: &str, fresh: bool) -> Value;
    /// `_proc_born(pid)`: süreç başlangıcı (0 = bilinmiyor).
    fn proc_born(&mut self, pid: u32) -> f64;
}

impl RealEffects {
    /// py `_give_directive` (etiket kuralı dahil).
    pub(super) fn give_directive_impl(&mut self, req: &DirectiveReq) -> Value {
        let now = (self.clock)();
        let res = self.give_directive_local(req, now);
        let ok = res.get("ok").is_some_and(cops_steward_core::pyc::truthy);
        if ok && !NON_ENTRY_REASONS.contains(&req.reason.as_str()) {
            let via = if req.reason.is_empty() {
                "directive"
            } else {
                req.reason.as_str()
            };
            self.w.auto_remove_labels(&req.project, via, now);
        }
        res
    }

    fn mark_after_send_answer(&mut self, id: &str, attempts: usize, now: f64) -> bool {
        let key = (self.sid.clone(), "answer".to_string(), id.to_string());
        let mut last = String::new();
        for _ in 0..attempts.max(1) {
            match self.w.mark_delivered(id, now) {
                Ok(_) => {
                    self.unmarked.remove(&key);
                    return true;
                }
                Err(e) => last = e,
            }
        }
        self.unmarked.insert(key);
        self.w.log(
            "delivery_unrecorded",
            vec![
                ("what", Json::from("answer")),
                ("id", Json::from(id)),
                ("error", Json::from(last.as_str())),
            ],
            now,
        );
        false
    }

    fn give_directive_local(&mut self, req: &DirectiveReq, now: f64) -> Value {
        let (Some(mut ports), Some(mut local)) = (self.dports.take(), self.local.take()) else {
            return unbound("give_directive");
        };
        let cfg = self.gate.as_ref().map(|g| g.cfg.clone());
        let out = match cfg {
            Some(cfg) => self.directive_flow(req, ports.as_mut(), local.as_mut(), &cfg, now),
            None => unbound("give_directive"),
        };
        self.dports = Some(ports);
        self.local = Some(local);
        out
    }

    fn directive_flow(
        &mut self,
        req: &DirectiveReq,
        ports: &mut dyn DirectivePorts,
        local: &mut dyn crate::localsess::Local,
        cfg: &cops_steward_core::types::Config,
        now: f64,
    ) -> Value {
        if !req.host.is_empty() {
            return unbound("give_directive remote");
        }
        let Some(project) = self.projects.get(&req.project).cloned() else {
            return json!({"ok": false, "error": "not a steward project"});
        };
        let questions = self.w.reader().questions(&self.sid).unwrap_or_default();
        let find = |id: &str| questions.iter().find(|q| q.id == id).cloned();
        let answer = req.answer.as_deref().and_then(find);
        let more: Vec<_> = req.more.iter().filter_map(|id| find(id)).collect();
        let target = if req.session_name.is_empty() {
            project.name.clone()
        } else {
            req.session_name.clone()
        };
        if let Some(a) = &answer {
            let key = (self.sid.clone(), "answer".to_string(), a.id.clone());
            if self.unmarked.contains(&key) {
                self.mark_after_send_answer(&a.id, 1, now);
                return json!({"ok": true, "name": target, "skipped": "already sent"});
            }
        }
        let non_entry = NON_ENTRY_REASONS.contains(&req.reason.as_str());
        let mut live = ports.live_sessions(&target);
        if live.len() > 1 {
            let names: Vec<Value> = live.iter().map(|x| json!(x.name)).collect();
            return json!({"ok": false, "error": "ambiguous_sessions", "code": "ambiguous_sessions", "sessions": names});
        }
        let mut s = live.pop();
        let mut force_fresh = false;
        let mut started_here = false;
        if let Some(cur) = s.clone() {
            if req.start_if_stopped
                && !non_entry
                && !ports.session_waiting(&cur)
                && ports.live_ho_done(&cur)
            {
                if let Some(stopped) = ports.stop_exact_and_wait(&cur.name, &target) {
                    return stopped;
                }
                self.w.log(
                    "directive_ho_done_fresh",
                    vec![
                        ("name", Json::from(project.name.as_str())),
                        ("session", Json::from(cur.name.as_str())),
                    ],
                    now,
                );
                s = None;
                force_fresh = true;
            }
        }
        if s.is_none() {
            if !req.start_if_stopped {
                return json!({"ok": false, "error": "not running"});
            }
            let (model, effort) = ports.main_model_effort(&project.name, &target);
            let fresh = self.w.consume_fresh_start(&project.name).unwrap_or(false) || force_fresh;
            let res = ports.ensure_running(&target, &model, &effort, fresh);
            if !res.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
                return res;
            }
            if res
                .get("ho_on_open")
                .is_some_and(cops_steward_core::pyc::truthy)
            {
                return json!({"ok": true, "name": target, "skipped": "ho_on_open", "started": true});
            }
            started_here = res
                .get("started")
                .is_some_and(cops_steward_core::pyc::truthy);
            let mut live = ports.live_sessions(&target);
            s = if live.len() == 1 {
                live.pop()
            } else {
                ports.running(&target)
            };
            if s.is_none() {
                return json!({"ok": false, "error": "start reported ok but no process found"});
            }
        }
        let Some(s) = s else {
            return json!({"ok": false, "error": "not running"});
        };
        if !local.tmux_backed(s.pid) {
            return json!({"ok": false, "error": "not tmux-backed (cannot inject)"});
        }
        let (sname, scli, born) = (s.name.clone(), s.cli.clone(), ports.proc_born(s.pid));
        let mut compact = false;
        if born != 0.0 {
            let stored = self
                .w
                .reader()
                .state(&self.sid)
                .ok()
                .and_then(|st| st.get("preamble_sent")?.get(&sname)?.as_f64())
                .unwrap_or(0.0);
            compact = stored != 0.0 && stored == born; // py `_same_life` (yerel: tam eşitlik)
        }
        let shown = if compact {
            project.clone()
        } else {
            let cwd_of = &self.cwd_of;
            crate::todofs::TodoFs::new(&self.projects, cwd_of.as_ref())
                .fresh_note(&project, &self.lang)
        };
        let message = cops_steward_core::prompts::build_directive(
            &shown,
            &self.lang,
            &req.text,
            answer.as_ref(),
            &more,
            compact,
            &questions,
        );
        let wake = crate::wake::WakeCfg {
            gate: &cfg.wake_gate,
            repeat_minutes: cfg.wake_repeat_minutes,
            max_per_day: cfg.wake_max_per_day,
            brain_max_per_day: cfg.brain_wake_max_per_day,
        };
        if !started_here
            && crate::wake::gate(
                &self.w,
                &wake,
                &sname,
                &req.reason,
                answer.is_some(),
                &message,
                &req.actor,
                now,
            )
        {
            return json!({"ok": true, "name": sname, "skipped": "wake_repeat"});
        }
        if let Some((reason, res)) = crate::localsess::dialog_refusal(local, &sname) {
            self.w.log(
                "send_refused_dialog",
                vec![
                    ("name", Json::from(sname.as_str())),
                    ("reason", Json::from(reason.as_str())),
                ],
                now,
            );
            return res;
        }
        if req.verify {
            // py `_send_verified`: `failed` = teslim doğrulanamadı; `unverified` (ucli) gönderim ok sayılır.
            let st = {
                let mut sleeper = std::mem::replace(&mut self.sleeper, Box::new(|_| {}));
                let r = crate::delivery::send_verified(
                    local,
                    &sname,
                    &scli,
                    &message,
                    &mut |l, n, t| self.send_with(l, n, t),
                    &mut *sleeper,
                );
                self.sleeper = sleeper;
                r
            };
            if st == "failed" {
                return json!({"ok": false, "error": "delivery_unconfirmed", "code": "delivery_unconfirmed", "name": sname});
            }
        } else if !self.send_with(local, &sname, &message) {
            return crate::sendfx::fail_result(&sname);
        }
        let mut unrecorded = false;
        if let Some(a) = &answer {
            unrecorded |= !self.mark_after_send_answer(&a.id, 2, now);
            for m in &more {
                unrecorded |= !self.mark_after_send_answer(&m.id, 2, now);
            }
        }
        if self
            .w
            .reader()
            .projects(&self.sid)
            .is_ok_and(|p| p.contains_key(&project.name))
        {
            let mut f = Map::new();
            f.insert("last_visit".into(), json!(now));
            let ld = if req.text.is_empty() {
                format!("[{} şablonu]", project.phase)
            } else {
                req.text.clone()
            };
            f.insert(
                "last_directive".into(),
                json!(ld.chars().take(400).collect::<String>()),
            );
            f.insert("visits".into(), json!(project.visits + 1));
            if let Err(e) = self.w.upsert_project_fields(&project.name, f, now) {
                self.w.log(
                    "directive_unrecorded",
                    vec![
                        ("name", Json::from(project.name.as_str())),
                        ("error", Json::from(e.as_str())),
                    ],
                    now,
                );
            }
        }
        let born_w = born;
        let rec = self.w.edit_state(|st| {
            let mut lda: Map<String, Value> = st
                .get("last_directive_at")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            lda.insert(sname.clone(), json!(now));
            st.insert("last_directive_at".into(), Value::Object(lda));
            if born_w != 0.0 && !compact {
                let mut ps: Map<String, Value> = st
                    .get("preamble_sent")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                ps.insert(sname.clone(), json!(born_w));
                st.insert("preamble_sent".into(), Value::Object(ps));
            }
        });
        if let Err(e) = rec {
            self.w.log(
                "directive_unrecorded",
                vec![
                    ("name", Json::from(project.name.as_str())),
                    ("error", Json::from(e.as_str())),
                ],
                now,
            );
        }
        crate::wake::record(
            &self.w,
            &wake,
            &sname,
            &req.reason,
            answer.is_some(),
            &message,
            &req.actor,
            now,
        );
        let mut f: Vec<(&str, Json)> = vec![
            ("name", Json::from(project.name.as_str())),
            ("reason", Json::from(req.reason.as_str())),
            ("chars", Json::from(message.chars().count() as i64)),
        ];
        let sha16: String;
        if !message.is_empty() {
            sha16 = cops_steward_core::pyc::sha1_hex(message.as_bytes())[..16].to_string();
            f.push(("text_sha1", Json::from(sha16.as_str())));
        }
        f.push(("delivered", Json::from(true)));
        self.w.log("directive", f, now);
        let actor = if req.actor.is_empty() {
            "brain"
        } else {
            req.actor.as_str()
        };
        cops_ep_steward::qalog::append_qa(
            &project.local_path,
            "directive",
            actor,
            &message,
            &req.reason,
            now,
        );
        let mut out = json!({"ok": true, "name": sname, "chars": message.chars().count()});
        if unrecorded {
            out["unrecorded"] = json!(true);
        }
        out
    }
}
