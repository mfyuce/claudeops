//! GET uçları: `review/state` (`review_state`), `review/live` (`read_live`), `review/chat` (`read_chat`), `review/runs`
//! (`review_runs`, `_pid_tree`).
use super::ioread::{io_to_messages, read_io, ReadOut};
use super::{obj, strs, view_json, Http, Reviewer};
use crate::evren_scale::EvrenScale;
use crate::evren_scale::QuotaFetch;
use crate::runner::RunCfg;
use crate::slots::{key_mode, slots_for, SlotTable};
use crate::text::{io_path_for, IO_SUFFIX};
use crate::verify::{verify_model, verify_provider};
use cops_review_core::badrec::log_bad;
use cops_review_core::planner::{pair_key, project_complete, window_seconds};
use cops_review_core::py;
use cops_review_core::targets::{claude_is_subscription, claude_specs};
use cops_state::json::{Json, Map};
use cops_state::pycompat::{is_re_digit, parse_int};
use std::collections::BTreeMap;
use std::path::Path;

/// `_evren_quota_view(cfg)`: otomatik ölçekleme kapalıysa `{}`; açıksa kota özeti + şu anki Evren yuvası.
pub fn evren_quota_view(
    table: &SlotTable,
    scale: &EvrenScale,
    cfg: &RunCfg,
    now: f64,
    fetch: &dyn QuotaFetch,
) -> Json {
    let auto = if cfg.review_evren_autoscale.is_empty() {
        "off".to_string()
    } else {
        py::strip(&cfg.review_evren_autoscale).to_lowercase()
    };
    if auto == "off" {
        return Json::object();
    }
    let slots = slots_for(
        table,
        scale,
        &cfg.review_slots,
        &cfg.review_evren_autoscale,
        now,
        fetch,
    );
    let evren = if slots.slots.is_empty() {
        Json::Null
    } else {
        slots.evren().map_or(Json::Null, |n| {
            Json::Int(i64::try_from(n).unwrap_or(i64::MAX))
        })
    };
    view_json(&scale.view(now), evren)
}

fn bad_float(v: &Json) -> bool {
    matches!(v, Json::Float(f) if !f.is_finite())
}

/// `_finite_only`: sonlu olmayan sayı sözlükten atılır, listede `null` olur (değer günlüğe yazılmaz).
pub(crate) fn finite_only(v: &Json, key: &str) -> Json {
    match v {
        Json::Object(m) => {
            let mut out = Map::new();
            for (k, x) in m {
                if bad_float(x) {
                    log_bad("view.nonfinite", k);
                }
            }
            for (k, x) in m {
                if !bad_float(x) {
                    out.insert(k.clone(), finite_only(x, k));
                }
            }
            Json::Object(out)
        }
        Json::Array(a) => Json::Array(a.iter().map(|x| finite_only(x, key)).collect()),
        x if bad_float(x) => {
            log_bad("view.nonfinite", key);
            Json::Null
        }
        x => x.clone(),
    }
}

fn truthy(m: &Map, k: &str) -> bool {
    m.get(k).is_some_and(Json::truthy)
}

fn first_str_or(v: Option<&Json>, d: &str) -> Json {
    if v.is_some_and(Json::truthy) {
        v.cloned().unwrap_or(Json::Null)
    } else {
        Json::from(d)
    }
}

/// `str(getattr(cfg, k, "") or "")`.
fn s(v: &str) -> Json {
    Json::from(v)
}

impl Http {
    pub(super) fn state(&self, sid: &str) -> Option<Json> {
        let rv = match self.reviewer(sid) {
            Ok(r) => r,
            Err(o) => return o,
        };
        self.review_state(&rv)
    }

    fn copilot_quota_view(rv: &Reviewer, hist: &Map, t: f64) -> Json {
        let cfg = &rv.cfg.tick;
        let Ok(info) = rv.tick.copilot_quota_info(t) else {
            return Json::object();
        };
        let blk = hist
            .get("blocks")
            .and_then(Json::as_object)
            .and_then(|b| b.get("copilot"));
        let until = match blk.and_then(Json::as_object) {
            Some(b) => py::num(b.get("until")),
            None => 0.0,
        };
        let mut out = Map::new();
        out.insert(
            "stop_pct".into(),
            Json::Int(cfg.review_copilot_stop_pct as i64),
        );
        if let Some((used, resets, detail)) = info {
            out.insert("used_pct".into(), Json::Float(used));
            out.insert("resets_at".into(), Json::Float(resets));
            out.insert("detail".into(), s(&detail));
        }
        if until > t {
            out.insert("blocked_until".into(), Json::Float(until));
            let reason = blk
                .and_then(Json::as_object)
                .map(|b| py::str_or_empty(b.get("reason")))
                .unwrap_or_default();
            out.insert("block_reason".into(), s(py::head(&reason, 200)));
        }
        if out.len() > 1 {
            Json::Object(out)
        } else {
            Json::object()
        }
    }

    /// `_slot_rows(cfg)`.
    fn slot_rows(rv: &Reviewer, now: f64) -> Json {
        let slots = rv.run.slots(&rv.cfg.tick.run, now);
        if slots.slots.is_empty() {
            return Json::object();
        }
        let busy = rv.run.busy_keys();
        let mut out = Map::new();
        for (m, n) in &slots.slots {
            // Karar 1: açık `claude=N` (N>0) yoksa claude 0 yuva
            let shown = if *m == "claude" && !slots.claude_open {
                0
            } else {
                *n
            };
            let running: Vec<String> = busy.iter().filter(|k| key_mode(k) == *m).cloned().collect();
            out.insert(
                (*m).to_string(),
                obj(vec![
                    ("slots", Json::Int(i64::try_from(shown).unwrap_or(i64::MAX))),
                    ("running", strs(&running)),
                ]),
            );
        }
        Json::Object(out)
    }

    fn review_state(&self, rv: &Reviewer) -> Option<Json> {
        let (cfg, tick) = (&rv.cfg.tick, &rv.tick);
        let t = tick.host().now();
        let pool = rv.store.load_pool().ok()?;
        let hist = rv.store.load_history().ok()?;
        let hist_j = Json::Object(hist.clone());
        let targets = tick.current_targets(cfg);
        let window = window_seconds(Some(&cfg.review_window_hours));
        let hist_pairs = hist.get("pairs").and_then(Json::as_object);
        let mut names: Vec<(&String, &Json)> = pool
            .get("projects")
            .and_then(Json::as_object)
            .map(|m| m.iter().collect())
            .unwrap_or_default();
        names.sort_by(|a, b| a.0.cmp(b.0));
        let mut rows = Vec::new();
        for (name, e) in names {
            let Some(e) = e.as_object() else { continue };
            let live = truthy(e, "enabled") && !truthy(e, "removed_at");
            let mut pairs = Map::new();
            for tg in &targets {
                let rec = hist_pairs
                    .and_then(|p| p.get(&pair_key(name, tg)))
                    .cloned()
                    .unwrap_or(Json::Null);
                pairs.insert(tg.key(), rec);
            }
            rows.push(obj(vec![
                ("project", s(name)),
                ("enabled", Json::Bool(live)),
                ("backlog", Json::Int(tick.review_backlog(name, t))),
                ("focus", Json::Bool(truthy(e, "focus") && live)),
                ("source", first_str_or(e.get("source"), "")),
                ("added_at", e.get("added_at").cloned().unwrap_or(Json::Null)),
                (
                    "removed_at",
                    e.get("removed_at").cloned().unwrap_or(Json::Null),
                ),
                (
                    "complete",
                    Json::Bool(project_complete(&hist_j, name, &targets, t, window)),
                ),
                ("pairs", Json::Object(pairs)),
            ]));
        }
        let runs: Vec<Json> = hist
            .get("runs")
            .and_then(Json::as_array)
            .map(|a| a[a.len().saturating_sub(50)..].to_vec())
            .unwrap_or_default();
        let target_rows: Vec<Json> = targets
            .iter()
            .map(|x| {
                obj(vec![
                    ("mode", s(&x.mode)),
                    ("model", s(&x.model)),
                    ("slug", s(&x.slug)),
                    ("key", s(&x.key())),
                    ("effort", s(&x.effort)),
                ])
            })
            .collect();
        let running: Vec<String> = rv.run.running(&cfg.sid).into_iter().map(|x| x.0).collect();
        let catalog = tick.host().claude_catalog();
        let b = &cfg.run.budget;
        let autoscale = {
            let a = if cfg.run.review_evren_autoscale.is_empty() {
                "off".to_string()
            } else {
                py::strip(&cfg.run.review_evren_autoscale).to_lowercase()
            };
            a != "off"
        };
        let lenses: Vec<String> = self.host.lenses();
        let resp = obj(vec![
            ("ok", Json::Bool(true)),
            ("enabled", Json::Bool(cfg.enabled)),
            ("role", s(&rv.cfg.role)),
            ("remote_projects", self.host.remote_where_rows()),
            ("lenses", strs(&lenses)),
            ("extension", self.host.ext_status()),
            ("targets", Json::Array(target_rows)),
            ("pool", Json::Array(rows)),
            ("running", strs(&running)),
            ("slots", Self::slot_rows(rv, t)),
            ("runs", Json::Array(runs)),
            ("min_gap_minutes", rv.cfg.min_gap_minutes.clone()),
            ("timeout_minutes", rv.cfg.timeout_minutes.clone()),
            ("window_hours", cfg.review_window_hours.clone()),
            ("backlog_max", Json::Int(cfg.review_backlog_max)),
            ("auto_verify", Json::Bool(rv.cfg.auto_verify)),
            ("auto_approve", Json::Int(cfg.side.review_auto_approve)),
            ("auto_export", Json::Bool(cfg.side.review_auto_export)),
            (
                "manual_export_needed",
                if cfg.side.review_auto_export {
                    self.host.manual_export_needed(&cfg.sid)
                } else {
                    Json::Array(Vec::new())
                },
            ),
            (
                "evren_script",
                Json::Bool(py::strip(&b.review_evren_script).to_lowercase() == "read"),
            ),
            ("max_context_kib", Json::Int(b.review_max_context_kib)),
            ("max_read_kib", Json::Int(b.review_max_read_kib)),
            ("max_tool_calls", Json::Int(b.review_max_tool_calls)),
            ("slots_spec", s(&cfg.run.review_slots)),
            ("evren_autoscale", Json::Bool(autoscale)),
            ("evren_quota", rv.http_run.evren_view(&cfg.run, t)),
            ("copilot_quota", Self::copilot_quota_view(rv, &hist, t)),
            (
                "claude_auth",
                s(if claude_is_subscription(&cfg.run.review) {
                    "subscription"
                } else {
                    "api"
                }),
            ),
            ("claude_models", s(&cfg.run.review.review_claude_models)),
            (
                "claude_effective",
                s(&claude_specs(&cfg.run.review, &catalog).join(",")),
            ),
            ("agy_models", s(&cfg.run.review.review_agy_models)),
            ("evren_models", s(&cfg.run.review.review_evren_models)),
            ("verify_mode", s(&rv.cfg.verify_mode)),
            ("verify_provider", s(&cfg.verify.review_verify_provider)),
            ("verify_model", s(&cfg.verify.review_verify_model)),
            (
                "verify_effective",
                s(&format!(
                    "{}/{}",
                    verify_provider(&cfg.verify),
                    verify_model(&cfg.verify)
                )),
            ),
        ]);
        Some(finite_only(&resp, ""))
    }

    pub(super) fn live(
        &self,
        project: &str,
        target: &str,
        offset: &str,
        sid: &str,
    ) -> Option<Json> {
        let rv = match self.reviewer(sid) {
            Ok(r) => r,
            Err(o) => return o,
        };
        let cfg = &rv.cfg.tick;
        let targets = rv.tick.current_targets(cfg);
        let tg = targets.iter().find(|x| x.key() == target);
        let (Some(tg), false) = (tg, project.is_empty()) else {
            return Some(super::err("unknown target"));
        };
        let hist = rv.store.load_history().ok()?;
        let key = pair_key(project, tg);
        let rec = hist
            .get("pairs")
            .and_then(Json::as_object)
            .and_then(|p| p.get(&key))
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default();
        let running = rv.run.running(&cfg.sid).iter().any(|(k, _)| *k == key);
        let io = py::str_or_empty(rec.get("io_file"));
        let none = || {
            obj(vec![
                ("ok", Json::Bool(true)),
                ("running", Json::Bool(running)),
                ("events", Json::Array(Vec::new())),
                ("offset", Json::Int(0)),
                ("size", Json::Int(0)),
                ("reset", Json::Bool(true)),
                ("exists", Json::Bool(false)),
            ])
        };
        if io.is_empty() {
            return Some(none());
        }
        let off = parse_int(offset).map_or(0, |n| n.saturating_i64());
        let r = match read_io(&rv.store.paths.reviews, &io, off)? {
            ReadOut::Reply(_) => return Some(none()),
            ReadOut::Ok(r) => r,
        };
        Some(obj(vec![
            ("events", Json::Array(r.events)),
            ("offset", Json::Int(r.offset)),
            ("size", Json::Int(r.size)),
            ("reset", Json::Bool(r.reset)),
            ("ok", Json::Bool(true)),
            ("path", s(&r.path)),
            ("running", Json::Bool(running)),
            ("exists", Json::Bool(true)),
            ("status", rec.get("status").cloned().unwrap_or(Json::Null)),
            ("file", rec.get("file").cloned().unwrap_or(Json::Null)),
        ]))
    }

    pub(super) fn chat(&self, rel: &str, sid: &str) -> Option<Json> {
        let rv = match self.reviewer(sid) {
            Ok(r) => r,
            Err(o) => return o,
        };
        let r = match read_io(&rv.store.paths.reviews, rel, 0)? {
            ReadOut::Reply(j) => return Some(j),
            ReadOut::Ok(r) => r,
        };
        let hist = rv.store.load_history().ok()?;
        let reviews = rv.store.paths.reviews.to_string_lossy().into_owned();
        let target = py::realpath(&py::path_join(&reviews, &[&r.path]));
        let running_keys: Vec<String> = rv
            .run
            .running(&rv.cfg.tick.sid)
            .into_iter()
            .map(|x| x.0)
            .collect();
        let (mut running, mut status) = (false, String::new());
        if let Some(pairs) = hist.get("pairs").and_then(Json::as_object) {
            for (key, rec) in pairs {
                let io = rec
                    .as_object()
                    .map(|m| py::str_or_empty(m.get("io_file")))
                    .unwrap_or_default();
                if !io.is_empty() && py::realpath(&io) == target {
                    status = py::str_or_empty(rec.get("status"));
                    running = running_keys.contains(key);
                }
            }
        }
        let msgs = io_to_messages(&r.events);
        let total = msgs.len() as i64;
        Some(obj(vec![
            ("offset", Json::Int(r.offset)),
            ("size", Json::Int(r.size)),
            ("reset", Json::Bool(r.reset)),
            ("ok", Json::Bool(true)),
            ("path", s(&r.path)),
            ("messages", Json::Array(msgs)),
            ("total", Json::Int(total)),
            ("running", Json::Bool(running)),
            ("status", s(&status)),
            ("supported", Json::Bool(true)),
        ]))
    }

    pub(super) fn runs(&self) -> Option<Json> {
        let mut ids = self.host.reviewer_ids();
        ids.sort();
        let mut rows: Vec<Json> = Vec::new();
        for sid in ids {
            // Python: `_reviewer_cfg` hata verirse atlanır; `review_runs` istisnası da yutulur
            if sid == "default" || self.host.role(&sid) != "reviewer" {
                continue;
            }
            let rv = self.host.reviewer(&sid)?;
            rows.extend(review_runs(&rv)?);
        }
        Some(obj(vec![
            ("ok", Json::Bool(true)),
            ("runs", Json::Array(rows)),
        ]))
    }
}

/// `_pid_tree(root)`: `root` + `/proc` torunları. `None` = Python'a (tamsayıya sığmayan kök).
pub fn pid_tree(root: Option<&Json>) -> Option<Vec<i64>> {
    let r: i64 = match root {
        Some(Json::Int(i)) => *i,
        Some(Json::Bool(b)) => i64::from(*b),
        Some(Json::Float(f)) => {
            if !f.is_finite() {
                return Some(Vec::new());
            }
            if f.abs() >= 9.0e18 {
                return None;
            }
            *f as i64
        }
        Some(Json::Str(t)) => match parse_int(t) {
            Some(n) => n.as_i64()?,
            None => return Some(Vec::new()),
        },
        Some(Json::BigInt(_)) => return None,
        _ => return Some(Vec::new()),
    };
    if r <= 0 {
        return Some(Vec::new());
    }
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return Some(vec![r]);
    };
    let mut kids: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(raw) = std::fs::read(format!("/proc/{name}/stat")) else {
            continue;
        };
        let text = String::from_utf8_lossy(&raw);
        let Some(at) = text.rfind(')') else { continue };
        let Some(ppid) = text[at + 1..]
            .split_whitespace()
            .nth(1)
            .and_then(|p| p.parse::<i64>().ok())
        else {
            continue;
        };
        if let Ok(pid) = name.parse::<i64>() {
            kids.entry(ppid).or_default().push(pid);
        }
    }
    for v in kids.values_mut() {
        v.sort_unstable();
    }
    let (mut out, mut todo) = (Vec::new(), vec![r]);
    while let Some(cur) = todo.pop() {
        if out.contains(&cur) {
            continue;
        }
        out.push(cur);
        if let Some(k) = kids.get(&cur) {
            todo.extend(k.iter().copied());
        }
    }
    Some(out)
}

fn re_digits14(s: &str) -> bool {
    s.chars().count() == 14 && s.chars().all(is_re_digit)
}

/// `review_runs(cfg)`: history'de listelenecek koşular (kimlik başına). `None` = Python'a.
fn review_runs(rv: &Reviewer) -> Option<Vec<Json>> {
    let hist = rv.store.load_history().ok()?;
    let reviews = rv.store.paths.reviews.to_string_lossy().into_owned();
    let root = py::realpath(&reviews);
    let sid = &rv.cfg.tick.sid;
    let running: Vec<String> = rv.run.running(sid).into_iter().map(|x| x.0).collect();
    let mut rows: Vec<(String, Json)> = Vec::new();
    struct Add<'a> {
        pair: String,
        md: String,
        status: String,
        started: Option<&'a Json>,
        finished: Option<&'a Json>,
        is_run: bool,
        error: String,
        pid: Option<&'a Json>,
    }
    let add = |a: Add<'_>, rows: &mut Vec<(String, Json)>| -> Option<()> {
        let (proj, tk) = a.pair.split_once('|').unwrap_or((a.pair.as_str(), ""));
        let (mode, slug) = tk.split_once('/').unwrap_or((tk, ""));
        let io = if a.md.is_empty() {
            String::new()
        } else {
            io_path_for(&a.md)
        };
        if io.is_empty() || !Path::new(&io).is_file() {
            return Some(());
        }
        let rel = py::relpath(&py::realpath(&io), &root);
        if rel.starts_with("..") {
            return Some(());
        }
        let stamp: String = py::basename(&a.md).chars().take(14).collect();
        let ts: Option<Json> = if a.started.is_some_and(Json::truthy) {
            a.started.cloned()
        } else if re_digits14(&stamp) {
            Some(Json::Str(stamp))
        } else {
            None
        };
        let (st, fi) = (py::num(a.started), py::num(a.finished));
        let pids = if a.is_run {
            Json::Array(pid_tree(a.pid)?.into_iter().map(Json::Int).collect())
        } else {
            Json::Array(Vec::new())
        };
        let row = obj(vec![
            ("sid", Json::from(sid.as_str())),
            ("project", Json::from(proj)),
            ("mode", Json::from(mode)),
            ("model", Json::from(slug)),
            ("status", Json::from(a.status.as_str())),
            ("io", Json::from(rel.as_str())),
            ("file", Json::from(a.md.as_str())),
            ("started_at", a.started.cloned().unwrap_or(Json::Null)),
            ("finished_at", a.finished.cloned().unwrap_or(Json::Null)),
            ("running", Json::Bool(a.is_run)),
            ("error", Json::from(a.error.as_str())),
            (
                "duration",
                if st != 0.0 && fi != 0.0 {
                    Json::Float(fi - st)
                } else {
                    Json::Null
                },
            ),
            (
                "title",
                Json::from(
                    cops_review_core::targets::review_title(proj, mode, slug, ts.as_ref()).as_str(),
                ),
            ),
            ("pids", pids),
        ]);
        if let Some(slot) = rows.iter_mut().find(|(k, _)| *k == rel) {
            slot.1 = row;
        } else {
            rows.push((rel, row));
        }
        Some(())
    };
    if let Some(runs) = hist.get("runs").and_then(Json::as_array) {
        for r in runs {
            let Some(r) = r.as_object() else { continue };
            let mut md = py::str_or_empty(r.get("file"));
            if md.is_empty() && r.get("io_file").is_some_and(Json::truthy) {
                let io = py::to_str(&r["io_file"]);
                let n = io.chars().count().saturating_sub(IO_SUFFIX.len());
                md = format!("{}.md", io.chars().take(n).collect::<String>());
            }
            if !md.is_empty() {
                add(
                    Add {
                        pair: py::str_or_empty(r.get("pair")),
                        md,
                        status: py::str_or_empty(r.get("status")),
                        started: None,
                        finished: r.get("at"),
                        is_run: false,
                        error: String::new(),
                        pid: None,
                    },
                    &mut rows,
                )?;
            }
        }
    }
    if let Some(pairs) = hist.get("pairs").and_then(Json::as_object) {
        for (key, rec) in pairs {
            let Some(rec) = rec.as_object() else { continue };
            if !rec.get("io_file").is_some_and(Json::truthy) {
                continue;
            }
            let io = py::to_str(&rec["io_file"]);
            let n = io.chars().count().saturating_sub(IO_SUFFIX.len());
            let md = format!("{}.md", io.chars().take(n).collect::<String>());
            add(
                Add {
                    pair: key.clone(),
                    md,
                    status: py::str_or_empty(rec.get("status")),
                    started: rec.get("started_at"),
                    finished: rec.get("finished_at"),
                    is_run: running.contains(key),
                    error: py::str_or_empty(rec.get("error")),
                    pid: rec.get("pid"),
                },
                &mut rows,
            )?;
        }
    }
    // en yeni önce: (zaman damgası ya da "", io) azalan
    let sort_key = |(rel, row): &(String, Json)| -> (String, String) {
        let file = py::str_or_empty(row.get("file"));
        let stamp: String = py::basename(&file).chars().take(14).collect();
        (
            if re_digits14(&stamp) {
                stamp
            } else {
                String::new()
            },
            rel.clone(),
        )
    };
    rows.sort_by_key(|a| std::cmp::Reverse(sort_key(a)));
    Some(rows.into_iter().map(|x| x.1).collect())
}
