//! `host_probe` deposundan (`host_probe.json`) en hızlı SAĞLIKLI adresi seçme: Python `host_probe.score_of` / `healthy` /
//! `choose_for` eşi. Saf: ağa ve diske gitmez; adres kuralı (`candidate_allowed`) çağırandan gelir.
use serde_json::Value;

pub const WINDOW: usize = 40;
pub const WARMUP: usize = 12;
pub const STALE_SECONDS: f64 = 900.0;
pub const FAIL_PENALTY_MS: f64 = 6000.0;
pub const MAX_FAIL_RATE: f64 = 0.3;
pub const SWITCH_RATIO: f64 = 0.7;
pub const SWITCH_MIN_GAIN_MS: f64 = 100.0;
pub const DWELL_SECONDS: f64 = 600.0;

struct Score {
    fail_rate: f64,
    score: Option<f64>,
    warm: bool,
}

/// Doğrusal ara değerli yüzdelik; `sorted` boş değil ve sıralı.
fn pct(sorted: &[f64], q: f64) -> f64 {
    let k = (sorted.len() - 1) as f64 * q;
    let lo = k as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (k - lo as f64)
}

fn score_of(rec: Option<&Value>) -> Score {
    let window = rec
        .and_then(|r| r.get("window"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let n = window.len();
    let mut oks: Vec<f64> = window.iter().filter_map(Value::as_f64).collect();
    oks.sort_by(f64::total_cmp);
    let fail_rate = if n == 0 {
        1.0
    } else {
        1.0 - oks.len() as f64 / n as f64
    };
    // Python `round`: yarımlar ÇİFTE.
    let score = (!oks.is_empty()).then(|| {
        let med = pct(&oks, 0.5).round_ties_even();
        let p90 = pct(&oks, 0.9).round_ties_even();
        (0.5 * med + 0.5 * p90 + fail_rate * FAIL_PENALTY_MS).round_ties_even()
    });
    Score {
        fail_rate,
        score,
        warm: n >= WARMUP,
    }
}

fn at(rec: &Value) -> f64 {
    rec.get("at").and_then(Value::as_f64).unwrap_or(0.0)
}

/// Isınmış, taze ve güvenilir bir adresin puanı.
fn healthy_score(rec: &Value, now: f64) -> Option<f64> {
    if now - at(rec) > STALE_SECONDS {
        return None;
    }
    let s = score_of(Some(rec));
    s.score.filter(|_| s.warm && s.fail_rate <= MAX_FAIL_RATE)
}

/// `store`: belgenin tamamı. `Some(url)` = `base_url` yerine bu adrese geçilmeli. `last_switch`: bu host'un son geçiş anı.
pub fn choose_for(
    store: &Value,
    name: &str,
    base_url: &str,
    now: f64,
    last_switch: Option<f64>,
    allowed: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let base = base_url.trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let urls = store.get("hosts")?.get(name)?.get("urls")?.as_object()?;
    let (best, best_score) = urls
        .iter()
        .filter(|(u, _)| u.as_str() != base && allowed(u))
        .filter_map(|(u, r)| Some((u, healthy_score(r, now)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    if last_switch.is_some_and(|t| now - t < DWELL_SECONDS) {
        return None;
    }
    if let Some(rec) = urls.get(base) {
        if now - at(rec) > STALE_SECONDS {
            return None; // base'in durumu bilinmiyor (yoklayıcı bayat)
        }
        let s = score_of(Some(rec));
        if !s.warm {
            return None; // base henüz ısınmadı
        }
        if let Some(b) = s.score.filter(|_| s.fail_rate <= MAX_FAIL_RATE) {
            if !(best_score <= b * SWITCH_RATIO && b - best_score >= SWITCH_MIN_GAIN_MS) {
                return None;
            }
        }
    }
    Some(best.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: f64 = 10000.0;
    const BASE: &str = "https://x.example";
    const LAN: &str = "http://10.20.4.31:8765";

    fn rec(med: u64, n_fail: usize) -> Value {
        let mut w: Vec<Value> = [med, med + 20, med.saturating_sub(20)]
            .iter()
            .cycle()
            .take(WARMUP + 3)
            .map(|x| json!(x))
            .collect();
        w.extend((0..n_fail).map(|_| Value::Null));
        json!({"window": w, "at": NOW})
    }

    fn pick(base: Value, lan: Value, last: Option<f64>) -> Option<String> {
        let store = json!({"hosts": {"h": {"urls": {BASE: base, LAN: lan}}}});
        choose_for(&store, "h", BASE, NOW, last, &|_| true)
    }

    #[test]
    fn switches_only_for_a_clear_win_and_respects_dwell() {
        assert_eq!(pick(rec(380, 0), rec(40, 0), None).as_deref(), Some(LAN));
        assert_eq!(pick(rec(60, 0), rec(40, 0), None), None);
        assert_eq!(pick(rec(400, 0), rec(300, 0), None), None);
        assert_eq!(pick(rec(380, 0), rec(40, 0), Some(NOW - 1.0)), None);
        assert_eq!(pick(rec(900, 0), rec(40, 10), None), None);
    }

    #[test]
    fn cold_or_stale_records_decide_nothing() {
        let cold = json!({"window": [5, 5, 5], "at": NOW});
        assert_eq!(pick(rec(900, 0), cold.clone(), None), None);
        assert_eq!(pick(cold, rec(40, 0), None), None);
        let mut old = rec(380, 0);
        old["at"] = json!(NOW - STALE_SECONDS - 1.0);
        assert_eq!(pick(old, rec(40, 0), None), None);
    }

    #[test]
    fn disallowed_candidate_is_never_chosen() {
        let store = json!({"hosts": {"h": {"urls": {BASE: rec(380, 0), LAN: rec(1, 0)}}}});
        assert_eq!(choose_for(&store, "h", BASE, NOW, None, &|_| false), None);
    }
}
