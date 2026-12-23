//! `web_orch._wait_for_reply_remote` portu: `turns.wait_for_reply`in uzak-host eşdeğeri (pane/transkript okuması `web_hosts`
//! proxy'sinden). Dış olgular [`RemoteIo`]da; döngü Python ile adım adım aynı. Bağ yok.

use cops_state::Json;
use std::sync::atomic::{AtomicBool, Ordering};

/// `REMOTE_FETCH_FAILURES_BEFORE_GIVEUP`.
pub const FETCH_FAILURES_BEFORE_GIVEUP: u32 = 5;

pub trait RemoteIo {
    /// `time.monotonic()`.
    fn monotonic(&self) -> f64;
    /// `time.sleep`.
    fn sleep(&self, secs: f64);
    /// `_remote_exchange(host, name)`: `(son çift, kalıcı hata mı)`.
    fn exchange(&self) -> (Option<Json>, bool);
    /// `_remote_busy_now(host, name, pattern)` (hatada `true` = meşgul).
    fn busy_now(&self, pattern: &str) -> bool;
    /// `_remote_dialog_open(host, name)` (host'a ulaşılamazsa `true`). Varsayılan `false` = DENETLENMEZ; gerçek uygulama
    /// [`crate::host::remote_dialog_open`]a bağlamalı.
    fn dialog_open(&self) -> bool {
        false
    }
    /// `push_check()`; yoksa hep `None`.
    fn push_check(&self) -> Option<String> {
        None
    }
}

fn assistant_of(ex: &Json) -> String {
    match ex.get("assistant") {
        Some(Json::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

/// Python `exchange.get("assistant", "")` metin olmayabilir; `in` denetimi metinle yapılır (diğerleri boş sayılır).
#[allow(clippy::too_many_arguments)]
pub fn wait_for_reply_remote<I: RemoteIo>(
    io: &I,
    pattern: Option<&str>,
    baseline: &Json,
    timeout: f64,
    poll: f64,
    stable_polls: u32,
    require_marker: Option<&str>,
    cancel: &AtomicBool,
) -> Option<String> {
    let pattern = pattern.filter(|p| !p.is_empty());
    let mut previous: Option<Json> = None;
    let mut stable_count: u32 = 0;
    let mut fail_streak: u32 = 0;
    let deadline = io.monotonic() + timeout;
    while io.monotonic() < deadline {
        if cancel.load(Ordering::SeqCst) {
            return None;
        }
        io.sleep(poll);
        if cancel.load(Ordering::SeqCst) {
            return None;
        }
        if let Some(pushed) = io.push_check() {
            return Some(pushed);
        }
        // Meşguliyet okumanın iki yanında, diyalog arada: gerekçe `cops_turns::wait_for_reply`.
        let idle_before = pattern.is_some_and(|p| !io.busy_now(p));
        let (exchange, fatal) = io.exchange();
        let Some(exchange) = exchange else {
            fail_streak += 1;
            if fatal || fail_streak >= FETCH_FAILURES_BEFORE_GIVEUP {
                return None;
            }
            continue;
        };
        fail_streak = 0;
        let text = assistant_of(&exchange);
        let changed = exchange != *baseline && !text.is_empty(); // boş yanıt "bitti" sayılmaz
        let marker_ok = require_marker.is_none_or(|m| text.contains(m));
        if let Some(p) = pattern {
            if idle_before && changed && marker_ok && !io.dialog_open() && !io.busy_now(p) {
                return Some(text);
            }
        } else {
            if changed && previous.as_ref() == Some(&exchange) {
                stable_count += 1;
            } else {
                stable_count = u32::from(changed);
            }
            previous = Some(exchange);
            if changed && marker_ok && stable_count >= stable_polls && !io.dialog_open() {
                return Some(text);
            }
        }
    }
    None
}
