//! Evren yuva ölçekleyici (Python `evren_scale.py`). Saf: saat ve ağ DIŞARIDAN gelir (`now`, `QuotaFetch`).
//! Kota okunamazsa elle ayar aynen geçer; geri çekilme düzeyleri 503/429 ile artar, 10 dk sessizlikle sıfırlanır.
use std::sync::Mutex;

pub const TTL: f64 = 60.0;
pub const BACKOFF_SECS: f64 = 600.0;
pub const FAIR_SHARE: u64 = 2;
pub const DAILY_STOP: f64 = 300_000.0;
pub const DAILY_LOW: f64 = 1_500_000.0;
pub const MAX_DEFAULT: i64 = 8;
const NO_CAP: u64 = 1_000_000;

/// `GET /v1/quota` yanıtının koşucunun okuduğu alanları (yok = `None`; Python `.get` ile aynı).
#[derive(Debug, Clone, PartialEq)]
pub struct Quota {
    pub concurrency_limit: Option<f64>,
    pub concurrent_requests: Option<f64>,
    pub daily_remaining_tokens: Option<f64>,
    pub daily_limit_tokens: Option<f64>,
}

/// Ağ kancası (Python `fetch_quota`): anahtarı ve uç noktayı uygulayıcı bilir; hata/anahtar yok = `None`.
pub trait QuotaFetch: Sync {
    fn fetch(&self) -> Option<Quota>;
}

/// Panel özeti (anahtarsız).
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub quota: Option<Quota>,
    pub age_secs: Option<i64>,
    pub backoff_level: i64,
    pub capacity_errors: u64,
}

#[derive(Debug, Default)]
struct State {
    snap: Option<Quota>,
    at: f64,
    fail_at: f64,
    level: i64,
    last_err: f64,
    errors: u64,
}

#[derive(Debug, Default)]
pub struct EvrenScale {
    st: Mutex<State>,
}

/// `glm|gemma` (büyük/küçük harf duyarsız) model başına en çok 2; ötekiler sınırsız.
pub fn model_cap(model_slug: &str) -> u64 {
    let l = model_slug.to_lowercase();
    if l.contains("glm") || l.contains("gemma") {
        FAIR_SHARE
    } else {
        NO_CAP
    }
}

/// Python `CAPACITY_RE`: `model_capacity_exhausted | \b429\b | rate.?limit | too many requests` (büyük/küçük harf duyarsız).
pub fn capacity_match(text: &str) -> bool {
    let l = text.to_lowercase();
    if l.contains("model_capacity_exhausted") || l.contains("too many requests") {
        return true;
    }
    let cs: Vec<char> = l.chars().collect();
    let w = |c: char| c.is_alphanumeric() || c == '_';
    let n = cs.len();
    let mut i = 0;
    while i + 3 <= n {
        if cs[i..i + 3] == ['4', '2', '9']
            && (i == 0 || !w(cs[i - 1]))
            && (i + 3 == n || !w(cs[i + 3]))
        {
            return true;
        }
        i += 1;
    }
    // rate.?limit: "rate" + en çok 1 karakter ("." satır sonu hariç) + "limit"
    let s: Vec<char> = "rate".chars().collect();
    let t: Vec<char> = "limit".chars().collect();
    for i in 0..n {
        if cs[i..].starts_with(&s) {
            let j = i + 4;
            if cs[j..].starts_with(&t) {
                return true;
            }
            if j < n && cs[j] != '\n' && cs[j + 1..].starts_with(&t) {
                return true;
            }
        }
    }
    false
}

fn trunc_i(x: f64) -> i64 {
    x as i64
}

impl EvrenScale {
    pub fn new() -> Self {
        Self::default()
    }

    /// Önbellekli kota görüntüsü; okunamazsa SON bilinen (en çok 10 dk bayat) ya da `None`.
    pub fn snapshot(&self, now: f64, fetch: &dyn QuotaFetch) -> Option<Quota> {
        {
            let st = self.st.lock().unwrap();
            if st.snap.is_some() && now - st.at < TTL {
                return st.snap.clone();
            }
            if now - st.fail_at < 30.0 {
                return st.snap.clone();
            }
        }
        // Ağ çağrısı kilit DIŞINDA (Python ile aynı).
        let d = fetch.fetch();
        let mut st = self.st.lock().unwrap();
        match d {
            Some(q) => {
                st.snap = Some(q);
                st.at = now;
            }
            None => {
                st.fail_at = now;
                if st.snap.is_some() && now - st.at > 600.0 {
                    st.snap = None;
                }
            }
        }
        st.snap.clone()
    }

    pub fn note_capacity_error(&self, now: f64) {
        let mut st = self.st.lock().unwrap();
        if now - st.last_err > BACKOFF_SECS {
            st.level = 0;
        }
        st.level = (st.level + 1).min(3);
        st.last_err = now;
        st.errors += 1;
    }

    /// Koşu çıktısında 503/429 varsa geri çekilmeyi tetikler (yalnız son 20000 karaktere bakar).
    pub fn note_if_capacity(&self, text: &str, now: f64) -> bool {
        if text.is_empty() {
            return false;
        }
        let chars: Vec<char> = text.chars().collect();
        let tail: String = chars[chars.len().saturating_sub(20000)..].iter().collect();
        if capacity_match(&tail) {
            self.note_capacity_error(now);
            return true;
        }
        false
    }

    fn level(&self, now: f64) -> i64 {
        let st = self.st.lock().unwrap();
        if now - st.last_err > BACKOFF_SECS {
            0
        } else {
            st.level
        }
    }

    /// (evren yuva sayısı, neden). `running` = şu an çalışan kendi Evren koşularımız.
    pub fn compute_slots(
        &self,
        snap: Option<&Quota>,
        manual: i64,
        running: i64,
        cfg_max: i64,
        now: f64,
    ) -> (i64, String) {
        let lvl = self.level(now);
        let Some(snap) = snap else {
            let n = manual.max(1);
            let n = if lvl != 0 { (n >> lvl).max(1) } else { n };
            let why = if lvl != 0 {
                format!("kota okunamadı: elle ayar, geri çekilme {lvl}")
            } else {
                "kota okunamadı: elle ayar".to_string()
            };
            return (n, why);
        };
        let limit = match snap.concurrency_limit {
            Some(v) if v != 0.0 => trunc_i(v),
            _ => cfg_max,
        };
        let used = snap.concurrent_requests.map_or(0, trunc_i);
        let others = (used - running).max(0);
        let mut n = cfg_max.min(limit - others).max(0);
        let mut why = vec![format!("hesap {limit}, başkaları {others}")];
        if let Some(rem) = snap.daily_remaining_tokens {
            if rem < DAILY_STOP {
                return (
                    0,
                    format!(
                        "günlük kalan {} token (< {}): yeni koşu yok",
                        trunc_i(rem),
                        DAILY_STOP as i64
                    ),
                );
            }
            if rem < DAILY_LOW {
                n = n.min(1);
                why.push(format!("günlük kalan {}: tek yuva", trunc_i(rem)));
            }
        }
        if lvl != 0 {
            n = if n > 0 { (n >> lvl).max(1) } else { 0 };
            why.push(format!("geri çekilme {lvl}"));
        }
        (n, why.join(", "))
    }

    pub fn view(&self, now: f64) -> View {
        let st = self.st.lock().unwrap();
        View {
            quota: st.snap.clone(),
            age_secs: st.snap.as_ref().map(|_| trunc_i(now - st.at)),
            backoff_level: if now - st.last_err <= BACKOFF_SECS {
                st.level
            } else {
                0
            },
            capacity_errors: st.errors,
        }
    }

    pub fn reset(&self) {
        *self.st.lock().unwrap() = State::default();
    }
}
