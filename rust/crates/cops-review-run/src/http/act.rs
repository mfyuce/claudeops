//! POST uçları: `review/run` (`manual_run`), `review/cancel` (`cancel_action`), `review/verify` (`verify_candidates` + self/uzak
//! yönlendirmesi), `review/pool` `disable|remove|only` (`pool_action`).
use super::{err, human_only, obj, strs, text, valid_name, Http, Reviewer};
use crate::selfverify::SelfVerifyCfg;
use cops_review_core::flow::{VERIFIABLE_STATES, VERIFY_MAX_FINDINGS};
use cops_review_core::planner::{next_review, window_seconds, PlanOpts};
use cops_review_core::py;
use cops_review_core::targets::{slug_model, split_spec, ReviewTarget, MODES};
use cops_state::json::{Json, Map};

fn field(data: &Map, k: &str) -> Json {
    data.get(k).cloned().unwrap_or(Json::Null)
}

fn fields(v: Vec<(&str, Json)>) -> Vec<(String, Json)> {
    v.into_iter().map(|(k, x)| (k.to_string(), x)).collect()
}

impl Http {
    fn log(&self, rv: &Reviewer, event: &str, f: Vec<(&str, Json)>) {
        rv.tick
            .host()
            .log_event(&rv.store.paths.root.to_string_lossy(), event, fields(f));
    }

    /// `http_review_run`.
    pub(super) fn run(&self, data: &Map, sid: &str) -> Option<Json> {
        if let Some(d) = human_only(data, "start a review") {
            return Some(d);
        }
        let rv = match self.reviewer(sid) {
            Ok(r) => r,
            Err(o) => return o,
        };
        let r = self.manual_run(
            &rv,
            &text(data, "project"),
            &text(data, "mode"),
            &text(data, "model"),
            &text(data, "lens"),
        )?;
        if r.get("ok").is_some_and(Json::truthy) {
            self.log(
                &rv,
                "review_run",
                vec![
                    ("project", field(data, "project")),
                    ("key", r.get("key").cloned().unwrap_or(Json::Null)),
                    ("source", "ui".into()),
                ],
            );
        }
        Some(r)
    }

    /// `manual_run(cfg, project, mode, model, lens)`.
    fn manual_run(
        &self,
        rv: &Reviewer,
        project: &str,
        mode: &str,
        model: &str,
        lens: &str,
    ) -> Option<Json> {
        let (cfg, tick) = (&rv.cfg.tick, &rv.tick);
        let project = py::strip(project);
        let lens = py::strip(lens).to_lowercase();
        let lenses = self.host.lenses();
        if !lens.is_empty() && !lenses.contains(&lens) {
            return Some(err(&format!("lens must be one of: {}", lenses.join(", "))));
        }
        if !cfg.enabled {
            return Some(err("reviewer is disabled"));
        }
        if project.is_empty() || !valid_name(project) {
            return Some(err("invalid project name"));
        }
        let why = self.host.remote_block_reason(project);
        if !why.is_empty() {
            return Some(err(&why));
        }
        let is_remote = !tick.host().remote_host(project).is_empty();
        let cwd = if is_remote {
            String::new()
        } else {
            tick.review_cwd(project)
        };
        if !is_remote && (cwd.is_empty() || !std::path::Path::new(&cwd).is_dir()) {
            return Some(err(&format!("project folder not found: {project}")));
        }
        let mut targets = tick.current_targets(cfg);
        let target: ReviewTarget;
        if !mode.is_empty() || !model.is_empty() {
            if !MODES.contains(&mode) || model.is_empty() {
                return Some(err(&format!(
                    "mode must be {} and model is required",
                    MODES.join("|")
                )));
            }
            let (mname, meff) = split_spec(model);
            let known: Vec<&ReviewTarget> = targets
                .iter()
                .filter(|x| {
                    x.mode == mode && x.model == mname && (meff.is_empty() || x.effort == meff)
                })
                .collect();
            if !targets.is_empty() && known.is_empty() {
                return Some(err(&format!("unknown target: {mode}/{model}")));
            }
            target = match known.first() {
                Some(k) => (*k).clone(),
                None => ReviewTarget {
                    mode: mode.to_string(),
                    model: mname.clone(),
                    slug: slug_model(&mname),
                    effort: meff,
                    lens: String::new(),
                },
            };
            if target.mode == "anthropic" {
                let why = tick.anthropic_budget_block(cfg);
                if !why.is_empty() {
                    return Some(err(&why));
                }
            }
        } else {
            let now = tick.host().now();
            let hist = Json::Object(rv.store.load_history().ok()?);
            let mut pool = Map::new();
            let mut one = Map::new();
            one.insert("enabled".into(), Json::Bool(true));
            let mut projects = Map::new();
            projects.insert(project.to_string(), Json::Object(one));
            pool.insert("projects".into(), Json::Object(projects));
            let slots0 = rv.run.slots(&cfg.run, now);
            if targets.iter().any(|x| x.mode == "anthropic")
                && !tick.anthropic_budget_block(cfg).is_empty()
            {
                targets.retain(|x| x.mode != "anthropic");
            }
            let usable: Vec<ReviewTarget> = targets
                .iter()
                .filter(|x| {
                    (slots0.slots.is_empty() || slots0.cap(&x.mode) > 0)
                        && !(x.mode == "claude" && !slots0.claude_open) // Karar 1
                })
                .cloned()
                .collect();
            let nxt = next_review(
                &Json::Object(pool),
                &hist,
                &usable,
                tick.host().now(),
                &PlanOpts {
                    window: window_seconds(Some(&cfg.review_window_hours)),
                    ..PlanOpts::default()
                },
            )
            .ok()?;
            let Some((_, t)) = nxt else {
                return Some(err("no pending target for this project"));
            };
            target = t;
        }
        let mut target = target;
        if !lens.is_empty() {
            target.lens = lens;
        }
        let now = tick.host().now();
        let slots = rv.run.slots(&cfg.run, now);
        let busy = rv.run.busy_keys();
        if target.mode == "claude" && !slots.claude_open {
            // Karar 1: açık `claude=N` (N>0) yoksa claude 0 yuva (tek iş kipi dahil)
            return Some(err("claude is disabled (0 slots)"));
        }
        if slots.slots.is_empty() && !busy.is_empty() {
            return Some(obj(vec![
                ("ok", Json::Bool(false)),
                ("busy", Json::Bool(true)),
                ("error", "another review is running".into()),
            ]));
        }
        if !slots.slots.is_empty() {
            if slots.cap(&target.mode) == 0 {
                return Some(err(&format!("{} is disabled (0 slots)", target.mode)));
            }
            let proj_of = |k: &str| k.split('|').next().unwrap_or("").to_string();
            if busy.iter().any(|k| proj_of(k) == project) {
                return Some(obj(vec![
                    ("ok", Json::Bool(false)),
                    ("busy", Json::Bool(true)),
                    ("error", "a review of this project is running".into()),
                ]));
            }
            let in_mode = busy
                .iter()
                .filter(|k| crate::slots::key_mode(k) == target.mode)
                .count() as u64;
            if in_mode >= slots.cap(&target.mode) {
                return Some(obj(vec![
                    ("ok", Json::Bool(false)),
                    ("busy", Json::Bool(true)),
                    ("error", format!("{} slots are full", target.mode).into()),
                ]));
            }
        }
        let (ready, msg) = if is_remote {
            if target.mode != "evren" {
                return Some(err("remote review runs evren (ucli) targets only"));
            }
            tick.host().remote_ready(project)
        } else {
            tick.prepare_project(project)
        };
        if !ready {
            self.log(
                rv,
                "review_copy_not_ready",
                vec![("project", project.into()), ("error", msg.as_str().into())],
            );
            return Some(err(&msg));
        }
        rv.http_run.start_manual(cfg, project, &target, &cwd)
    }

    /// `http_review_cancel`.
    pub(super) fn cancel(&self, data: &Map, sid: &str) -> Option<Json> {
        if let Some(d) = human_only(data, "cancel a review") {
            return Some(d);
        }
        let rv = match self.reviewer(sid) {
            Ok(r) => r,
            Err(o) => return o,
        };
        let project = py::strip(&text(data, "project")).to_string();
        let c = rv.tick.cancel_all(&rv.cfg.tick.sid, &project);
        let shown = if data.get("project").is_some_and(Json::truthy) {
            field(data, "project")
        } else {
            "*".into()
        };
        self.log(
            &rv,
            "review_cancel",
            vec![
                ("project", shown),
                ("cancelled", strs(&c)),
                ("source", "ui".into()),
            ],
        );
        Some(obj(vec![("ok", Json::Bool(true)), ("cancelled", strs(&c))]))
    }

    /// `verify_candidates(cfg, project, fids)`.
    fn verify_candidates(rv: &Reviewer, project: &str, fids: &[String]) -> Option<Vec<Map>> {
        let data = rv.store.load_findings().ok()?;
        let mut rows: Vec<Map> = Vec::new();
        for (k, v) in &data {
            let Some(v) = v.as_object() else { continue };
            if v.get("project").and_then(Json::as_str) != Some(project) {
                continue;
            }
            let state = v.get("state").and_then(Json::as_str);
            let pick = if fids.is_empty() {
                state == Some("new")
            } else {
                fids.contains(k) && state.is_some_and(|s| VERIFIABLE_STATES.contains(&s))
            };
            if pick {
                let mut r = v.clone();
                r.insert("id".into(), k.as_str().into());
                rows.push(r);
            }
        }
        let key = |r: &Map| -> (String, String, String) {
            let sev = if r.get("severity").is_some_and(Json::truthy) {
                py::str_or_empty(r.get("severity"))
            } else {
                "P9".to_string()
            };
            let some = |k: &str| py::to_str(r.get(k).unwrap_or(&Json::Null));
            (sev, some("review_file"), some("ref"))
        };
        rows.sort_by_key(|a| key(a));
        rows.truncate(VERIFY_MAX_FINDINGS);
        Some(rows)
    }

    /// `http_review_verify`: self ve uzak kollar; oturum kolu (`review_verify_mode != self`, `http_directive`) C8'e dek `None`.
    pub(super) fn verify(&self, data: &Map, sid: &str) -> Option<Json> {
        if let Some(d) = human_only(data, "send a review verification") {
            return Some(d);
        }
        let rv = match self.reviewer(sid) {
            Ok(r) => r,
            Err(o) => return o,
        };
        let project = py::strip(&text(data, "project")).to_string();
        if !valid_name(&project) {
            return Some(err("invalid project name"));
        }
        let fids: Vec<String> = match data.get("fids") {
            Some(Json::Array(a)) => a.iter().map(py::to_str).collect(),
            _ => Vec::new(),
        };
        let rows = Self::verify_candidates(&rv, &project, &fids)?;
        if rows.is_empty() {
            return Some(err(
                "no findings to verify (state new, or given ids in new|verify_sent|unclear)",
            ));
        }
        let rhost = self.host.project_host(&project);
        if !rhost.is_empty() {
            if let Some(denied) = self.host.remote_denied(&project, &rhost) {
                return Some(denied);
            }
            return self.host.remote_verify(sid, &project, &rhost, &rows);
        }
        if rv.cfg.verify_mode == "self" {
            let cwd = rv.tick.review_cwd(&project);
            let cfg = SelfVerifyCfg {
                verify: rv.cfg.tick.verify.clone(),
                lang: rv.cfg.tick.lang.clone(),
            };
            return Some(rv.http_run.self_verify(&cfg, &project, &cwd, &rows));
        }
        None
    }

    /// `http_review_pool` -> `pool_action`: yalnız `disable|remove|only`.
    pub(super) fn pool(&self, data: &Map, sid: &str) -> Option<Json> {
        if let Some(d) = human_only(data, "change the review pool") {
            return Some(d);
        }
        let rv = match self.reviewer(sid) {
            Ok(r) => r,
            Err(o) => return o,
        };
        let project = py::strip(&text(data, "project")).to_string();
        if project.is_empty() || !valid_name(&project) {
            return Some(err("invalid project name"));
        }
        let action = text(data, "action");
        if ![
            "add", "remove", "enable", "disable", "focus", "unfocus", "only",
        ]
        .contains(&action.as_str())
        {
            return Some(err(
                "action must be add|remove|enable|disable|focus|unfocus|only",
            ));
        }
        if !["remove", "disable", "only"].contains(&action.as_str()) {
            return None; // cops-ep-steward `post::handle_plus`
        }
        if action == "only" {
            let why = self.host.remote_block_reason(&project);
            if !why.is_empty() {
                return Some(err(&why));
            }
        }
        let t = rv.tick.host().now();
        let mut disabled_now: Vec<String> = Vec::new();
        {
            let _l = rv.store.lock().ok()?;
            let mut pool = rv.store.load_pool().ok()?;
            let pr = pool.get("projects")?.as_object()?.clone();
            let mut pr = pr;
            match pr.get(&project) {
                None | Some(Json::Null) => {
                    return Some(err(&format!("not in pool: {project}")));
                }
                Some(Json::Object(_)) => {}
                Some(_) => return None, // sözlük olmayan kayıt: Python `AttributeError`
            }
            match action.as_str() {
                "only" => {
                    let e = pr.get_mut(&project)?.as_object_mut()?;
                    e.insert("enabled".into(), Json::Bool(true));
                    e.insert("removed_at".into(), Json::Null);
                    for (other, oe) in pr.iter_mut() {
                        if *other == project {
                            continue;
                        }
                        if let Json::Object(oe) = oe {
                            if oe.get("enabled").is_some_and(Json::truthy) {
                                oe.insert("enabled".into(), Json::Bool(false));
                                oe.shift_remove("focus");
                                disabled_now.push(other.clone());
                            }
                        }
                    }
                }
                "disable" => {
                    let e = pr.get_mut(&project)?.as_object_mut()?;
                    e.insert("enabled".into(), Json::Bool(false));
                    e.shift_remove("focus");
                }
                _ => {
                    // remove: elle eklenmiş ve sahipsiz kayıt silinir; aksi halde elle-pasif işaretlenir
                    let manual = pr
                        .get(&project)
                        .and_then(Json::as_object)
                        .and_then(|e| e.get("source"))
                        .and_then(Json::as_str)
                        == Some("manual");
                    if manual && !self.host.owned(&project) {
                        pr.shift_remove(&project);
                    } else {
                        let e = pr.get_mut(&project)?.as_object_mut()?;
                        e.insert("enabled".into(), Json::Bool(false));
                        e.insert("source".into(), "manual".into());
                        e.insert("removed_at".into(), Json::Float(t));
                        e.shift_remove("focus");
                    }
                }
            }
            *pool.as_object_mut()?.get_mut("projects")? = Json::Object(pr);
            rv.store.save_pool(&pool).ok()?;
        }
        let mut cancelled: Vec<String> = Vec::new();
        if action == "only" {
            for other in &disabled_now {
                cancelled.extend(rv.tick.cancel_all(&rv.cfg.tick.sid, other));
            }
        } else {
            cancelled = rv.tick.cancel_all(&rv.cfg.tick.sid, &project);
        }
        let mut out = vec![
            ("ok", Json::Bool(true)),
            ("action", action.as_str().into()),
            ("project", project.as_str().into()),
            ("cancelled", strs(&cancelled)),
        ];
        if action == "only" {
            out.push(("disabled", strs(&disabled_now)));
        }
        self.log(
            &rv,
            "review_pool",
            vec![
                ("action", action.as_str().into()),
                ("project", project.as_str().into()),
                ("source", "ui".into()),
            ],
        );
        Some(obj(out))
    }
}
