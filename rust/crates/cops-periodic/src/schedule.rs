//! `periodic.parse_cron` / `cron_match` / `cron_due` / `is_due` (saf; Python `datetime` saf-yerel aritmetiğiyle aynı).
//!
//! Python'un SAYI/TÜR yorumunun (`float(...)`, `int(...)`, `str(...)`) Rust'ın bilmediği biçimleri [`Unsupported`] verir: çağıran
//! Python'a bırakır (Python o durumda çoğu kez istisna fırlatır). Yalnız ASCII cron metni işlenir.
use cops_state::json::{Json, Map};
use std::collections::BTreeSet;

/// Rust'ın kesin bilmediği girdi: Python'a bırak.
#[derive(Debug, PartialEq, Eq)]
pub struct Unsupported;

type R<T> = Result<T, Unsupported>;

/// Saf yerel ("naive") zaman: yerel duvar saati saniyesi (1970-01-01 00:00 yerel = 0), kesirli.
pub type Wall = f64;

type Fields = (
    BTreeSet<u32>,
    BTreeSet<u32>,
    BTreeSet<u32>,
    BTreeSet<u32>,
    BTreeSet<u32>,
);

fn field(spec: &str, lo: u64, hi: u64) -> Option<BTreeSet<u32>> {
    let mut out = BTreeSet::new();
    for part in spec.split(',') {
        let mut step: u64 = 1;
        let mut part = part;
        if let Some((p, st)) = part.split_once('/') {
            if st.is_empty() || !st.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            step = st.parse().unwrap_or(u64::MAX);
            if step < 1 {
                return None;
            }
            part = p;
        }
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let num = |s: &str| s.parse::<u64>().unwrap_or(u64::MAX);
        let (a, b) = if part == "*" {
            (lo, hi)
        } else if let Some((x, y)) = part.split_once('-').filter(|(x, y)| digits(x) && digits(y)) {
            (num(x), num(y))
        } else if digits(part) {
            let a = num(part);
            (a, if step > 1 { hi } else { a })
        } else {
            return None;
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            out.insert(v as u32);
            match v.checked_add(step) {
                Some(n) => v = n,
                None => break,
            }
        }
    }
    Some(out)
}

/// `periodic.parse_cron`; `Ok(None)` = Python'un `None`ı (geçersiz).
pub fn parse_cron(expr: &str) -> R<Option<Fields>> {
    if !expr.is_ascii() || expr.chars().any(|c| ('\u{1c}'..='\u{1f}').contains(&c)) {
        return Err(Unsupported);
    }
    let f: Vec<&str> = expr.split_whitespace().collect();
    if f.len() != 5 {
        return Ok(None);
    }
    let ranges = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];
    let mut sets = Vec::new();
    for (x, (lo, hi)) in f.iter().zip(ranges) {
        match field(x, lo, hi) {
            Some(s) if !s.is_empty() => sets.push(s),
            _ => return Ok(None),
        }
    }
    if sets[4].remove(&7) {
        sets[4].insert(0);
    }
    let mut it = sets.into_iter();
    Ok(Some((
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
    )))
}

/// Gün sayısından (1970-01-01'den) takvim günü (Howard Hinnant civil_from_days).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// (yıl, ay, gün, saat, dakika, haftagünü 0=pazar) — `Wall`dan.
fn parts(w: Wall) -> (i64, u32, u32, u32, u32, u32) {
    let s = w.floor() as i64;
    let days = s.div_euclid(86_400);
    let rem = s.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    (
        y,
        m,
        d,
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        ((days + 4).rem_euclid(7)) as u32,
    )
}

/// `cron_match(c, dt)`.
pub fn cron_match(c: &Fields, w: Wall) -> bool {
    let (mi, ho, dom, mon, dow) = c;
    let (_, m, d, h, min, wd) = parts(w);
    if !mi.contains(&min) || !ho.contains(&h) || !mon.contains(&m) {
        return false;
    }
    if dom.len() == 31 || dow.len() == 7 {
        dom.contains(&d) && dow.contains(&wd)
    } else {
        dom.contains(&d) || dow.contains(&wd)
    }
}

fn minute_floor(w: Wall) -> Wall {
    (w / 60.0).floor() * 60.0
}

/// `cron_due(expr, last_dt, now)`.
pub fn cron_due(expr: &str, last: Option<Wall>, now: Wall) -> R<bool> {
    let Some(c) = parse_cron(expr)? else {
        return Ok(false);
    };
    let mut t = minute_floor(now);
    let floor = match last {
        Some(l) => f64::max(t - 36.0 * 3600.0, minute_floor(l)),
        None => t - 600.0,
    };
    while t > floor {
        if cron_match(&c, t) {
            return Ok(true);
        }
        t -= 60.0;
    }
    Ok(false)
}

// ---- yerel saat <-> gerçek zaman ------------------------------------------------------------------------------

extern "C" {
    fn tzset();
}

/// `datetime.fromtimestamp(ts)` (yerel duvar saati).
pub fn wall_from_epoch(ts: f64) -> R<Wall> {
    if !ts.is_finite() || ts.abs() > 1e11 {
        return Err(Unsupported);
    }
    // SAFETY: sıfırlanmış `tm`, geçerli işaretçiler.
    unsafe {
        tzset();
        let secs = ts.floor();
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return Err(Unsupported);
        }
        Ok(secs + tm.tm_gmtoff as f64 + (ts - secs))
    }
}

/// Naive yerel -> gerçek epoch (`datetime.timestamp()`); DST boşluğu/belirsizliği `Unsupported`.
pub fn epoch_from_wall(w: Wall) -> R<f64> {
    let s = w.floor() as i64;
    let (y, m, d, h, mi, _) = parts(w);
    let sec = (s.rem_euclid(60)) as i32;
    // SAFETY: sıfırlanmış `tm`, geçerli işaretçiler.
    unsafe {
        tzset();
        let mk = |isdst: i32| -> Option<i64> {
            let mut tm: libc::tm = std::mem::zeroed();
            tm.tm_year = (y - 1900) as i32;
            tm.tm_mon = m as i32 - 1;
            tm.tm_mday = d as i32;
            tm.tm_hour = h as i32;
            tm.tm_min = mi as i32;
            tm.tm_sec = sec;
            tm.tm_isdst = isdst;
            let e = libc::mktime(&mut tm);
            (e != -1).then_some(e as i64)
        };
        let (a, b, c) = (mk(0), mk(1), mk(-1));
        if a != b || a != c {
            return Err(Unsupported); // DST belirsizliği ya da boşluğu: Python fold kuralı Rust'ta taklit edilmez
        }
        Ok(c.ok_or(Unsupported)? as f64 + (w - w.floor()))
    }
}

// ---- Python değer yorumu ---------------------------------------------------------------------------------------

pub(crate) fn truthy(v: Option<&Json>) -> bool {
    v.is_some_and(Json::truthy)
}

/// `float(x)` yalnız Int/Float/Bool ve düz ondalık metin; başkası `Unsupported`.
pub(crate) fn pyfloat(v: &Json) -> R<f64> {
    match v {
        Json::Int(i) => Ok(*i as f64),
        Json::Float(f) if f.is_finite() => Ok(*f),
        Json::Bool(b) => Ok(f64::from(u8::from(*b))),
        Json::Str(s) => {
            let t = s.trim();
            let plain = !t.is_empty()
                && t.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+'))
                && t.bytes().any(|b| b.is_ascii_digit());
            if plain {
                t.parse::<f64>().map_err(|_| Unsupported)
            } else {
                Err(Unsupported)
            }
        }
        _ => Err(Unsupported),
    }
}

/// `float(v or default)`.
fn float_or(v: Option<&Json>, default: f64) -> R<f64> {
    if truthy(v) {
        pyfloat(v.ok_or(Unsupported)?)
    } else {
        Ok(default)
    }
}

/// `periodic._OFF_WORDS`.
const OFF_WORDS: [&str; 10] = [
    "off", "0", "false", "no", "hayir", "hayır", "kapali", "kapalı", "none", "",
];
/// `periodic._ON_WORDS`.
const ON_WORDS: [&str; 7] = ["on", "1", "true", "yes", "evet", "acik", "açık"];

/// `periodic._switch(v)`: silen işlerin anahtarı `"on"` | `"off"` | `"dry"`; tanınmayan değer `""` (çağıran silmez).
pub(crate) fn switch(v: &Json) -> &'static str {
    let s = cops_state::pycompat::str_of(v);
    let s = cops_state::pycompat::lower(cops_state::pycompat::strip(&s));
    match s.as_str() {
        x if ON_WORDS.contains(&x) => "on",
        x if OFF_WORDS.contains(&x) => "off",
        "dry" => "dry",
        _ => "",
    }
}

/// `periodic._is_on(v)`: `str(v).strip().lower()` kapalı sözcüklerde değilse açık.
pub(crate) fn is_on(v: Option<&Json>) -> R<bool> {
    let s = match v {
        None | Some(Json::Null) => "None".to_string(),
        Some(Json::Bool(true)) => "True".into(),
        Some(Json::Bool(false)) => "False".into(),
        Some(Json::Int(i)) => i.to_string(),
        Some(Json::Str(s)) => s.clone(),
        _ => return Err(Unsupported),
    };
    Ok(!OFF_WORDS.contains(&cops_state::pycompat::strip(&s).to_lowercase().as_str()))
}

/// `is_due` girdileri dışında kalan disk bilgisi: `disk_used_pct` (`df` yüzdesi [`crate::api::disk_used_pct`], okunamazsa `None`).
pub struct Env {
    pub disk_used_pct: Option<f64>,
}

const RETRY_MAX: i64 = 3;

fn hot_hours(cfg: &Map, env: &Env) -> R<Option<f64>> {
    if !truthy(cfg.get("hot_pct")) || !truthy(cfg.get("hot_interval_hours")) {
        return Ok(None);
    }
    let pct = pyfloat(cfg.get("hot_pct").ok_or(Unsupported)?)?;
    let hours = pyfloat(cfg.get("hot_interval_hours").ok_or(Unsupported)?)?;
    Ok(env.disk_used_pct.filter(|u| *u >= pct).map(|_| hours))
}

/// `is_due(cfg, st, now)`; `now` gerçek epoch (sn).
pub fn is_due(cfg: &Map, st: &Map, now_epoch: f64, env: &Env) -> R<bool> {
    if !is_on(cfg.get("enabled"))? {
        return Ok(false);
    }
    let now = wall_from_epoch(now_epoch)?;
    let last_dt = if truthy(st.get("last_start")) {
        Some(wall_from_epoch(pyfloat(
            st.get("last_start").ok_or(Unsupported)?,
        )?)?)
    } else {
        None
    };
    let schedule = match cfg.get("schedule") {
        None | Some(Json::Null) => String::new(),
        Some(Json::Str(s)) => s.clone(),
        Some(v) if !v.truthy() => String::new(),
        _ => return Err(Unsupported),
    };
    if !cops_state::pycompat::strip(&schedule).is_empty() {
        return cron_due(&schedule, last_dt, now);
    }
    let mut hours = match float_or(cfg.get("interval_hours"), 24.0) {
        Ok(h) => h,
        Err(_) => return Err(Unsupported), // Python TypeError/ValueError'u 24.0'a çevirir; Rust yorumlamaz
    };
    if let Some(hot) = hot_hours(cfg, env)? {
        hours = f64::min(hours, hot);
    }
    if hours >= 24.0 {
        let start = match cfg.get("start") {
            None | Some(Json::Null) => "03:30".to_string(),
            Some(Json::Str(s)) if !s.is_empty() => s.clone(),
            Some(v) if !v.truthy() => "03:30".to_string(),
            _ => return Err(Unsupported),
        };
        let (hh, mm) = start.split_once(':').ok_or(Unsupported)?;
        let num = |s: &str| {
            (!s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u32>().ok())
                .flatten()
                .ok_or(Unsupported)
        };
        let (hh, mm) = (num(hh)?, num(mm)?);
        if hh > 23 || mm > 59 {
            return Err(Unsupported);
        }
        let (y, mo, d, ..) = parts(now);
        let today_start =
            days_from_civil(y, mo, d) as f64 * 86_400.0 + f64::from(hh * 3600 + mm * 60);
        if now < today_start {
            return Ok(false);
        }
        if last_dt.is_none_or(|l| l < today_start) {
            let covered = truthy(st.get("last_ok")) && {
                let end = float_or(st.get("last_end"), 0.0)?;
                end >= epoch_from_wall(today_start)?
            };
            return Ok(!covered);
        }
        let retry = float_or(cfg.get("retry_hours"), 0.0)?;
        let fails = match st.get("fail_streak") {
            None | Some(Json::Null) => 0,
            Some(Json::Int(i)) => *i,
            Some(Json::Bool(b)) => i64::from(*b),
            Some(_) => return Err(Unsupported),
        };
        let last_ok_false = matches!(st.get("last_ok"), Some(Json::Bool(false)));
        let last = last_dt.ok_or(Unsupported)?;
        return Ok(retry > 0.0
            && last_ok_false
            && fails > 0
            && fails <= RETRY_MAX
            && now - last >= retry * 3600.0);
    }
    Ok(last_dt.is_none_or(|l| now - l >= hours * 3600.0))
}
