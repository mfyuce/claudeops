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
    /// `reply_marker(provider, cwd, sid)`: son asistan mesajının işareti (opak, yalnız eşitlik); `None` = desteklenmiyor/yok.
    fn reply_marker(&self, _sid: Option<&str>) -> Option<String> {
        None
    }
    /// `is_busy_now(name, pattern)`: son 8 satır, `strip_ansi`, desen arama; capture başarısızsa `false`.
    fn busy_now(&self, pattern: &str) -> bool;
    /// `_dialog_open(s, sid)`: oturum cevap bekleyen bir izin/soru kutusunda mı (tur bitmedi, yalnız durdu). Varsayılan
    /// `false` = DENETLENMEZ; gerçek oturum süren uygulama bunu vermeli.
    fn dialog_open(&self, _sid: Option<&str>) -> bool {
        false
    }
    /// `exchange.get("assistant", "")`.
    fn assistant(ex: &Self::Exchange) -> String;
    /// `diag_log("live_sid_discovered", ...)`.
    fn live_sid_discovered(&self, _sid: &str) {}
    /// `diag_log("live_sid_unknown", ...)`: süre bitti, kimlik hiç bulunamadı (transkript hiç okunmadı).
    /// `shared`: neden, aynı klasördeki başka oturum yüzünden belirlenemeyen kimlik.
    fn live_sid_unknown(&self, _shared: bool) {}
    /// `provider.live_sid_shared(cwd, snapshot)`; bu yeteneği olmayan sağlayıcıda `false`.
    fn live_sid_shared(&self) -> bool {
        false
    }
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
    /// `live_snapshot is not None`: `sid` yokken kimlik bulunana kadar transkript OKUNMAZ (cwd'nin en yenisi kardeş oturumun
    /// cevabı olabilir).
    pub has_live_snapshot: bool,
    pub timeout: f64,
    pub poll: f64,
    pub stable_polls: u32,
    pub require_marker: Option<String>,
    /// Gönderimden ÖNCEKİ [`TurnIo::reply_marker`]: aynı soruya aynı cevap gelince metin değişmez, işaretin ilerlemesi
    /// "değişti" sayılır. `None` = yalnız metin karşılaştırılır.
    pub baseline_marker: Option<String>,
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
            baseline_marker: None,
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
///
/// Meşgul deseni metin okumasının İKİ yanında aranır: yalnız sonra bakılırsa arada biten turun ARA mesajı, yalnız önce
/// bakılırsa henüz başlamamış turunki yanıt sanılır. Açık diyalog varken (desen o sırada da kaybolur) tur bitmiş sayılmaz.
pub fn wait_for_reply<I: TurnIo>(
    io: &I,
    baseline: &I::Exchange,
    opts: &WaitOpts,
) -> Option<String> {
    let pattern = opts.pattern.as_deref().filter(|p| !p.is_empty());
    let mut previous: Option<(I::Exchange, Option<String>)> = None;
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
            let Some(found) = io.discover_live_sid().filter(|s| !s.is_empty()) else {
                continue;
            };
            io.live_sid_discovered(&found);
            sid = Some(found);
        }
        let idle_before = pattern.is_some_and(|p| !io.busy_now(p));
        // İşaret okumanın iki yanında alınır: arada ilerlediyse eldeki metin ona ait olmayabilir, bu yoklamada kullanılmaz.
        let before = opts
            .baseline_marker
            .as_ref()
            .and_then(|_| io.reply_marker(sid.as_deref()));
        let exchange = io.last_exchange(sid.as_deref());
        let marker = before.filter(|m| io.reply_marker(sid.as_deref()).as_ref() == Some(m));
        let Some(exchange) = exchange else {
            none_streak += 1;
            if none_streak >= NONE_STREAK_LIMIT {
                return None;
            }
            continue;
        };
        none_streak = 0;
        let text = I::assistant(&exchange);
        // boş yanıt "bitti" sayılmaz (yeni oturumun satırı turundan önce görünür)
        let advanced = marker.is_some() && marker != opts.baseline_marker;
        let changed = (exchange != *baseline || advanced) && !text.is_empty();
        let marker_ok = opts
            .require_marker
            .as_deref()
            .is_none_or(|m| text.contains(m));
        if let Some(p) = pattern {
            // Diyalog son meşguliyet denetiminden ÖNCE: arada kapandıysa süren tur orada görünür.
            if idle_before
                && changed
                && marker_ok
                && !io.dialog_open(sid.as_deref())
                && !io.busy_now(p)
            {
                remember(io, opts, sid.as_deref());
                return Some(text);
            }
        } else {
            let current = (exchange, marker);
            if changed && previous.as_ref() == Some(&current) {
                stable_count += 1;
            } else {
                stable_count = u32::from(changed);
            }
            previous = Some(current);
            if changed
                && marker_ok
                && stable_count >= opts.stable_polls
                && !io.dialog_open(sid.as_deref())
            {
                remember(io, opts, sid.as_deref());
                return Some(text);
            }
        }
    }
    if sid.is_none() && opts.has_live_snapshot {
        io.live_sid_unknown(io.live_sid_shared());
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
        hidden: bool,
        reads: std::cell::Cell<u32>,
        unknown: std::cell::Cell<u32>,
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
            (!self.hidden).then(|| "fresh".into())
        }
        fn live_sid_unknown(&self, _shared: bool) {
            self.unknown.set(self.unknown.get() + 1);
        }
        fn last_exchange(&self, _sid: Option<&str>) -> Option<String> {
            self.reads.set(self.reads.get() + 1);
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
    fn undiscovered_sid_never_reads_the_transcript() {
        let io = Io {
            hidden: true,
            ..Io::default()
        };
        let opts = WaitOpts {
            has_live_snapshot: true,
            stable_polls: 1,
            timeout: 5.0,
            ..WaitOpts::default()
        };
        assert_eq!(wait_for_reply(&io, &String::new(), &opts), None);
        assert_eq!((io.reads.get(), io.unknown.get()), (0, 1));
    }

    /// Her yoklamada `(metin, işaret)` dizisinin sıradaki adımı; dizi bitince sonuncusu.
    struct Steps {
        clock: std::cell::Cell<f64>,
        at: std::cell::Cell<usize>,
        steps: Vec<(&'static str, Option<&'static str>)>,
    }

    impl Steps {
        fn new(steps: &[(&'static str, Option<&'static str>)]) -> Steps {
            Steps {
                clock: std::cell::Cell::new(0.0),
                at: std::cell::Cell::new(0),
                steps: steps.to_vec(),
            }
        }
        fn step(&self) -> (&'static str, Option<&'static str>) {
            self.steps[self.at.get().min(self.steps.len() - 1)]
        }
    }

    impl TurnIo for Steps {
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
            None
        }
        fn last_exchange(&self, _sid: Option<&str>) -> Option<String> {
            let text = self.step().0.to_string();
            self.at.set(self.at.get() + 1);
            Some(text)
        }
        fn reply_marker(&self, _sid: Option<&str>) -> Option<String> {
            self.step().1.map(String::from)
        }
        fn busy_now(&self, _pattern: &str) -> bool {
            false
        }
        fn assistant(ex: &String) -> String {
            ex.clone()
        }
    }

    fn same_answer(steps: &[(&'static str, Option<&'static str>)], pattern: Option<&str>, base: Option<&str>) -> Option<String> {
        let opts = WaitOpts {
            pattern: pattern.map(String::from),
            sid: Some("s".into()),
            timeout: 5.0,
            baseline_marker: base.map(String::from),
            ..WaitOpts::default()
        };
        wait_for_reply(&Steps::new(steps), &"yanit".to_string(), &opts)
    }

    #[test]
    fn identical_answer_is_a_reply_only_when_the_marker_moved() {
        for pattern in [None, Some("Esc")] {
            let moved = [("yanit", Some("m1")), ("yanit", Some("m2"))];
            assert_eq!(same_answer(&moved, pattern, Some("m1")).as_deref(), Some("yanit"));
            assert_eq!(same_answer(&[("yanit", Some("m1"))], pattern, Some("m1")), None);
            assert_eq!(same_answer(&[("yanit", Some("m2"))], pattern, None), None);
            assert_eq!(same_answer(&[("yanit", None)], pattern, Some("m1")), None);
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
