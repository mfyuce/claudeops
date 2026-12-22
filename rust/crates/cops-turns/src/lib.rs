//! `turns.wait_for_reply` portu: enjekte edilen mesajın turu BİTENE kadar bekler, yeni asistan metnini döndürür
//! (zaman aşımı/iptal/transkript okunamaz = `None`). Döngü Python gövdesiyle adım adım aynıdır (yoklama sırası, iptal
//! denetiminin uyku öncesi ve sonrası iki yerde olması, `push_check` önceliği, art arda 5 boş okumada vazgeçme).
//! Dış olgular (monotonik saat, uyku, ekran, transkript) [`TurnIo`]dan gelir; test sahte saatle koşar.

/// Bekleme döngüsünün dış dünyası.
pub trait TurnIo {
    /// `last_exchange` değeri (eşitlik: Python `dict ==`).
    type Exchange: PartialEq + Clone;
    /// `time.monotonic()`.
    fn now(&self) -> f64;
    /// `time.sleep(secs)`.
    fn sleep(&self, secs: f64);
    /// `cancel is not None and cancel.is_set()`; iptal olayı yoksa hep `false`.
    fn cancelled(&self) -> bool;
    /// `push_check()`; yoksa hep `None`.
    fn push_check(&self) -> Option<String>;
    /// `provider.discover_live_sid(cwd, live_snapshot)`.
    fn discover_live_sid(&self) -> Option<String>;
    /// `provider.last_exchange(cwd, sid)`; `None` = okunamadı.
    fn last_exchange(&self, sid: Option<&str>) -> Option<Self::Exchange>;
    /// `is_busy_now(name, pattern)`: son 8 satır, `strip_ansi`, desen arama; capture başarısızsa `false`.
    fn busy_now(&self, pattern: &str) -> bool;
    /// `exchange.get("assistant", "")`.
    fn assistant(ex: &Self::Exchange) -> String;
    /// `diag_log("live_sid_discovered", ...)`.
    fn live_sid_discovered(&self, _sid: &str) {}
    /// `provider.remember_live_sid(s.name, sid)`: tur sırasında keşfedilen kimlik, yanıtı oradan okununca.
    fn remember_live_sid(&self, _sid: &str) {}
}

/// `wait_for_reply` parametreleri (varsayılanlar `/v1` çağıranınki).
#[derive(Debug, Clone)]
pub struct WaitOpts {
    /// `provider.busy_status_pattern()`.
    pub pattern: Option<String>,
    /// Oturumun bilinen sid'i (`s.sid`).
    pub sid: Option<String>,
    /// `live_snapshot is not None`.
    pub has_live_snapshot: bool,
    pub timeout: f64,
    pub poll: f64,
    pub stable_polls: u32,
    pub require_marker: Option<String>,
}

impl Default for WaitOpts {
    fn default() -> WaitOpts {
        WaitOpts {
            pattern: None,
            sid: None,
            has_live_snapshot: false,
            timeout: TIMEOUT_SECONDS,
            poll: POLL_INTERVAL_SECONDS,
            stable_polls: 2,
            require_marker: None,
        }
    }
}

pub const TIMEOUT_SECONDS: f64 = 180.0;
pub const POLL_INTERVAL_SECONDS: f64 = 0.5;
const NONE_STREAK_LIMIT: u32 = 5;

/// Oturumun bilmediği (`opts.sid` yok) ama turda bulunan kimliği kaydettirir.
fn remember<I: TurnIo>(io: &I, opts: &WaitOpts, sid: Option<&str>) {
    if let (None, Some(found)) = (&opts.sid, sid) {
        io.remember_live_sid(found);
    }
}

/// Bekle; `Some(metin)` = tur bitti (ya da `push_check` sonucu), `None` = zaman aşımı/iptal/okunamaz.
pub fn wait_for_reply<I: TurnIo>(
    io: &I,
    baseline: &I::Exchange,
    opts: &WaitOpts,
) -> Option<String> {
    let pattern = opts.pattern.as_deref().filter(|p| !p.is_empty());
    let mut previous: Option<I::Exchange> = None;
    let mut stable_count: u32 = 0;
    let mut none_streak: u32 = 0;
    let mut sid = opts.sid.clone();
    let deadline = io.now() + opts.timeout;
    while io.now() < deadline {
        if io.cancelled() {
            return None;
        }
        io.sleep(opts.poll);
        if io.cancelled() {
            return None;
        }
        if let Some(pushed) = io.push_check() {
            return Some(pushed);
        }
        if sid.is_none() && opts.has_live_snapshot {
            if let Some(found) = io.discover_live_sid().filter(|s| !s.is_empty()) {
                io.live_sid_discovered(&found);
                sid = Some(found);
            }
        }
        let Some(exchange) = io.last_exchange(sid.as_deref()) else {
            none_streak += 1;
            if none_streak >= NONE_STREAK_LIMIT {
                return None;
            }
            continue;
        };
        none_streak = 0;
        let text = I::assistant(&exchange);
        // boş yanıt "bitti" sayılmaz (yeni oturumun satırı turundan önce görünür)
        let changed = exchange != *baseline && !text.is_empty();
        let marker_ok = opts
            .require_marker
            .as_deref()
            .is_none_or(|m| text.contains(m));
        if let Some(p) = pattern {
            if !io.busy_now(p) && changed && marker_ok {
                remember(io, opts, sid.as_deref());
                return Some(text);
            }
        } else {
            if changed && previous.as_ref() == Some(&exchange) {
                stable_count += 1;
            } else {
                stable_count = u32::from(changed);
            }
            previous = Some(exchange);
            if changed && marker_ok && stable_count >= opts.stable_polls {
                remember(io, opts, sid.as_deref());
                return Some(text);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Io {
        clock: std::cell::Cell<f64>,
        saved: std::cell::RefCell<Vec<String>>,
    }

    impl TurnIo for Io {
        type Exchange = String;
        fn now(&self) -> f64 {
            self.clock.get()
        }
        fn sleep(&self, secs: f64) {
            self.clock.set(self.clock.get() + secs);
        }
        fn cancelled(&self) -> bool {
            false
        }
        fn push_check(&self) -> Option<String> {
            None
        }
        fn discover_live_sid(&self) -> Option<String> {
            Some("fresh".into())
        }
        fn last_exchange(&self, _sid: Option<&str>) -> Option<String> {
            Some("ans".into())
        }
        fn busy_now(&self, _pattern: &str) -> bool {
            false
        }
        fn assistant(ex: &String) -> String {
            ex.clone()
        }
        fn remember_live_sid(&self, sid: &str) {
            self.saved.borrow_mut().push(sid.to_string());
        }
    }

    #[test]
    fn discovered_sid_is_remembered_only_when_the_session_had_none() {
        for (sid, want) in [(None, vec!["fresh".to_string()]), (Some("known".to_string()), vec![])] {
            let io = Io::default();
            let opts = WaitOpts {
                sid,
                has_live_snapshot: true,
                stable_polls: 1,
                ..WaitOpts::default()
            };
            assert_eq!(wait_for_reply(&io, &String::new(), &opts).as_deref(), Some("ans"));
            assert_eq!(*io.saved.borrow(), want);
        }
    }
}
