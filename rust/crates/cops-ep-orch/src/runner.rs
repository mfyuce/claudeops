//! Koşucu (`web_orch._run_turn`, `_with_verdict`, `_run_thread`, `_save_*`): faz makinesi `briefing -> working -> deciding ->
//! handoff`. Dış dünya (tmux/proxy/bekleme/saat/WS bildirimi) [`OrchHost`]ta; bağ yok. Aynı anda `max_parallel()` (varsayılan 4)
//! işçi turu; sonuçlar TAMAMLANMA sırasıyla toplanır (Python `as_completed`), kayıt `seq`e göre sıralı yazılır.

use crate::dispatch::{
    build_brief_dispatch, build_decider_dispatch, build_dispatch_prompt, deliverable,
    inline_or_file, Dispatch, TOO_LONG_REMOTE,
};
use crate::start::Participant;
use crate::{Key, OrchState};
use cops_orch_core::{self as orch, Outcome, RunResult};
use cops_orch_store::OrchStore;
use cops_state::{Json, Map};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

pub const MAX_PARALLEL_WORKERS: usize = 4;

/// `_eligible_index` değeri: yerel `Session` ya da `_RemoteRef` (`sid` uzakta hep yok).
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub cli: String,
    pub cwd: String,
    pub sid: Option<String>,
}

pub type Index = HashMap<(String, String), Target>;

/// `turns.wait_for_reply` / `_wait_for_reply_remote` parametreleri (`poll=1.0`, `stable_polls=3`).
#[derive(Debug, Clone, PartialEq)]
pub struct WaitCall {
    pub timeout: f64,
    pub poll: f64,
    pub stable_polls: u32,
    pub require_marker: String,
    /// Yerel: gönderimden önceki [`OrchHost::reply_marker`]; uzakta hep yok.
    pub baseline_marker: Option<String>,
}

pub trait OrchHost: Sync {
    type Snap: Send;
    /// `time.time()`.
    fn wall(&self) -> f64;
    /// `time.monotonic()`.
    fn monotonic(&self) -> f64;
    fn eligible_index(&self) -> Result<Index, String>;
    /// `_fetch_exchange`: `Ok(None)` = okunamadı (unreachable); `Err` = Python'da fırlayan istisna.
    fn fetch_exchange(&self, host: &str, name: &str, t: &Target) -> Result<Option<Json>, String>;
    /// `provider.snapshot_for_live_sid(cwd)` (yalnız yerel ve `sid` yokken çağrılır).
    fn live_snapshot(&self, t: &Target) -> Option<Self::Snap>;
    /// `turns.reply_marker(provider, cwd, sid)` (yalnız yerel; gönderimden ÖNCE).
    fn reply_marker(&self, t: &Target) -> Option<String>;
    /// `_send_prompt`.
    fn send_prompt(&self, host: &str, name: &str, cli: &str, prompt: &str) -> Result<bool, String>;
    /// Yerel: `turns.wait_for_reply`; uzak: `_wait_for_reply_remote`. `push` her yoklamada çağrılır.
    #[allow(clippy::too_many_arguments)]
    fn wait_reply(
        &self,
        host: &str,
        name: &str,
        t: &Target,
        baseline: &Json,
        snap: Option<&Self::Snap>,
        call: &WaitCall,
        cancel: &AtomicBool,
        push: &dyn Fn() -> Option<String>,
    ) -> Result<Option<String>, String>;
    /// `web_ws.notify_status_changed()`.
    fn notify(&self);
    /// `diag_log`.
    fn diag(&self, event: &str, fields: Vec<(&str, Json)>);
    fn max_parallel(&self) -> usize {
        MAX_PARALLEL_WORKERS
    }
}

fn blank(p: &Participant, seq: i64, kind: &str, created_at: f64, status: &str) -> RunResult {
    RunResult {
        seq,
        kind: kind.into(),
        role: p.role.clone(),
        host: p.host.clone(),
        name: p.name.clone(),
        cli: p.cli.clone(),
        created_at,
        status: status.into(),
        verdict: String::new(),
        verdict_key: String::new(),
        text: String::new(),
        elapsed: 0.0,
    }
}

/// Tek tur: enjekte et, bekle. Verdict ayrıştırmaz.
#[allow(clippy::too_many_arguments)]
pub fn run_turn<H: OrchHost>(
    host: &H,
    state: &OrchState,
    p: &Participant,
    seq: i64,
    kind: &str,
    index: &Index,
    prompt: &Dispatch,
    timeout: f64,
    cancel: &AtomicBool,
    require_marker: &str,
    run_id: &str,
) -> Result<RunResult, String> {
    let created_at = host.wall();
    let Some(t) = index.get(&(p.host.clone(), p.name.clone())) else {
        return Ok(blank(p, seq, kind, created_at, "unreachable"));
    };
    let Some(baseline) = host.fetch_exchange(&p.host, &p.name, t)? else {
        return Ok(blank(p, seq, kind, created_at, "unreachable"));
    };
    let snap = if p.host == "local" && t.sid.is_none() {
        host.live_snapshot(t)
    } else {
        None
    };
    let baseline_marker = if p.host == "local" {
        host.reply_marker(t)
    } else {
        None
    };
    let key: Key = (run_id.to_string(), p.host.clone(), p.name.clone());
    state.begin_wait(key.clone());
    let t0 = host.monotonic();
    let waited = (|| -> Result<Result<Option<String>, RunResult>, String> {
        if cancel.load(Ordering::SeqCst) {
            return Ok(Err(blank(p, seq, kind, created_at, "cancelled")));
        }
        let Some(text) = deliverable(&p.host, &t.cli, prompt) else {
            host.diag(
                "orch_turn_too_long_remote",
                vec![
                    ("name", Json::from(p.name.as_str())),
                    ("host", Json::from(p.host.as_str())),
                    ("seq", Json::from(seq)),
                    ("kind", Json::from(kind)),
                ],
            );
            let mut r = blank(p, seq, kind, created_at, "send_failed");
            r.text = TOO_LONG_REMOTE.into();
            return Ok(Err(r));
        };
        host.diag(
            "orch_turn_dispatch",
            vec![
                ("name", Json::from(p.name.as_str())),
                ("host", Json::from(p.host.as_str())),
                ("seq", Json::from(seq)),
                ("kind", Json::from(kind)),
                ("chars", Json::from(text.chars().count() as i64)),
            ],
        );
        if !host.send_prompt(&p.host, &p.name, &t.cli, text)? {
            return Ok(Err(blank(p, seq, kind, created_at, "send_failed")));
        }
        let call = WaitCall {
            timeout,
            poll: 1.0,
            stable_polls: 3,
            require_marker: require_marker.to_string(),
            baseline_marker,
        };
        let push = || state.pop_pushed(&key);
        Ok(Ok(host.wait_reply(
            &p.host,
            &p.name,
            t,
            &baseline,
            snap.as_ref(),
            &call,
            cancel,
            &push,
        )?))
    })();
    let _ = state.end_wait(&key); // `finally`: discard + pop
    let reply = match waited? {
        Err(early) => return Ok(early),
        Ok(r) => r,
    };
    let elapsed = host.monotonic() - t0;
    Ok(match reply {
        None => {
            let status = if cancel.load(Ordering::SeqCst) {
                "cancelled"
            } else {
                "timeout"
            };
            let mut r = blank(p, seq, kind, created_at, status);
            r.elapsed = elapsed;
            r
        }
        Some(text) => {
            let mut r = blank(p, seq, kind, created_at, "ok");
            r.text = text;
            r.elapsed = elapsed;
            r
        }
    })
}

/// `_with_verdict`.
pub fn with_verdict(mut r: RunResult) -> RunResult {
    if r.status != "ok" {
        return r;
    }
    match orch::parse_verdict(&r.text) {
        None => r.status = "no_envelope".into(),
        Some(v) => {
            r.verdict_key = orch::normalize_verdict(&v);
            r.verdict = v;
        }
    }
    r
}

fn sorted_results_json(results: &[RunResult]) -> Json {
    let mut v: Vec<&RunResult> = results.iter().collect();
    v.sort_by_key(|r| r.seq); // kararlı
    Json::Array(v.iter().map(|r| r.to_json()).collect())
}

pub(crate) fn set_fields(run: &mut Json, fields: Vec<(&str, Json)>) {
    if let Json::Object(m) = run {
        for (k, v) in fields {
            m.insert(k.to_string(), v);
        }
    }
}

struct Saver<'a, H: OrchHost> {
    host: &'a H,
    store: &'a OrchStore<'a>,
    run_id: &'a str,
}

impl<H: OrchHost> Saver<'_, H> {
    fn write(&self, run: &Json) -> Result<(), String> {
        self.store.save_run(run)?;
        self.host.notify();
        Ok(())
    }
    fn update(&self, fields: Vec<(&str, Json)>) -> Result<(), String> {
        let Some(mut run) = self.store.load_run(self.run_id) else {
            return Ok(());
        };
        set_fields(&mut run, fields);
        set_fields(
            &mut run,
            vec![("updated_at", Json::Float(self.host.wall()))],
        );
        self.write(&run)
    }
    fn set_status(&self, status: &str) -> Result<(), String> {
        self.update(vec![("status", Json::from(status))])
    }
    fn set_brief(&self, brief: &str) -> Result<(), String> {
        self.update(vec![("brief", Json::from(brief))])
    }
    fn progress(&self, results: &[RunResult]) -> Result<(), String> {
        self.update(vec![("results", sorted_results_json(results))])
    }
    fn fin(&self, results: &[RunResult], outcome: &Outcome, status: &str) -> Result<(), String> {
        let mut run = self.store.load_run(self.run_id).unwrap_or_else(|| {
            let mut m = Map::new();
            m.insert("id".into(), Json::from(self.run_id));
            Json::Object(m)
        });
        set_fields(
            &mut run,
            vec![
                ("results", sorted_results_json(results)),
                ("outcome", outcome.to_json()),
                ("status", Json::from(status)),
                ("updated_at", Json::Float(self.host.wall())),
            ],
        );
        self.write(&run)
    }
}

/// Koşu girdisi (`Plan` alanları).
pub struct RunSpec<'a> {
    pub run_id: &'a str,
    pub workers: &'a [Participant],
    pub controller: Option<&'a Participant>,
    pub decider: Option<&'a Participant>,
    pub task: &'a str,
    pub verdict_hint: &'a str,
    pub worker_timeout: f64,
    pub cancel: &'a AtomicBool,
}

pub(crate) fn outcome_none(note: &str) -> Outcome {
    Outcome {
        method: "none".into(),
        note: note.into(),
        ..Outcome::default()
    }
}

/// Panik yükünün metni (`panic!` iletisi).
fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    let text = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned());
    format!("panic: {}", text.unwrap_or_else(|| "?".into()))
}

/// `_run_thread` (iş parçacığı açmak çağıranın işi). Her durumda `OrchState::finish` çağrılır. Panik (işçi iş parçacığındaki
/// dahil; `thread::scope` onu yeniden fırlatır) Python `except Exception` gibi koşuyu `failed` yazar.
pub fn run_thread<H: OrchHost>(
    host: &H,
    state: &OrchState,
    store: &OrchStore<'_>,
    spec: &RunSpec<'_>,
) {
    let mut results: Vec<RunResult> = Vec::new();
    let sv = Saver {
        host,
        store,
        run_id: spec.run_id,
    };
    // Panikten sonra yalnız `results` (tamamlanmış itmeler) okunur; durum kilitleri zehirlenmeyi yok sayar.
    let ran = catch_unwind(AssertUnwindSafe(|| {
        run_inner(host, state, store, spec, &sv, &mut results)
    }))
    .unwrap_or_else(|p| Err(panic_text(&*p)));
    if let Err(e) = ran {
        host.diag(
            "orch_run_crashed",
            vec![
                ("run_id", Json::from(spec.run_id)),
                ("error", Json::from(e.as_str())),
            ],
        );
        // `_save_final` içindeki hata `except` dalında yeniden fırlar; Python'da iş parçacığı ölür. Burada yutulur.
        let _ = sv.fin(
            &results,
            &outcome_none(&format!("internal error: {e}")),
            "failed",
        );
    }
    state.finish(spec.run_id);
}

fn run_inner<H: OrchHost>(
    host: &H,
    state: &OrchState,
    store: &OrchStore<'_>,
    spec: &RunSpec<'_>,
    sv: &Saver<'_, H>,
    results: &mut Vec<RunResult>,
) -> Result<(), String> {
    let index = host.eligible_index()?;
    let mut seq: i64 = 0;
    let mut next = || {
        seq += 1;
        seq
    };
    let cancel = spec.cancel;
    let mut effective_task = spec.task.to_string();

    if let Some(c) = spec.controller {
        sv.set_status("briefing")?;
        let brief_prompt = build_brief_dispatch(store, spec.run_id, spec.task)?;
        let r = run_turn(
            host,
            state,
            c,
            next(),
            "brief",
            &index,
            &brief_prompt,
            spec.worker_timeout,
            cancel,
            orch::BRIEF_END_MARKER,
            spec.run_id,
        )?;
        let (ok, text) = (r.status == "ok", r.text.clone());
        results.push(r);
        sv.progress(results)?;
        if cancel.load(Ordering::SeqCst) {
            return sv.fin(
                results,
                &outcome_none("cancelled during briefing"),
                "cancelled",
            );
        }
        if ok {
            if let Some(parsed) = orch::parse_brief(&text) {
                sv.set_brief(&parsed)?;
                effective_task = parsed;
            }
        }
        sv.set_status("working")?;
    }

    let prompt = build_dispatch_prompt(store, spec.run_id, &effective_task, spec.verdict_hint)?;
    let jobs: Vec<(i64, &Participant)> = spec.workers.iter().map(|w| (next(), w)).collect();
    let par = spec.workers.len().clamp(1, host.max_parallel().max(1));
    let (tx, rx) = mpsc::channel::<Result<RunResult, String>>();
    let queue = std::sync::Mutex::new(jobs.into_iter());
    let mut first_err: Option<String> = None;
    std::thread::scope(|sc| {
        for _ in 0..par {
            let tx = tx.clone();
            let (queue, index, prompt) = (&queue, &index, &prompt);
            sc.spawn(move || loop {
                let job = queue.lock().unwrap_or_else(|p| p.into_inner()).next();
                let Some((seq, w)) = job else { break };
                let r = run_turn(
                    host,
                    state,
                    w,
                    seq,
                    "worker_result",
                    index,
                    prompt,
                    spec.worker_timeout,
                    cancel,
                    orch::END_MARKER,
                    spec.run_id,
                )
                .map(with_verdict);
                if tx.send(r).is_err() {
                    break;
                }
            });
        }
        drop(tx);
        for r in rx.iter() {
            match r {
                Ok(r) => {
                    results.push(r);
                    if let Err(e) = sv.progress(results) {
                        first_err.get_or_insert(e);
                    }
                }
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }
    });
    if let Some(e) = first_err {
        return Err(e);
    }
    if cancel.load(Ordering::SeqCst) {
        return sv.fin(results, &outcome_none("cancelled"), "cancelled");
    }
    let worker_results: Vec<RunResult> = results
        .iter()
        .filter(|r| r.kind == "worker_result")
        .cloned()
        .collect();

    let outcome = if let Some(d) = spec.decider {
        sv.set_status("deciding")?;
        let bundle = orch::format_worker_bundle(&worker_results);
        let dp = build_decider_dispatch(store, spec.run_id, spec.task, spec.verdict_hint, &bundle)?;
        let dr = with_verdict(run_turn(
            host,
            state,
            d,
            next(),
            "decision",
            &index,
            &dp,
            spec.worker_timeout,
            cancel,
            orch::END_MARKER,
            spec.run_id,
        )?);
        let (ok, vkey, verdict) = (
            dr.status == "ok",
            dr.verdict_key.clone(),
            dr.verdict.clone(),
        );
        results.push(dr);
        sv.progress(results)?;
        if ok && !vkey.is_empty() {
            Outcome {
                method: "decider".into(),
                final_: verdict,
                by: Some((d.host.clone(), d.name.clone(), d.cli.clone())),
                abstained: worker_results
                    .iter()
                    .filter(|r| r.status != "ok")
                    .map(|r| (r.name.clone(), r.status.clone()))
                    .collect(),
                note: "decider's own verdict".into(),
                ..Outcome::default()
            }
        } else {
            let mut o = orch::resolve_outcome(&worker_results, false);
            let fb = "decider did not produce a usable verdict — fell back to worker consensus";
            o.note = if o.note.is_empty() {
                fb.to_string()
            } else {
                format!("{} ({fb})", o.note)
            };
            o
        }
    } else {
        orch::resolve_outcome(&worker_results, false)
    };

    let status = if cancel.load(Ordering::SeqCst) {
        "cancelled"
    } else if matches!(
        outcome.method.as_str(),
        "decider" | "unanimous" | "majority" | "single_worker"
    ) {
        "done"
    } else {
        "needs_human"
    };

    if let Some(c) = spec.controller {
        if !cancel.load(Ordering::SeqCst) {
            let msg = orch::build_handoff_message(spec.task, &outcome);
            let wire = inline_or_file(store, spec.run_id, &msg, &msg, "", "handoff.md")?;
            let sent = match deliverable(&c.host, &c.cli, &wire) {
                Some(text) => host.send_prompt(&c.host, &c.name, &c.cli, text)?,
                None => false,
            };
            let mut r = blank(
                c,
                next(),
                "final",
                host.wall(),
                if sent { "ok" } else { "send_failed" },
            );
            r.role = "controller".into();
            r.text = msg;
            results.push(r);
        }
    }
    sv.fin(results, &outcome, status)
}
