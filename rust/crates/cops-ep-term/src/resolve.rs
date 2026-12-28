//! Ad -> tek, canlı, tmux'lu oturum (web.py `_find_running_for_action`, `_term_resolve`, `_term_resolve_for_output`).
//!
//! Önbellek (`_TERM_OUTPUT_RESOLVE_TTL`, 30 sn, KISALTILMAZ: CLAUDE.md "Perf"): yalnız BAŞARILI çözüm saklanır (ad -> oturum
//! adı + cli, an); hata önbelleğe girmez ve o adın kaydını siler. Süre içinde tam tarama yapılmaz (ad tmux'ta yaşadıkça
//! oturum adı ve cli sabit); tmux okuması başarısız olunca çağıran kaydı düşürür ([`Resolver::forget`]). Python'daki
//! önbellek `/ws/term` ile ORTAK, bu önbellek yalnız copsd'nin iki REST ucunun (R3: `docs/rs-ep-term.md`).
use crate::err::{err, Key};
use cops_state::{Json, Map};
use cops_tmux::HostPane;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// web.py `_TERM_OUTPUT_RESOLVE_TTL`.
pub const RESOLVE_TTL: Duration = Duration::from_secs(30);

/// Taramadan gelen canlı süreç (Python `Session`ın kullanılan alanları).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Live {
    pub name: String,
    pub pid: u32,
    pub cli: String,
}

/// Çözülen hedef: tmux oturum adı ve mod deseni için cli.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// tmux hedefi: oturum adı ya da (shell içinde elle açılan CLI) [`cops_tmux::pane_target`].
    pub name: String,
    pub cli: String,
    /// Yalnız içeride açılan CLI'de.
    pub host: Option<HostPane>,
}

/// Çözümün dış dünyası (üretimde `/proc` + tmux + `instances.json`; testte sahte).
pub trait Probe: Send + Sync {
    /// `find_sessions(measure_cpu=False)` sırasıyla. `Err` = süreç tablosu okunamadı (Python'da istisna).
    fn sessions(&self) -> Result<Vec<Live>, String>;
    /// `inst_mod.get_instance(name) is not None`.
    fn registered(&self, name: &str) -> bool;
    /// `is_tmux_backed(pid)` (bu soketin tmux sunucusu ata zincirinde mi).
    fn tmux_backed(&self, pid: u32) -> bool;
    /// `tmux_host_pane(pid, name)`: süreç başka bir oturumun pane'inde mi.
    fn host_pane(&self, _pid: u32, _name: &str) -> Option<HostPane> {
        None
    }
    /// `tmux_has_session(name)`; tmux sorulamadıysa `false` (Python `except: False`).
    fn has_session(&self, name: &str) -> bool;
    /// `handover.open_dialog_reason` (yalnız `auto:true` yazma): oturum bir diyalogda bekliyorsa nedeni, değilse ""
    /// (varsayılan: bilinmiyor = diyalog yok; üretim [`crate::SysProbe`] süreç kaydı + transkripte bakar).
    fn open_dialog(&self, _name: &str) -> String {
        String::new()
    }
    /// `_is_busy_cached(s)` (yalnız `/api/context`): oturum şu an bir tur işliyor mu; `None` = bilinmiyor (Python'da da
    /// yanlış sayılır). Varsayılan: bilinmiyor. Üretim [`crate::SysProbe`] ekranın son satırlarına bakar.
    fn busy(&self, _name: &str, _cli: &str) -> Option<bool> {
        None
    }
}

/// `_find_running_for_action(name)` sonucu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Exact(Vec<Live>),
    UniqueBase(Live),
    Ambiguous(Vec<Live>),
    None,
}

/// `_find_running_for_action(name)` (cli süzgeçsiz): önce tam ad; yoksa taban adı `name` olan VE kendi adı kayıtlı olmayan
/// süreçler (2+ = belirsiz).
pub fn find_for_action(probe: &dyn Probe, name: &str) -> Result<Found, String> {
    find_for_action_with(probe, name, true)
}

/// `base_fallback == false`: çok kullanıcı kipi (Python `authz.has_authorizer()`); tam ad yoksa [`Found::None`] (yetki
/// istekteki ada verildiği için taban ad başkasının oturumunu açabilirdi; belirsizlik de aday adı sızdırmaz).
pub fn find_for_action_with(
    probe: &dyn Probe,
    name: &str,
    base_fallback: bool,
) -> Result<Found, String> {
    let sessions = probe.sessions()?;
    let exact: Vec<Live> = sessions
        .iter()
        .filter(|s| s.name == name)
        .cloned()
        .collect();
    if !exact.is_empty() {
        return Ok(Found::Exact(exact));
    }
    if !base_fallback {
        return Ok(Found::None);
    }
    let mut base: Vec<Live> = sessions
        .into_iter()
        .filter(|s| {
            cops_procscan::session::base_name(&s.name) == name && !probe.registered(&s.name)
        })
        .collect();
    Ok(match base.len() {
        0 => Found::None,
        1 => Found::UniqueBase(base.remove(0)),
        _ => Found::Ambiguous(base),
    })
}

/// `_term_resolve(name, lang)`: `Ok(Ok(hedef))`, `Ok(Err(hata kare))`; dış `Err` = tarama istisnası.
pub fn term_resolve(
    probe: &dyn Probe,
    name: &str,
    en: bool,
) -> Result<Result<Target, Json>, String> {
    term_resolve_with(probe, name, en, true)
}

/// [`term_resolve`]; `base_fallback` için bkz. [`find_for_action_with`].
pub fn term_resolve_with(
    probe: &dyn Probe,
    name: &str,
    en: bool,
    base_fallback: bool,
) -> Result<Result<Target, Json>, String> {
    let mut found = match find_for_action_with(probe, name, base_fallback)? {
        Found::None => return Ok(Err(err(en, Key::NotRunning, name, ""))),
        Found::Ambiguous(procs) => {
            let c: Vec<&str> = procs.iter().map(|s| s.name.as_str()).collect();
            return Ok(Err(err(en, Key::AmbiguousName, name, &c.join(", "))));
        }
        Found::Exact(procs) => procs
            .into_iter()
            .map(|s| {
                let host = probe.host_pane(s.pid, &s.name);
                (s, host)
            })
            .collect::<Vec<_>>(),
        Found::UniqueBase(s) => {
            let host = probe.host_pane(s.pid, &s.name);
            vec![(s, host)]
        }
    };
    // Aynı adda kabuk satırı da varsa oturumun sahibi (içeride olmayan) kazanır.
    let at = found.iter().position(|(_, h)| h.is_none()).unwrap_or(0);
    let (s, host) = found.swap_remove(at);
    if let Some(host) = host {
        return Ok(Ok(Target {
            name: cops_tmux::pane_target(&host.pane_id),
            cli: s.cli,
            host: Some(host),
        }));
    }
    if !probe.tmux_backed(s.pid) {
        return Ok(Err(err(en, Key::NotTmuxBacked, name, "")));
    }
    if !probe.has_session(&s.name) {
        return Ok(Err(err(en, Key::TermSessionGone, name, "")));
    }
    Ok(Ok(Target {
        name: s.name,
        cli: s.cli,
        host: None,
    }))
}

/// Python `_term_resolve(name, lang, exact=True)` (uzak değnekçi A2): YALNIZ tam ad eşleşmesi; yok/belirsiz/`unique_base` hepsi
/// `{"ok": false, "error": "no_exact_match"}` (`not_running`/`ambiguous_name` DEĞİL, kod/ileti yok). Sonrası [`term_resolve_with`] ile aynı.
pub fn term_resolve_exact_with(
    probe: &dyn Probe,
    name: &str,
    en: bool,
    base_fallback: bool,
) -> Result<Result<Target, Json>, String> {
    match find_for_action_with(probe, name, base_fallback)? {
        Found::Exact(_) => term_resolve_with(probe, name, en, base_fallback),
        _ => {
            let mut m = Map::new();
            m.insert("ok".into(), Json::Bool(false));
            m.insert("error".into(), Json::Str("no_exact_match".into()));
            Ok(Err(Json::Object(m)))
        }
    }
}

/// `_term_output_resolve_cache` + `_term_resolve_for_output`.
pub struct Resolver {
    ttl: Duration,
    /// Çok kullanıcı: taban ad geri düşüşü yok ([`Resolver::exact_only`]).
    exact_only: bool,
    cache: Mutex<HashMap<String, (Target, Instant)>>,
    /// Son taramanın başladığı an ve sonucu ([`Resolver::shared_sessions`], R-B2a-4).
    scan: Mutex<Option<(Instant, Vec<Live>)>>,
}

/// Paylaşılan tarama sonucunu veren [`Probe`] sarmalayıcısı; diğer sorular asıl probe'a.
struct Scanned<'a> {
    inner: &'a dyn Probe,
    sessions: Vec<Live>,
}

impl Probe for Scanned<'_> {
    fn sessions(&self) -> Result<Vec<Live>, String> {
        Ok(self.sessions.clone())
    }
    fn registered(&self, name: &str) -> bool {
        self.inner.registered(name)
    }
    fn tmux_backed(&self, pid: u32) -> bool {
        self.inner.tmux_backed(pid)
    }
    fn has_session(&self, name: &str) -> bool {
        self.inner.has_session(name)
    }
    fn host_pane(&self, pid: u32, name: &str) -> Option<HostPane> {
        self.inner.host_pane(pid, name)
    }
    fn open_dialog(&self, name: &str) -> String {
        self.inner.open_dialog(name)
    }
}

impl Default for Resolver {
    fn default() -> Self {
        Resolver::with_ttl(RESOLVE_TTL)
    }
}

impl Resolver {
    /// Testler için süre; üretim [`RESOLVE_TTL`] ([`Resolver::default`]).
    pub fn with_ttl(ttl: Duration) -> Resolver {
        Resolver {
            ttl,
            exact_only: false,
            cache: Mutex::new(HashMap::new()),
            scan: Mutex::new(None),
        }
    }

    /// Çok kullanıcı kipi (copsd'ye yerel uç yetki kancası takılı = Python'da authorizer kayıtlı): yalnız tam ad.
    pub fn exact_only(mut self) -> Resolver {
        self.exact_only = true;
        self
    }

    pub fn is_exact_only(&self) -> bool {
        self.exact_only
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Target, Instant)>> {
        // zehirlenmiş kilit: içerik yalnız önbellek, kurtarılır (panikleyen istek 500 aldı)
        self.cache.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `_term_resolve_for_output(name, lang)`.
    pub fn resolve(
        &self,
        probe: &dyn Probe,
        name: &str,
        en: bool,
    ) -> Result<Result<Target, Json>, String> {
        let now = Instant::now();
        if let Some((t, at)) = self.lock().get(name) {
            if now.saturating_duration_since(*at) < self.ttl {
                return Ok(Ok(t.clone()));
            }
        }
        let scanned = Scanned {
            inner: probe,
            sessions: self.shared_sessions(probe, now)?,
        };
        match term_resolve_with(&scanned, name, en, !self.exact_only) {
            Ok(Ok(t)) => {
                self.lock().insert(name.to_string(), (t.clone(), now));
                Ok(Ok(t))
            }
            other => {
                // Python: hata dalında `pop`; istisnada önbelleğe dokunulmaz (Python'da istisna `pop`a varmaz)
                if let Ok(Err(_)) = other {
                    self.forget(name);
                }
                other
            }
        }
    }

    /// `web._shared_find_sessions(since)` (tek-uçuş, R-B2a-4): `since`ten SONRA başlamış taramanın sonucu (çağıranın kendi
    /// taramasıyla aynı tazelik), yoksa kilit altında yeni tarama. Soğuk önbellekte eşzamanlı N çözüm (farklı adlar dahil)
    /// en çok iki tarama yapar; sıralı çağrılar ayrı tarar. Tarama hatası saklanmaz.
    fn shared_sessions(&self, probe: &dyn Probe, since: Instant) -> Result<Vec<Live>, String> {
        let mut g = self.scan.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, v)) = g.as_ref() {
            if *at > since {
                return Ok(v.clone());
            }
        }
        let started = Instant::now();
        let v = probe.sessions()?;
        *g = Some((started, v.clone()));
        Ok(v)
    }

    /// tmux okuması başarısız: sıradaki istek taze çözsün (`_term_output_resolve_cache.pop(name, None)`).
    pub fn forget(&self, name: &str) {
        self.lock().remove(name);
    }

    pub fn cached(&self, name: &str) -> Option<Target> {
        self.lock().get(name).map(|(t, _)| t.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    pub struct Fake {
        pub live: Mutex<Vec<Live>>,
        pub reg: Vec<String>,
        pub unbacked: Vec<u32>,
        pub gone: Vec<String>,
        pub scans: AtomicUsize,
        pub delay: Duration,
    }

    impl Probe for Fake {
        fn sessions(&self) -> Result<Vec<Live>, String> {
            self.scans.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.delay);
            Ok(self.live.lock().unwrap().clone())
        }
        fn registered(&self, name: &str) -> bool {
            self.reg.iter().any(|r| r == name)
        }
        fn tmux_backed(&self, pid: u32) -> bool {
            !self.unbacked.contains(&pid)
        }
        fn has_session(&self, name: &str) -> bool {
            !self.gone.iter().any(|g| g == name)
        }
    }

    fn l(name: &str, pid: u32) -> Live {
        Live {
            name: name.into(),
            pid,
            cli: "claude".into(),
        }
    }

    fn code(r: Result<Result<Target, Json>, String>) -> String {
        match r.unwrap() {
            Ok(t) => format!("ok:{}", t.name),
            Err(j) => j
                .get("code")
                .and_then(Json::as_str)
                .unwrap_or("?")
                .to_string(),
        }
    }

    #[test]
    fn exact_beats_base_and_base_needs_unregistered_unique() {
        let f = Fake {
            live: Mutex::new(vec![
                l("cops20261127", 1),
                l("cops", 2),
                l("hc58", 3),
                l("ab1", 4),
                l("ab2", 5),
            ]),
            reg: vec!["cops20261127".into()],
            ..Fake::default()
        };
        assert_eq!(code(term_resolve(&f, "cops", true)), "ok:cops");
        assert_eq!(code(term_resolve(&f, "hc", true)), "ok:hc58");
        assert_eq!(code(term_resolve(&f, "ab", true)), "ambiguous_name");
        assert_eq!(code(term_resolve(&f, "zz", true)), "not_running");
        f.live.lock().unwrap().retain(|s| s.name != "cops");
        assert_eq!(
            code(term_resolve(&f, "cops", true)),
            "not_running",
            "kayıtlı ad taban adayı olmaz"
        );
    }

    #[test]
    fn backed_then_session_checks_in_python_order() {
        let f = Fake {
            live: Mutex::new(vec![l("a", 1), l("b", 2)]),
            unbacked: vec![1],
            gone: vec!["a".into(), "b".into()],
            ..Fake::default()
        };
        assert_eq!(code(term_resolve(&f, "a", false)), "not_tmux_backed");
        assert_eq!(code(term_resolve(&f, "b", false)), "term_session_gone");
    }

    #[test]
    fn cache_serves_within_ttl_and_errors_are_not_cached() {
        let f = Fake {
            live: Mutex::new(vec![l("a", 1)]),
            ..Fake::default()
        };
        let r = Resolver::default();
        assert_eq!(code(r.resolve(&f, "a", true)), "ok:a");
        f.live.lock().unwrap().clear();
        assert_eq!(
            code(r.resolve(&f, "a", true)),
            "ok:a",
            "süre içinde tarama yok"
        );
        assert_eq!(f.scans.load(Ordering::SeqCst), 1);
        r.forget("a");
        assert_eq!(code(r.resolve(&f, "a", true)), "not_running");
        assert_eq!(r.cached("a"), None);
        assert_eq!(code(r.resolve(&f, "a", true)), "not_running");
        assert_eq!(f.scans.load(Ordering::SeqCst), 3, "hata önbelleğe girmez");
    }

    /// R-B2a-4: soğuk önbellekte eşzamanlı çözümler (farklı adlar dahil) taramayı paylaşır: patlamada en çok iki tarama
    /// (süren + o sürerken gelenlerin ortak taraması); çağrıdan ÖNCE başlamış tarama kullanılmaz (tazelik aynı).
    #[test]
    fn concurrent_cold_resolves_share_scans() {
        let f = Fake {
            live: Mutex::new(vec![l("a", 1), l("b", 2), l("c", 3), l("d", 4)]),
            delay: Duration::from_millis(200),
            ..Fake::default()
        };
        let r = Resolver::default();
        std::thread::scope(|sc| {
            for n in ["a", "b", "c", "d", "a", "b"] {
                let (f, r) = (&f, &r);
                sc.spawn(move || assert_eq!(code(r.resolve(f, n, true)), format!("ok:{n}")));
            }
        });
        let n = f.scans.load(Ordering::SeqCst);
        assert!(n <= 2, "{n} tarama");
        let r2 = Resolver::default();
        let f2 = Fake {
            live: Mutex::new(vec![l("a", 1)]),
            ..Fake::default()
        };
        r2.resolve(&f2, "a", true).unwrap().unwrap();
        r2.forget("a");
        r2.resolve(&f2, "a", true).unwrap().unwrap();
        assert_eq!(
            f2.scans.load(Ordering::SeqCst),
            2,
            "sıralı çağrı taze tarar"
        );
    }

    #[test]
    fn expired_entry_rescans() {
        let f = Fake {
            live: Mutex::new(vec![l("a", 1)]),
            ..Fake::default()
        };
        let r = Resolver::with_ttl(Duration::ZERO);
        assert_eq!(code(r.resolve(&f, "a", true)), "ok:a");
        f.live.lock().unwrap().clear();
        assert_eq!(code(r.resolve(&f, "a", true)), "not_running");
        assert_eq!(r.cached("a"), None, "hata eski kaydı da siler");
    }

    /// Çok kullanıcı (Python `authz.has_authorizer()`): yetki İSTEKTEKİ ada verilir, taban ad geri düşüşü `x`in sahibine
    /// kayıtsız `x7`yi açardı. Yalnız tam ad; belirsizlik de aday adı sızdırmadan `not_running`.
    #[test]
    fn exact_only_resolver_never_falls_back_to_base() {
        let f = Fake {
            live: Mutex::new(vec![l("x7", 1), l("ab1", 2), l("ab2", 3), l("y", 4)]),
            ..Fake::default()
        };
        let r = Resolver::default().exact_only();
        assert_eq!(code(r.resolve(&f, "x", true)), "not_running");
        assert_eq!(code(r.resolve(&f, "ab", true)), "not_running");
        assert_eq!(code(r.resolve(&f, "y", true)), "ok:y");
        assert_eq!(
            code(Resolver::default().resolve(&f, "x", true)),
            "ok:x7",
            "tek kullanıcıda Python gibi taban ad"
        );
    }

    #[test]
    fn production_ttl_is_pythons_30s() {
        assert_eq!(RESOLVE_TTL, Duration::from_secs(30));
    }
}
