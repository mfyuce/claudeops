//! `/api/orch/*` planlayıcıları (C0-C2) ve süreç içi koşu durumu. Python'da bütün orch uçları `ok:false` dönse de HTTP 200'dür
//! (`_json_notify(result)` durum vermez); burada da [`Reply::status`] hep 200. `notify`: çağıranın `notify_status_changed`
//! çağırıp çağırmayacağı (`start`/`cancel`/`draft` evet, `result` hayır).

pub mod dispatch;
pub mod guards;
pub mod host;
pub mod recover;
pub mod remote_wait;
pub mod runner;
pub mod start;

use cops_ep_agents::Reply;
use cops_orch_core::{END_MARKER, VERDICT_MARKER};
use cops_orch_store::OrchStore;
use cops_state::pycompat::{repr_str, str_or_empty, strip};
use cops_state::{Json, Map};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub type Key = (String, String, String);

/// `_ACTIVE_RUN_ID`, `_CANCEL_EVENTS`, `_WAITING`, `_PUSHED` (süreç geneli; restart'ta kaybolur, Python aynı).
#[derive(Debug, Default)]
pub struct OrchState {
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    active: Option<String>,
    cancels: HashMap<String, Arc<AtomicBool>>,
    waiting: BTreeSet<Key>,
    pushed: HashMap<Key, String>,
}

pub struct Out {
    pub reply: Reply,
    pub notify: bool,
}

pub(crate) fn obj(pairs: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.into(), v);
    }
    Json::Object(m)
}

pub(crate) fn ok_false(msg: &str) -> Json {
    obj(vec![("ok", Json::Bool(false)), ("error", Json::from(msg))])
}

fn ok_true() -> Json {
    obj(vec![("ok", Json::Bool(true))])
}

pub(crate) fn out(body: Json, notify: bool) -> Out {
    Out {
        reply: Reply { body, status: 200 },
        notify,
    }
}

impl OrchState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn active_run(&self) -> Option<String> {
        self.lock().active.clone()
    }
    pub fn set_active(&self, run_id: Option<String>) {
        self.lock().active = run_id;
    }
    /// Koşu başlarken iptal bayrağı kaydı; koşucu bunu yoklar (`Event.is_set`).
    pub fn register_cancel(&self, run_id: &str) -> Arc<AtomicBool> {
        let ev = Arc::new(AtomicBool::new(false));
        self.lock()
            .cancels
            .insert(run_id.to_string(), Arc::clone(&ev));
        ev
    }
    pub fn clear_cancel(&self, run_id: &str) {
        self.lock().cancels.remove(run_id);
    }
    /// Koşucu: tur başlamadan `_WAITING.add` (`send`ten ÖNCE: pencere kapatma).
    pub fn begin_wait(&self, key: Key) {
        self.lock().waiting.insert(key);
    }
    /// Koşucu: tur bitince `_WAITING.discard` + `_PUSHED.pop`.
    pub fn end_wait(&self, key: &Key) -> Option<String> {
        let mut g = self.lock();
        g.waiting.remove(key);
        g.pushed.remove(key)
    }
    /// `_PUSHED.pop(key, None)` (`push_check` ve tur sonu temizliği).
    pub fn pop_pushed(&self, key: &Key) -> Option<String> {
        self.lock().pushed.remove(key)
    }
    /// Koşu bitişi: `_ACTIVE_RUN_ID` bu koşuysa boşalt, iptal olayını sil.
    pub fn finish(&self, run_id: &str) {
        self.release(run_id);
    }
    /// `push_check`: bekleyen anahtara yazılmış yanıt (çıkarmaz; Python `_PUSHED.get`).
    pub fn pushed(&self, key: &Key) -> Option<String> {
        self.lock().pushed.get(key).cloned()
    }

    /// `cancel_run`.
    pub fn cancel_run(&self, run_id: &str) -> Result<(), &'static str> {
        match self.lock().cancels.get(run_id) {
            None => Err("no active run with that id (already finished, or never started)"),
            Some(ev) => {
                ev.store(true, Ordering::SeqCst);
                Ok(())
            }
        }
    }

    /// `_LOCK` altında etkin koşu rezervasyonu: başka koşu etkinse (`briefing|working|deciding` ya da diske henüz yazılmamış
    /// ama iptal olayı kayıtlı) hata; değilse yeni kimlik etkin olur ve iptal bayrağı kaydedilir. Bu süreçte etkin olmasa da
    /// diskte canlı görünen koşu ([`guards::live_run`]: Python'un başlattığı) da engeldir, iki koşu aynı pane'lere yazmasın.
    ///
    /// Belge okuması kilit DIŞINDA yapılır (`/api/status` aynı kilidi bekler); bu arada etkin koşu değiştiyse baştan bakılır.
    pub fn reserve(
        &self,
        store: &OrchStore<'_>,
        new_id: &dyn Fn() -> String,
        now: f64,
    ) -> Result<String, String> {
        loop {
            let active = self.active_run();
            let loaded = active.as_deref().and_then(|id| store.load_run(id));
            let elsewhere = guards::live_run(store, active.as_deref(), now);
            let mut g = self.lock();
            if g.active != active {
                continue;
            }
            let ours = active.filter(|id| match &loaded {
                None => g.cancels.contains_key(id),
                Some(run) => guards::is_open(run),
            });
            if let Some(id) = ours.or(elsewhere) {
                return Err(format!(
                    "a run is already active ({id}) — cancel it or wait for it to finish"
                ));
            }
            let id = new_id();
            g.active = Some(id.clone());
            g.cancels
                .insert(id.clone(), Arc::new(AtomicBool::new(false)));
            return Ok(id);
        }
    }

    /// Kurulum hatasında rezervasyonu geri al (Python `except BaseException`). Koşunun bekleyen tur kayıtları da silinir: panikle
    /// biten turun kaydı [`OrchState::end_wait`]e ulaşamaz, kalsaydı ölü koşuya itilen sonuç kabul edilirdi.
    pub fn release(&self, run_id: &str) {
        let mut g = self.lock();
        if g.active.as_deref() == Some(run_id) {
            g.active = None;
        }
        g.cancels.remove(run_id);
        g.waiting.retain(|k| k.0 != run_id);
        g.pushed.retain(|k, _| k.0 != run_id);
    }

    pub fn cancel_flag(&self, run_id: &str) -> Option<Arc<AtomicBool>> {
        self.lock().cancels.get(run_id).cloned()
    }

    /// `_push_result`.
    pub fn push_result(
        &self,
        run_id: &str,
        name: &str,
        verdict: &str,
        text: &str,
        host: Option<&str>,
    ) -> bool {
        let envelope = format!("{VERDICT_MARKER} {}\n{END_MARKER}", strip(verdict));
        let formatted = if strip(text).is_empty() {
            envelope
        } else {
            format!("{}\n\n{envelope}", strip(text))
        };
        let mut g = self.lock();
        let key: Key = match host {
            Some(h) => (run_id.to_string(), h.to_string(), name.to_string()),
            None => {
                let matches: Vec<&Key> = g
                    .waiting
                    .iter()
                    .filter(|k| k.0 == run_id && k.2 == name)
                    .collect();
                if matches.len() != 1 {
                    return false;
                }
                matches[0].clone()
            }
        };
        if !g.waiting.contains(&key) {
            return false;
        }
        g.pushed.insert(key, formatted);
        true
    }
}

/// `active_summary`: `/api/status` `orch.active` görünümü (tam sonuç metni YOK). Etkin koşu ya da kaydı yoksa `null`.
pub fn active_summary(state: &OrchState, store: &OrchStore<'_>) -> Json {
    let Some(run) = state.active_run().and_then(|id| store.load_run(&id)) else {
        return Json::Null;
    };
    let field = |o: &Json, k: &str| o.get(k).cloned().unwrap_or(Json::Null);
    let task_head: String = match run.get("task") {
        Some(Json::Str(t)) => t.chars().take(120).collect(),
        _ => String::new(),
    };
    let participants = match run.get("participants") {
        Some(Json::Array(a)) => a
            .iter()
            .map(|p| {
                obj(vec![
                    ("host", field(p, "host")),
                    ("name", field(p, "name")),
                    ("cli", field(p, "cli")),
                    ("role", field(p, "role")),
                ])
            })
            .collect(),
        _ => Vec::new(),
    };
    let result_count = match run.get("results") {
        Some(Json::Array(a)) => i64::try_from(a.len()).unwrap_or(i64::MAX),
        _ => 0,
    };
    obj(vec![
        ("id", field(&run, "id")),
        ("status", field(&run, "status")),
        ("task_head", Json::Str(task_head)),
        ("participants", Json::Array(participants)),
        ("result_count", Json::Int(result_count)),
    ])
}

/// `http_runs`.
pub fn http_runs(store: &OrchStore<'_>) -> Out {
    out(
        obj(vec![
            ("ok", Json::Bool(true)),
            ("runs", Json::Array(store.list_runs(20))),
        ]),
        false,
    )
}

/// `http_run(run_id)`: `run_id` çağıranca `.strip()`lenmiş sorgu değeri.
pub fn http_run(store: &OrchStore<'_>, run_id: &str) -> Out {
    out(
        match store.load_run(run_id) {
            None => ok_false("no such run"),
            Some(run) => obj(vec![("ok", Json::Bool(true)), ("run", run)]),
        },
        false,
    )
}

/// `http_draft`: `participants` liste olmalı.
pub fn http_draft(store: &OrchStore<'_>, data: &Json) -> Out {
    match data.get("participants") {
        Some(Json::Array(a)) => match store.save_draft(a) {
            Ok(()) => out(ok_true(), true),
            // Python: yazım istisnası yakalanmaz (500); burada okuyan görsün diye hata gövdesi
            Err(e) => out(ok_false(&e), true),
        },
        _ => out(ok_false("participants must be an array"), true),
    }
}

/// `http_cancel`.
pub fn http_cancel(state: &OrchState, data: &Json) -> Out {
    let run_id = str_or_empty(data.get("run_id"));
    if run_id.is_empty() {
        return out(ok_false("run_id is required"), true);
    }
    match state.cancel_run(&run_id) {
        Ok(()) => out(ok_true(), true),
        Err(e) => out(ok_false(e), true),
    }
}

/// `http_result` (düz `_json`: notify yok).
pub fn http_result(state: &OrchState, data: &Json) -> Out {
    let run_id = str_or_empty(data.get("run_id"));
    let name = str_or_empty(data.get("name"));
    let verdict = str_or_empty(data.get("verdict"));
    let text = str_or_empty(data.get("text"));
    if run_id.is_empty() || name.is_empty() {
        return out(ok_false("run_id and name are required"), false);
    }
    if strip(&verdict).is_empty() {
        return out(ok_false("verdict is required"), false);
    }
    let host = data
        .get("host")
        .filter(|h| h.truthy())
        .map(|h| str_or_empty(Some(h)));
    if !state.push_result(&run_id, &name, &verdict, &text, host.as_deref()) {
        return out(
            ok_false(&format!(
                "no active turn is being waited on for run_id={} name={} (already answered, timed out, cancelled, or this run/participant doesn't exist)",
                repr_str(&run_id),
                repr_str(&name)
            )),
            false,
        );
    }
    out(ok_true(), false)
}

#[cfg(test)]
mod active_summary_tests {
    use super::*;
    use cops_state::{Backend, StateDir, StateDocs};

    #[test]
    fn none_without_active_run_and_compact_view_with_one() {
        let dir = tempfile::tempdir().unwrap();
        let sdir = StateDir::at(dir.path());
        let docs = StateDocs::isolated(sdir.clone(), Some(Backend::Files), "");
        let store = OrchStore {
            docs: &docs,
            dir: &sdir,
        };
        let state = OrchState::default();
        assert_eq!(active_summary(&state, &store), Json::Null);
        state.set_active(Some("r1".into()));
        assert_eq!(active_summary(&state, &store), Json::Null); // kayıt henüz yok
        let runs = dir.path().join("orchestration/runs");
        std::fs::create_dir_all(&runs).unwrap();
        let task = "ğ".repeat(130);
        let doc = format!(
            r#"{{"id":"r1","status":"working","task":"{task}","participants":[{{"host":"local","name":"a","cli":"claude","role":"worker","cwd":"/x"}}],"results":[{{}}]}}"#
        );
        std::fs::write(runs.join("r1.json"), doc).unwrap();
        let head = "ğ".repeat(120);
        let want = format!(
            r#"{{"id":"r1","status":"working","task_head":"{head}","participants":[{{"host":"local","name":"a","cli":"claude","role":"worker"}}],"result_count":1}}"#
        );
        assert_eq!(active_summary(&state, &store), Json::parse(&want).unwrap());
    }
}
