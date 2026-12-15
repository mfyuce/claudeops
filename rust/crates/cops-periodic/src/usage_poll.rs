//! C7 kalanı: Python `usage_poll.py` (değnekçi tick'inde kullanım okuması; `usage_mode` `tek` | `tick`). Sahip kararı (13 Kas, TBD#203):
//! `tek`: otomatik okuma YOK; `tick`: oturumsuz yolu olanlar her tick, açık oturuma `/usage` yazdıranlar en çok [`SESSION_MIN_GAP`] aralıkla.
//! Okuma arka planda koşar ([`Spawn`] portu, Python thread'inin yerine); sonuç [`UsagePoll::last`] ile panele gider.
//!
//! Dış dünya: `spawn` (iş parçacığı), `collect` (gerçek sağlayıcı okuması, çağıranın) ve saat ([`UsagePoll::with_clock`]). Anahtar/etkinleştirme
//! YOK: bağlama copsd'nin işi; bu modül canlı hiçbir yere dokunmaz. Python modül düzeyinde TEK durum tutar; burada durum [`UsagePoll`] örneğindedir.
//!
//! Python'dan bilinçli farklar: (1) `Spawn::spawn` başarısız olursa (Python `Thread.start` `RuntimeError` verir ve `busy` sonsuza dek `True`
//! kalır) burada `busy` temizlenir, `tick` `false` döner, `per_at` damgası kalır. (2) `collect` panik'i Python'daki yakalanan `Exception` gibi
//! yutulur. (3) `providers` anahtarı doğru değerli ama nesne olmayan bir değerse (örn. `[["a", 1]]`; Python `dict.update` çift listesini kabul eder)
//! burada hata sayılıp yutulur; gerçek okuyucular hep sözlük döner. (4) `per_at` yazım sırası: Python küme (hash) sırası, Rust ada göre sıralı
//! (içerik aynı). (5) `now` ve `at` hep `f64` (Python `int` verilirse `at` `int` kalır; gerçek çağıran `time.time()` verir).
use cops_state::json::{Json, Map};
use cops_state::pycompat;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const MODES: [&str; 2] = ["tek", "tick"];
pub const DEFAULT_MODE: &str = "tek";
/// Oturum isteyen sağlayıcının iki okuması arasındaki en kısa süre (sn).
pub const SESSION_MIN_GAP: f64 = 1800.0;

/// Arka plan işi (Python `threading.Thread(target=fn, daemon=True).start()`).
pub trait Spawn: Send + Sync {
    /// `Err` = iş parçacığı açılamadı (iş çalışmadı).
    fn spawn(&self, job: Box<dyn FnOnce() + Send + 'static>) -> Result<(), String>;
}

/// Gerçek bağ: adlandırılmış iş parçacığı.
pub struct ThreadSpawn {
    pub name: &'static str,
}

impl Spawn for ThreadSpawn {
    fn spawn(&self, job: Box<dyn FnOnce() + Send + 'static>) -> Result<(), String> {
        std::thread::Builder::new()
            .name(self.name.to_string())
            .spawn(job)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// `collect(only=names)`: `Ok(sonuç)` (Python sözlüğü ya da `None`), `Err` = istisna.
pub type Collect = dyn Fn(&BTreeSet<String>) -> Result<Json, String> + Send + Sync;

/// Python `normalize_mode(value)`: `str(value or "").strip().lower()` `tek`/`tick` ise o, değilse `tek`.
pub fn normalize_mode(value: &Json) -> &'static str {
    match value {
        Json::Str(s) => normalize_mode_str(s),
        // `str(5)`, `str(True)`, `str([..])` hiçbir zaman `tek`/`tick` olamaz.
        _ => DEFAULT_MODE,
    }
}

pub fn normalize_mode_str(s: &str) -> &'static str {
    let v = pycompat::lower(pycompat::strip(s));
    MODES
        .iter()
        .copied()
        .find(|m| *m == v)
        .unwrap_or(DEFAULT_MODE)
}

/// Python `due(kinds, now, per_at)`: `kinds` ad -> oturum ister mi. Oturumsuz olanlar hep; oturum isteyenler son okumadan
/// [`SESSION_MIN_GAP`] sonra (ya da hiç okunmadıysa).
pub fn due(kinds: &[(String, bool)], now: f64, per_at: &BTreeMap<String, f64>) -> BTreeSet<String> {
    kinds
        .iter()
        .filter(|(n, needs)| !*needs || per_at.get(n).is_none_or(|at| now - *at >= SESSION_MIN_GAP))
        .map(|(n, _)| n.clone())
        .collect()
}

#[derive(Default)]
struct State {
    at: f64,
    providers: Map,
    per_at: BTreeMap<String, f64>,
    busy: bool,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct UsagePoll {
    state: Arc<Mutex<State>>,
    spawn: Arc<dyn Spawn>,
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
}

impl UsagePoll {
    pub fn new(spawn: Arc<dyn Spawn>) -> UsagePoll {
        UsagePoll::with_clock(spawn, Box::new(cops_state::now))
    }

    pub fn with_clock(
        spawn: Arc<dyn Spawn>,
        clock: Box<dyn Fn() -> f64 + Send + Sync>,
    ) -> UsagePoll {
        UsagePoll {
            state: Arc::new(Mutex::new(State::default())),
            spawn,
            clock,
        }
    }

    /// Python `tick(mode, collect, kinds, now)`: `true` = bir okuma başlatıldı. `tek` modunda hiçbir şey yapmaz.
    pub fn tick(
        &self,
        mode: &Json,
        collect: Arc<Collect>,
        kinds: &[(String, bool)],
        now: Option<f64>,
    ) -> bool {
        if normalize_mode(mode) != "tick" {
            return false;
        }
        let t = now.unwrap_or_else(|| (self.clock)());
        let names = {
            let mut st = lock(&self.state);
            if st.busy {
                return false;
            }
            let names = due(kinds, t, &st.per_at);
            if names.is_empty() {
                return false;
            }
            st.busy = true;
            for n in &names {
                st.per_at.insert(n.clone(), t);
            }
            names
        };
        let state = Arc::clone(&self.state);
        let run = move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| collect(&names)));
            // Python `except Exception: pass` (sonraki aralığa; tick'i/paneli düşürme)
            if let Ok(Ok(res)) = outcome {
                if let Some(provs) = providers_of(&res) {
                    let mut st = lock(&state);
                    for (k, v) in provs {
                        st.providers.insert(k, v);
                    }
                    st.at = t;
                }
            }
            lock(&state).busy = false;
        };
        if self.spawn.spawn(Box::new(run)).is_err() {
            lock(&self.state).busy = false;
            return false;
        }
        true
    }

    /// Python `last()`.
    pub fn last(&self) -> Json {
        let st = lock(&self.state);
        let mut m = Map::new();
        m.insert("ok".into(), Json::Bool(true));
        m.insert("cached".into(), Json::Bool(true));
        m.insert("at".into(), Json::Float(st.at));
        m.insert("providers".into(), Json::Object(st.providers.clone()));
        let per: Map = st
            .per_at
            .iter()
            .map(|(k, v)| (k.clone(), Json::Float(*v)))
            .collect();
        m.insert("per_at".into(), Json::Object(per));
        Json::Object(m)
    }

    /// Python `reset()`.
    pub fn reset(&self) {
        *lock(&self.state) = State::default();
    }

    /// Bir okuma sürüyor mu (`_STATE["busy"]`).
    pub fn busy(&self) -> bool {
        lock(&self.state).busy
    }
}

/// `(res or {}).get("providers") or {}`: nesne değilse ya da `providers` nesne değilse `None` (Python'da istisna, yutulur).
fn providers_of(res: &Json) -> Option<Map> {
    if !res.truthy() {
        return Some(Map::new());
    }
    let Json::Object(m) = res else { return None };
    match m.get("providers") {
        None => Some(Map::new()),
        Some(p) if !p.truthy() => Some(Map::new()),
        Some(Json::Object(p)) => Some(p.clone()),
        Some(_) => None,
    }
}
