//! Kota bekçisi, C8a: `py/claudeops/steward_quota.py`nin birebir karşılığı.
//!
//! Claude planının haftalık kullanımı (`claude -p /usage` metni ya da `usage_state.json` girdileri) okunur ve karara
//! çevrilir: `ok`, `drain` (yeni iş yok), `shutdown` (devirle kapat) ya da `stop` (HARD). Modlar `off`/`manual`/`auto`;
//! `auto`da günlük tavan = son limit x geçen gün / 7 ve gün sınırları sıfırlanma anından DUVAR SAATİYLE sayılır.
//! SAF: saat `now` ile gelir. Saat dilimi verisini (tzdata) okumak G/Ç olduğundan dilim `Zone` ile çağırandan gelir:
//! `Tz::local()` Python'daki `tz=None` (sürecin yerel dilimi), `ZoneOf` Python'daki `ZoneInfo(ad)`. Python `datetime`
//! davranışı (mikro saniyeye yarımda çift yuvarlama, `fold=0`, yıl aralığı, CPython katlanma yoklaması) izlenir;
//! Python'un istisna attığı yerde `BadValue` döner.

use crate::cards::BadValue;
use crate::prompts::items_of;
use crate::pyc;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, Offset, TimeDelta, TimeZone, Timelike, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::LazyLock;

type Doc = Map<String, Value>;

/// py: steward_quota.MODES
pub const MODES: [&str; 3] = ["off", "manual", "auto"];
/// py: steward_quota.DAYS
pub const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
/// Son limitin varsayılanı (kullanılan %).
///
/// py: steward_quota.DEFAULT_FINAL
pub const DEFAULT_FINAL: f64 = 95.0;
/// py: steward_quota.DEFAULT_POLL_MINUTES
pub const DEFAULT_POLL_MINUTES: i64 = 10;
/// Bekçiyi açarken son eşik bunun üstündeyse sahip onayı gerekir.
///
/// py: steward_quota.ENABLE_CONFIRM_ABOVE
pub const ENABLE_CONFIRM_ABOVE: f64 = 95.0;
/// Geri açma için art arda gereken `ok` kararı.
///
/// py: steward_quota.REOPEN_MIN_OK_POLLS
pub const REOPEN_MIN_OK_POLLS: i64 = 2;
/// Kapatmadan en az bu kadar saniye sonra geri açılır.
///
/// py: steward_quota.REOPEN_MIN_SECONDS
pub const REOPEN_MIN_SECONDS: i64 = 1800;
/// Boşta kapasite alarmı yalnız haftalık kullanım bunun altındayken.
///
/// py: steward_quota.IDLE_ALARM_WEEK_PCT
pub const IDLE_ALARM_WEEK_PCT: f64 = 50.0;
/// py: steward_quota.IDLE_ALARM_EVERY_SECONDS
pub const IDLE_ALARM_EVERY_SECONDS: i64 = 6 * 3600;
/// py: steward_quota._WEEK_RE
pub const WEEK_RE: &str = r"Current week \(all models\):\s*(\d+(?:\.\d+)?)%\s*used(?:\s*·(?:[^(\n]*[\s·])?(?i:resets)\s+([^(\n]+?)\s*\(([^)]+)\))?";
/// py: steward_quota._FABLE_RE
pub const FABLE_RE: &str = r"Current week \(Fable\):\s*(\d+(?:\.\d+)?)%\s*used";
/// py: steward_quota._SESSION_RE
pub const SESSION_RE: &str = r"Current session:\s*(\d+(?:\.\d+)?)%\s*used";
/// `_parse_reset`in satır içi deseni (`re.match`, `re.I`).
pub const RESET_TEXT_RE: &str = r"([A-Za-z]{3})[a-z]*\s+(\d{1,2}),\s*(\d{1,2})(?::(\d{2}))?\s*([ap]m)";
/// `usage_from_entries`in `detail` başından attığı önek (satır içi desen, `re.I`).
pub const RESETS_PREFIX_RE: &str = r"^\s*resets\s+";
/// `_parse_reset`in ay kısaltmaları.
pub const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// CPython `max_fold_seconds`: naif yerel saat çevirisinin yokladığı aralık.
const FOLD_PROBE: i64 = 24 * 3600;

fn compile(pattern: &str) -> Option<Regex> {
    Regex::new(&pyc::py_pattern(pattern)).ok()
}

// `\d` iki tarafta da Unicode ondalık rakam; `\s` `pyc::py_pattern` ile Python tanımına çevrilir. `re.I` desenlerinde
// Python `[a-z]` `İ`/`ı`yi de kabul eder: girdi `pyc::ci_input`tan geçer (Kelvin K ve uzun s Rust `(?i)`de de denk).
static WEEK: LazyLock<Option<Regex>> = LazyLock::new(|| compile(WEEK_RE));
static FABLE: LazyLock<Option<Regex>> = LazyLock::new(|| compile(FABLE_RE));
static SESSION: LazyLock<Option<Regex>> = LazyLock::new(|| compile(SESSION_RE));
static RESET_TEXT: LazyLock<Option<Regex>> = LazyLock::new(|| compile(&format!("(?i)^(?:{RESET_TEXT_RE})")));
static RESETS_PREFIX: LazyLock<Option<Regex>> = LazyLock::new(|| compile(&format!("(?i){RESETS_PREFIX_RE}")));

/// Okunan kullanım (yüzdeler, haftalık sıfırlanma epoch'u).
///
/// py: steward_quota.Usage
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub week_pct: Option<f64>,
    pub fable_pct: Option<f64>,
    pub session_pct: Option<f64>,
    pub reset_ts: Option<f64>,
}

/// Kota kararı: `action` `ok` | `drain` | `shutdown` | `stop`; `cap` bugünün tavanı (kullanılan %).
///
/// py: steward_quota.Decision
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub action: String,
    pub cap: Option<f64>,
    pub reason: String,
}

impl Default for Decision {
    fn default() -> Self {
        Decision { action: "ok".into(), cap: None, reason: String::new() }
    }
}

impl Decision {
    fn new(action: &str, cap: Option<f64>, reason: String) -> Self {
        Decision { action: action.into(), cap, reason }
    }
}

// ── saat dilimi ve Python `datetime` uyumu ────────────────────────────────────────────────────────────────────────────

/// Saat dilimi: verilen UTC anındaki ofset (saniye, doğuya artı). tzdata okumak G/Ç'dir; dilimi çağıran verir.
pub trait Zone {
    fn utcoffset(&self, ts: i64) -> i64;
}

impl<Z: Zone + ?Sized> Zone for &Z {
    fn utcoffset(&self, ts: i64) -> i64 {
        (**self).utcoffset(ts)
    }
}

/// Sürecin yerel dilimi (chrono `Local`; `TZ` ortam değişkenine uyar).
pub struct LocalZone;

impl Zone for LocalZone {
    fn utcoffset(&self, ts: i64) -> i64 {
        Utc.timestamp_opt(ts, 0)
            .single()
            .map_or(0, |at| i64::from(Local.offset_from_utc_datetime(&at.naive_utc()).fix().local_minus_utc()))
    }
}

/// Python'daki `tz` parametresi. `naive` = `tz=None` (naif yerel saat: CPython `local()` yerel yılı denetler,
/// `timestamp()` mikro saniyeyi ayrıca ekler); değilse `ZoneInfo` (duvar saati `fold=0`).
#[derive(Clone, Copy)]
pub struct Tz<'a> {
    pub zone: &'a dyn Zone,
    pub naive: bool,
}

impl Tz<'static> {
    /// `tz=None`: sürecin yerel dilimi.
    pub fn local() -> Self {
        Tz { zone: &LocalZone, naive: true }
    }
}

/// `ZoneInfo(ad)`: dilim adı -> dilim; yüklenemezse `None` (Python'da her istisna `None` sayılır).
pub type ZoneOf<'a> = &'a dyn Fn(&str) -> Option<Box<dyn Zone>>;

fn out_of_range(what: impl std::fmt::Display) -> BadValue {
    BadValue(format!("out of range: {what}"))
}

fn plus(a: i64, b: i64) -> Result<i64, BadValue> {
    a.checked_add(b).ok_or_else(|| out_of_range(a))
}

/// Epoch saniyesinin (UTC sayılarak) takvim karşılığı; yıl 1..=9999 dışı Python'da `ValueError`/`OverflowError`.
fn calendar(secs: i64) -> Result<NaiveDateTime, BadValue> {
    let w = Utc.timestamp_opt(secs, 0).single().ok_or_else(|| out_of_range(secs))?.naive_utc();
    if (1..=9999).contains(&w.year()) {
        Ok(w)
    } else {
        Err(BadValue(format!("year {} is out of range", w.year())))
    }
}

/// `_PyTime_ObjectToTimeval(t, ROUND_HALF_EVEN)`: (saniye, mikro saniye); NaN, sonsuz ve time_t dışı hata.
fn split_ts(t: f64) -> Result<(i64, i64), BadValue> {
    if !t.is_finite() {
        return Err(out_of_range(t));
    }
    let mut int = t.trunc();
    let mut frac = ((t - int) * 1e6).round_ties_even();
    if frac >= 1e6 {
        frac -= 1e6;
        int += 1.0;
    } else if frac < 0.0 {
        frac += 1e6;
        int -= 1.0;
    }
    let bound = -(i64::MIN as f64); // 2**63
    if !(-bound..bound).contains(&int) {
        return Err(out_of_range(t));
    }
    Ok((int as i64, frac as i64))
}

/// `datetime.fromtimestamp(t, tz)`: duvar saati (mikro saniye dahil). Naif kipte CPython bir gün önceki anı (ofset
/// düştüyse geçiş anını da) yerel saate çevirip katlanmayı yoklar; o anların yerel yılı da 1..=9999 olmalı.
fn from_timestamp(t: f64, tz: Tz<'_>) -> Result<NaiveDateTime, BadValue> {
    let (secs, us) = split_ts(t)?;
    let wall = plus(secs, tz.zone.utcoffset(secs))?;
    if tz.naive {
        calendar(wall)?;
        let before = plus(secs, -FOLD_PROBE)?;
        let probe = plus(before, tz.zone.utcoffset(before))?;
        calendar(probe)?;
        let transition = wall - probe - FOLD_PROBE;
        if transition < 0 {
            let at = plus(secs, transition)?;
            calendar(plus(at, tz.zone.utcoffset(at))?)?;
        }
    } else {
        calendar(secs)?; // gmtime + datetime(...): önce UTC yılı, sonra `fromutc`
    }
    calendar(wall)?.checked_add_signed(TimeDelta::microseconds(us)).ok_or_else(|| out_of_range(t))
}

/// `wall + timedelta(days=n)` (duvar saati aritmetiği); yıl 1..=9999 dışı `OverflowError`.
fn shift_days(w: NaiveDateTime, n: i64) -> Result<NaiveDateTime, BadValue> {
    let moved = TimeDelta::try_days(n).and_then(|d| w.checked_add_signed(d)).ok_or_else(|| out_of_range(w))?;
    if (1..=9999).contains(&moved.year()) {
        Ok(moved)
    } else {
        Err(BadValue("date value out of range".into()))
    }
}

/// CPython `local_to_seconds(..., fold=0)`: UTC gibi sayılmış duvar saniyesi `t` için UTC anı. Tekrar eden duvar
/// saatinde ilk an, atlanan duvar saatinde geçişten önceki ofset (`ZoneInfo` `fold=0` ile aynı sonuç). Naif kipte
/// `local()` yerel yılı 1..=9999 dışına düşen anda hata verir.
fn local_to_seconds(t: i64, tz: Tz<'_>) -> Result<i64, BadValue> {
    let local = |u: i64| -> Result<i64, BadValue> {
        let w = plus(u, tz.zone.utcoffset(u))?;
        if tz.naive {
            calendar(w)?;
        }
        Ok(w)
    };
    let a = local(t)? - t;
    let u1 = t - a;
    let t1 = local(u1)?;
    let b = if t1 == t {
        let u2 = u1 - FOLD_PROBE;
        let b = local(u2)? - u2;
        if a == b {
            return Ok(u1);
        }
        b
    } else {
        t1 - u1
    };
    let u2 = t - b;
    if local(u2)? == t {
        return Ok(u2);
    }
    if t1 == t {
        return Ok(u1);
    }
    Ok(u1.max(u2))
}

/// `(secs * 10**6 + us) / 10**6` (Python tam sayı bölmesi, tam yuvarlanır): ondalık yazılıp ayrıştırılır.
fn exact_seconds(secs: i64, us: i64) -> f64 {
    if us == 0 {
        return secs as f64;
    }
    let n = i128::from(secs) * 1_000_000 + i128::from(us);
    let a = n.unsigned_abs();
    let text = format!("{}{}.{:06}", if n < 0 { "-" } else { "" }, a / 1_000_000, a % 1_000_000);
    text.parse().unwrap_or(secs as f64)
}

/// `wall.timestamp()` (`fold=0`). Aware: `(self - EPOCH).total_seconds()`; naif: `saniye + mikro / 1e6` (CPython).
fn timestamp(w: NaiveDateTime, tz: Tz<'_>) -> Result<f64, BadValue> {
    let secs = local_to_seconds(w.and_utc().timestamp(), tz)?;
    let us = i64::from(w.nanosecond() / 1000);
    Ok(if tz.naive { secs as f64 + us as f64 / 1e6 } else { exact_seconds(secs, us) })
}

fn weekday(w: NaiveDateTime) -> usize {
    w.weekday().num_days_from_monday() as usize
}

// ── ayrıştırma ────────────────────────────────────────────────────────────────────────────────────────────────────────

fn percent(s: &str) -> Result<f64, BadValue> {
    pyc::to_float(&Value::from(s)).ok_or_else(|| BadValue(s.to_string()))
}

fn first_percent(re: &Option<Regex>, text: &str) -> Result<Option<f64>, BadValue> {
    re.as_ref().and_then(|r| r.captures(text)).and_then(|c| c.get(1)).map(|g| percent(g.as_str())).transpose()
}

/// `'Oct 26, 5:59pm'` + dilim adı -> epoch. Yıl metinde yok: bugünün yılı (dilimde), `now`dan bir günden fazla
/// geçmişte kalırsa ertesi yıl. Dilim yüklenemezse, desen/ay tutmazsa ya da tarih geçersizse `None`; `now`un
/// takvime çevrilememesi Python'da da istisnadır (`BadValue`).
///
/// py: steward_quota._parse_reset
pub fn parse_reset(text: &str, tz_name: &str, now: f64, zone_of: ZoneOf<'_>) -> Result<Option<f64>, BadValue> {
    let Some(zone) = zone_of(pyc::strip(tz_name)) else {
        return Ok(None);
    };
    let tz = Tz { zone: &*zone, naive: false };
    let folded = pyc::ci_input(pyc::strip(text));
    let Some(m) = RESET_TEXT.as_ref().and_then(|r| r.captures(&folded)) else {
        return Ok(None);
    };
    let group = |i: usize| m.get(i).map_or("", |g| g.as_str());
    let int = |s: &str| pyc::to_int(&Value::from(s)).ok_or_else(|| BadValue(s.to_string()));
    let name = group(1).to_lowercase();
    let Some(mon) = MONTHS.iter().position(|x| *x == name) else {
        return Ok(None); // "Foo 26, 5pm": bilinmeyen ay adı istisna değil None
    };
    let hour = int(group(3))? % 12 + if group(5).to_lowercase() == "pm" { 12 } else { 0 };
    let year = from_timestamp(now, tz)?.year();
    let (day, minute) = (int(group(2))?, if group(4).is_empty() { 0 } else { int(group(4))? });
    // `datetime(...)`/`replace(year=...)`: geçersiz gün/saat ya da 29 Şubat'ın ertesi yıl karşılığı yok -> None
    let at = |y: i32| -> Option<f64> {
        if !(1..=9999).contains(&y) {
            return None;
        }
        let date = NaiveDate::from_ymd_opt(y, u32::try_from(mon + 1).ok()?, u32::try_from(day).ok()?)?;
        let wall = date.and_hms_opt(u32::try_from(hour).ok()?, u32::try_from(minute).ok()?, 0)?;
        timestamp(wall, tz).ok()
    };
    let Some(ts) = at(year) else {
        return Ok(None);
    };
    if ts < now - 86_400.0 {
        return Ok(at(year + 1));
    }
    Ok(Some(ts))
}

/// `claude -p /usage` çıktısı -> `Usage`; haftalık satır yoksa `None` (biçim değişti / abonelik dışı). Python'daki
/// `text or ""` için çağıran `None` metni boş verir.
///
/// py: steward_quota.parse_usage
pub fn parse_usage(text: &str, now: f64, zone_of: ZoneOf<'_>) -> Result<Option<Usage>, BadValue> {
    let Some(m) = WEEK.as_ref().and_then(|r| r.captures(text)) else {
        return Ok(None);
    };
    let group = |i: usize| m.get(i).map(|g| g.as_str()).filter(|s| !s.is_empty());
    let mut u = Usage { week_pct: Some(percent(group(1).unwrap_or(""))?), ..Usage::default() };
    if let (Some(when), Some(zone)) = (group(2), group(3)) {
        u.reset_ts = parse_reset(when, zone, now, zone_of)?;
    }
    u.fable_pct = first_percent(&FABLE, text)?;
    u.session_pct = first_percent(&SESSION, text)?;
    Ok(Some(u))
}

/// `usage_state.json` claude girdileri (`[{label, percent, detail: 'Resets Nov 16, 6pm (Europe/Istanbul)'}]`) ->
/// `Usage`: girdiler `/usage` metnine çevrilip AYNI ayrıştırıcıdan geçer. Sözlük olmayan öğe atlanır; yinelenemeyen
/// dolu değer (sayı, `true`) Python'da `TypeError` (`BadValue`).
///
/// py: steward_quota.usage_from_entries
pub fn usage_from_entries(entries: &Value, now: f64, zone_of: ZoneOf<'_>) -> Result<Option<Usage>, BadValue> {
    let mut lines = Vec::new();
    for e in items_of(Some(entries))? {
        let Value::Object(e) = e else {
            continue;
        };
        let detail = e.get("detail").filter(|v| pyc::truthy(v)).map_or_else(String::new, pyc::str_of);
        let rest = match RESETS_PREFIX.as_ref().and_then(|r| r.find(&detail)) {
            Some(m) => detail.get(m.end()..).unwrap_or(""), // `^`: yalnız baştan
            None => detail.as_str(),
        };
        let rs = pyc::strip(rest);
        let field = |k: &str| e.get(k).map_or_else(|| "None".to_string(), pyc::str_of);
        let tail = if rs.is_empty() { String::new() } else { format!(" · resets {rs}") };
        lines.push(format!("{}: {}% used{tail}", field("label"), field("percent")));
    }
    parse_usage(&lines.join("\n"), now, zone_of)
}

// ── kademeler ve karar ────────────────────────────────────────────────────────────────────────────────────────────────

/// `float(str(cfg.get(key, "")).strip())`; çevrilemeyen ya da sonlu olmayan (`nan`/`inf`) değer `default`.
///
/// py: steward_quota._num
pub fn num(cfg: &Doc, key: &str, default: Option<f64>) -> Option<f64> {
    let text = cfg.get(key).map_or_else(String::new, pyc::str_of);
    match pyc::to_float(&Value::String(text)) {
        Some(v) if v.is_finite() => Some(v),
        _ => default,
    }
}

/// Python `max(a, b)`: eşitlikte ilk.
fn py_max(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

/// (manual, shutdown, final) kademeleri. `budget_pct` (X > 0) doluysa TEK ayar: X-2, X-1, X (alt sınır 0); yoksa
/// `final_limit` (varsayılan 95, 0 da 95), `shutdown_limit` (varsayılan final-1), `manual_limit` (verilmemişse `None`).
///
/// py: steward_quota.limits
pub fn limits(cfg: &Doc) -> (Option<f64>, f64, f64) {
    if let Some(b) = num(cfg, "budget_pct", None).filter(|b| *b > 0.0) {
        return (Some(py_max(b - 2.0, 0.0)), py_max(b - 1.0, 0.0), b);
    }
    let fin = num(cfg, "final_limit", Some(DEFAULT_FINAL)).filter(|f| *f != 0.0).unwrap_or(DEFAULT_FINAL);
    let sd = num(cfg, "shutdown_limit", None);
    (num(cfg, "manual_limit", None), sd.unwrap_or(fin - 1.0), fin)
}

/// `str(cfg.get("mode") or "off")`
fn mode_of(cfg: &Doc) -> String {
    cfg.get("mode").filter(|v| pyc::truthy(v)).map_or_else(|| "off".to_string(), pyc::str_of)
}

/// Bekçiyi AÇMAK (kapalıdan `manual`/`auto`ya) son eşik %95'in üstündeyse onay ister; öteki geçişler istemez.
///
/// py: steward_quota.enable_needs_confirm
pub fn enable_needs_confirm(cfg: &Doc, new_mode: &str) -> bool {
    if !matches!(new_mode, "manual" | "auto") || matches!(mode_of(cfg).as_str(), "manual" | "auto") {
        return false;
    }
    limits(cfg).2 > ENABLE_CONFIRM_ABOVE
}

fn reset_of(usage: &Usage) -> Option<f64> {
    usage.reset_ts.filter(|r| *r != 0.0) // `usage.reset_ts` doğruluk değeri (NaN doğru)
}

/// (hafta başı duvar saati, 0..=6 gün indeksi). Hafta başı = sıfırlanma - 7 takvim günü, gün sınırları +k takvim günü
/// (duvar saatiyle; yaz saati haftasında sabit 86400 sn sınırı kaydırırdı). Sıfırlanma yoksa epoch 0 alınır.
///
/// py: steward_quota._week_day_index
pub fn week_day_index(usage: &Usage, now: f64, tz: Tz<'_>) -> Result<(NaiveDateTime, usize), BadValue> {
    let start = shift_days(from_timestamp(reset_of(usage).unwrap_or(0.0), tz)?, -7)?;
    let mut idx = 0;
    for k in 1..7 {
        if now >= timestamp(shift_days(start, k)?, tz)? {
            idx = k as usize;
        }
    }
    Ok((start, idx))
}

/// Bugünün gün adı: sıfırlanmadan sonraki ilk 24 saatlik dilim sıfırlanma gününün ERTESİ günüdür; sıfırlanma
/// bilinmiyorsa takvim günü.
///
/// py: steward_quota.day_label
pub fn day_label(usage: &Usage, now: f64, tz: Tz<'_>) -> Result<&'static str, BadValue> {
    let idx = if reset_of(usage).is_some() {
        let (start, idx) = week_day_index(usage, now, tz)?;
        (weekday(start) + 1 + idx) % 7
    } else {
        weekday(from_timestamp(now, tz)?)
    };
    Ok(DAYS[idx % 7])
}

/// Bugünün tavanı: elle `day_<gün>` varsa o; yoksa `auto`da `round(final x geçen gün / 7, 1)`; sıfırlanma
/// bilinmiyorsa ya da mod `auto` değilse `None`.
///
/// py: steward_quota.day_cap
pub fn day_cap(cfg: &Doc, usage: &Usage, now: f64, tz: Tz<'_>) -> Result<Option<f64>, BadValue> {
    if let Some(manual) = num(cfg, &format!("day_{}", day_label(usage, now, tz)?), None) {
        return Ok(Some(manual));
    }
    let mode = cfg.get("mode").map_or_else(|| "None".to_string(), pyc::str_of);
    if mode != "auto" || reset_of(usage).is_none() {
        return Ok(None);
    }
    let fin = limits(cfg).2;
    let days = week_day_index(usage, now, tz)?.1 + 1;
    Ok(Some(pyc::round_to(fin * days as f64 / 7.0, 1)))
}

/// Kota kararı. Bilinmeyen kullanım (okuma başarısız) HİÇBİR ŞEYİ durdurmaz.
///
/// py: steward_quota.decide
pub fn decide(cfg: &Doc, usage: Option<&Usage>, now: f64, tz: Tz<'_>) -> Result<Decision, BadValue> {
    let mode = mode_of(cfg);
    if !MODES.contains(&mode.as_str()) || mode == "off" {
        return Ok(Decision::default());
    }
    let Some((usage, used)) = usage.and_then(|u| u.week_pct.map(|w| (u, w))) else {
        return Ok(Decision { reason: "kullanım okunamadı".into(), ..Decision::default() });
    };
    let cap = day_cap(cfg, usage, now, tz)?;
    let (limit, sd, fin) = limits(cfg);
    let g = pyc::format_g;
    if used >= fin {
        let why = format!("kullanılan %{} >= son limit %{} (hard kapanma)", g(used), g(fin));
        return Ok(Decision::new("stop", cap, why));
    }
    if used >= sd {
        let why = format!("kullanılan %{} >= kapatma limiti %{} (devirle kapat)", g(used), g(sd));
        return Ok(Decision::new("shutdown", cap, why));
    }
    if mode == "manual" {
        if limit.is_none() && cap.is_none() {
            return Ok(Decision { cap, reason: "manual_limit verilmemiş".into(), ..Decision::default() });
        }
        if let Some(limit) = limit.filter(|l| used >= *l) {
            let why = format!("kullanılan %{} >= yeni-iş-yok limiti %{}", g(used), g(limit));
            return Ok(Decision::new("drain", cap, why));
        }
    }
    if let Some(c) = cap.filter(|c| used >= *c) {
        return Ok(Decision::new("drain", cap, format!("kullanılan %{} >= bugünün tavanı %{}", g(used), g(c))));
    }
    if cap.is_none() && mode == "auto" {
        let why = "sıfırlanma zamanı çözülemedi: günlük tavan uygulanamıyor";
        return Ok(Decision { reason: why.into(), ..Decision::default() });
    }
    Ok(Decision { cap, ..Decision::default() })
}

/// Kota bekçisinin kapattığı kimlikleri geri açma kapısı.
///
/// py: steward_quota.reopen_ready
pub fn reopen_ready(closed_at: f64, ok_polls: i64, now: f64) -> bool {
    closed_at != 0.0 && ok_polls >= REOPEN_MIN_OK_POLLS && (now - closed_at) >= REOPEN_MIN_SECONDS as f64
}

/// Haftalık kullanım düşükken (< %50) açık işli proje var ama değnekçi kapalı ya da hiç oturum çalışmıyor: kapasite
/// boşa gidiyor (6 saatte en çok bir alarm).
///
/// py: steward_quota.idle_capacity_alarm
pub fn idle_capacity_alarm(
    week_pct: Option<f64>,
    enabled_stewards: i64,
    running_sessions: i64,
    open_projects: i64,
    last_alarm_at: f64,
    now: f64,
) -> bool {
    let Some(week) = week_pct else {
        return false;
    };
    if week >= IDLE_ALARM_WEEK_PCT || open_projects <= 0 {
        return false;
    }
    if enabled_stewards > 0 && running_sessions > 0 {
        return false;
    }
    (now - last_alarm_at) >= IDLE_ALARM_EVERY_SECONDS as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(i64);
    impl Zone for Fixed {
        fn utcoffset(&self, _: i64) -> i64 {
            self.0
        }
    }

    #[test]
    fn split_and_exact_seconds_follow_cpython() {
        // beklenenler: python3 -c 'import datetime as d; print(d.datetime.fromtimestamp(t, d.timezone.utc))'
        assert_eq!(split_ts(1.5).ok(), Some((1, 500_000)));
        assert_eq!(split_ts(-1.5).ok(), Some((-2, 500_000)));
        assert_eq!(split_ts(0.000_000_5).ok(), Some((0, 0))); // yarımda çift
        assert_eq!(split_ts(0.000_001_5).ok(), Some((0, 2)));
        assert_eq!(split_ts(0.999_999_6).ok(), Some((1, 0)));
        assert!(split_ts(f64::NAN).is_err() && split_ts(1e20).is_err());
        assert_eq!(exact_seconds(-2, 500_000), -1.5);
        assert_eq!(exact_seconds(253_402_300_799, 0), 253_402_300_799.0);
    }

    #[test]
    fn year_range_and_naive_probe() {
        let utc = Tz { zone: &Fixed(0), naive: false };
        let local = Tz { zone: &Fixed(0), naive: true };
        let first = -62_135_596_800.0; // 0001-01-01T00:00:00Z
        assert!(from_timestamp(first, utc).is_ok());
        assert!(from_timestamp(first, local).is_err()); // yoklanan bir gün öncesi yıl 0
        assert!(from_timestamp(first + 86_400.0, local).is_ok());
        assert!(from_timestamp(253_402_300_800.0, utc).is_err());
        let east = Tz { zone: &Fixed(14 * 3600), naive: false };
        assert!(from_timestamp(253_402_300_799.0 - 3600.0, east).is_err()); // fromutc yıl 10000
    }
}
