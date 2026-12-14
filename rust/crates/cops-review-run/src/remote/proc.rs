//! `RemoteReviewProc` (Python `review_remote_run.py`): `_execute`un beklediği süreç sözleşmesinin (`communicate`/`wait`/`poll`/
//! `terminate`/`abort`) uzak karşılığı. Gerçek süreç YOK (`pid` yok: `killpg` dokunmaz). Saat/uyku sürücünün [`super::RemoteReviewIo`]sundan
//! gelir (testte sanal saat). `abort` başka iş parçacığından çağrılabilir (iptal): bayrak atomik, uzak oturum kapatılır.
use super::driver::RemoteReviewDriver;
use crate::text::report_head;
use cops_review_core::py;
use cops_state::json::Json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub const POLL_SECONDS: f64 = 10.0;
/// Gönderimden sonra bu süre dolmadan "bitti" denmez (busy bayrağı henüz dönmemiş olabilir).
pub const MIN_WAIT_SECONDS: f64 = 20.0;
/// Gönderimden sonra bu süre içinde, eşleşen yanıt yokken `running: False` ölü sayılmaz.
pub const START_GRACE_SECONDS: f64 = 30.0;
/// busy=False + aynı cevap art arda bu kadar yoklamada görülürse bitti.
pub const STABLE_POLLS: u32 = 2;

/// Yoklama zamanlamaları (testte küçültülür; Python `rrun.POLL_SECONDS` vb.).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcTiming {
    pub poll_seconds: f64,
    pub min_wait: f64,
    pub start_grace: f64,
}

impl Default for ProcTiming {
    fn default() -> Self {
        ProcTiming {
            poll_seconds: POLL_SECONDS,
            min_wait: MIN_WAIT_SECONDS,
            start_grace: START_GRACE_SECONDS,
        }
    }
}

/// `communicate` sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum CommOutcome {
    /// `(rapor, hata)`.
    Done(String, String),
    /// Python `subprocess.TimeoutExpired`.
    TimedOut,
    /// Yoklama kancası "bırak" dedi (servis kapanışı): sonuç YOK, uzak oturum kapatılmadı.
    Abandoned,
}

#[derive(Default)]
struct Inner {
    started: bool,
    sent_at: f64,
    before: String,
    last: String,
    error: String,
}

pub struct RemoteReviewProc {
    driver: Arc<RemoteReviewDriver>,
    model: String,
    effort: String,
    prompt: String,
    report_ok: fn(&str) -> bool,
    timing: ProcTiming,
    returncode: Mutex<Option<i32>>,
    aborted: AtomicBool,
    inner: Mutex<Inner>,
}

/// `_REPORT_HEAD_RE.search(t)`: `## R-n |` başlığı.
pub fn default_report_ok(t: &str) -> bool {
    report_head(t)
}

impl RemoteReviewProc {
    pub fn new(
        driver: Arc<RemoteReviewDriver>,
        model: &str,
        effort: &str,
        prompt: &str,
        report_ok: fn(&str) -> bool,
    ) -> RemoteReviewProc {
        let timing = driver.io().proc_timing();
        RemoteReviewProc {
            driver,
            model: model.to_string(),
            effort: effort.to_string(),
            prompt: prompt.to_string(),
            report_ok,
            timing,
            returncode: Mutex::new(None),
            aborted: AtomicBool::new(false),
            inner: Mutex::new(Inner::default()),
        }
    }

    /// `poll()`: `None` = hâlâ çalışıyor.
    pub fn poll(&self) -> Option<i32> {
        *self
            .returncode
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set_rc(&self, rc: i32) {
        *self
            .returncode
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(rc);
    }

    pub fn aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    /// `wait(timeout)`: `_terminate`un SIGTERM sonrası beklemesi: uzak oturumu kapat.
    pub fn wait(&self) -> i32 {
        self.abort();
        self.poll().unwrap_or(1)
    }

    /// `terminate()` = `abort()`.
    pub fn terminate(&self) {
        self.abort();
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        self.stop();
    }

    fn stop(&self) {
        self.driver.stop();
    }

    /// `_matches(st)`: yoklanan değişim BİZİM istemimize mi ait (eski konuşmanın artığı değil)?
    fn matches(before: &str, assistant: &str) -> bool {
        !py::strip(assistant).is_empty() && assistant != before
    }

    /// `communicate(timeout)`. `hook` her yoklama döngüsünde (uykudan sonra) çağrılır; `true` = bırak (servis kapanışı).
    pub fn communicate(&self, timeout: Option<f64>, hook: &mut dyn FnMut() -> bool) -> CommOutcome {
        let io = self.driver.io().clone();
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if self.aborted() {
            // zaman aşımı / iptal sonrası ikinci çağrı: eldeki kısmi metin
            if self.poll().is_none() {
                self.set_rc(1);
            }
            let err = if g.error.is_empty() {
                "aborted".to_string()
            } else {
                g.error.clone()
            };
            return CommOutcome::Done(g.last.clone(), err);
        }
        let deadline = timeout.map(|t| io.clock() + t);
        if !g.started {
            let res = self.driver.start(&self.model, &self.effort);
            if !res.get("ok").is_some_and(Json::truthy) {
                self.set_rc(1);
                let e = if res.get("error").is_some_and(Json::truthy) {
                    py::str_or_empty(res.get("error"))
                } else {
                    "failed".into()
                };
                return CommOutcome::Done(String::new(), format!("remote start: {e}"));
            }
            g.started = true;
            g.before = self.driver.poll().assistant;
            let res = self.driver.send(&self.prompt);
            if !res.get("ok").is_some_and(Json::truthy) {
                self.stop();
                self.set_rc(1);
                let e = if res.get("error").is_some_and(Json::truthy) {
                    py::str_or_empty(res.get("error"))
                } else {
                    "failed".into()
                };
                return CommOutcome::Done(String::new(), format!("remote send: {e}"));
            }
            g.sent_at = io.clock();
        }
        let (mut stable, mut prev): (u32, Option<String>) = (0, None);
        loop {
            if self.aborted() {
                break;
            }
            if let Some(d) = deadline {
                if io.clock() > d {
                    return CommOutcome::TimedOut;
                }
            }
            io.sleep(self.timing.poll_seconds);
            if hook() {
                return CommOutcome::Abandoned;
            }
            let st = self.driver.poll();
            let matched = Self::matches(&g.before, &st.assistant);
            if matched {
                g.last = st.assistant.clone();
            }
            if st.running == Some(false)
                && !(!matched && io.clock() - g.sent_at < self.timing.start_grace)
            {
                self.stop();
                let ok = matched && (self.report_ok)(&g.last);
                self.set_rc(if ok { 0 } else { 1 });
                let err = if ok {
                    String::new()
                } else if g.error.is_empty() {
                    "remote session ended before a report".to_string()
                } else {
                    g.error.clone()
                };
                return CommOutcome::Done(g.last.clone(), err);
            }
            if !matched || !st.busy_false() || io.clock() - g.sent_at < self.timing.min_wait {
                stable = 0;
                prev = None;
                continue;
            }
            stable = if prev.as_deref() == Some(g.last.as_str()) {
                stable + 1
            } else {
                1
            };
            prev = Some(g.last.clone());
            if stable >= STABLE_POLLS {
                self.stop();
                let ok = (self.report_ok)(&g.last);
                self.set_rc(if ok { 0 } else { 2 });
                return CommOutcome::Done(
                    g.last.clone(),
                    if ok {
                        String::new()
                    } else {
                        "report format missing (no `## R-n |` heading, no 'BULGU YOK')".into()
                    },
                );
            }
        }
        self.set_rc(1);
        let err = if g.error.is_empty() {
            "cancelled".to_string()
        } else {
            g.error.clone()
        };
        CommOutcome::Done(g.last.clone(), err)
    }
}
