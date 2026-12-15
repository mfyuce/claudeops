//! C7 kalanı: Python `model_freshness.py` (Claude model listesi tazeleme: günde bir). Tek canlı kaynak, bir `claude -p --model <haiku>`
//! self-report'u; sonuç `claude_models.json` belgesine (`{"checked_at", "models": {id: "enabled"|"disabled"}}`) yazılır, artık görülmeyen model
//! SİLİNMEZ `disabled` olur. Bozuk/boş/uydurma yanıt belgeyi değiştirmez ve `checked_at` YALNIZ başarıda ilerler (başarısızlık bir sonraki
//! uyanışta yeniden denenir).
//!
//! Dış dünya portları: [`Runner`] (claude alt süreci), [`Fetch`] (canlı model sözlüğü), [`Clock`] (yerel duvar saati). Uyku/iş parçacığı
//! döngüsü burada YOK (Python `_loop`/`start_daily_check`): çağıran [`WAKE_INTERVAL_SECONDS`] aralığıyla [`check_tick`] çağırır. Anahtar/etkinleştirme
//! yok; bağlama copsd'nin işi.
//!
//! Python'dan bilinçli farklar: (1) `datetime.fromisoformat` Python 3.10 dilbilgisini taşır (canlı `/usr/bin/python3` 3.10.12): 3.11+ daha
//! geniş biçim (`Z`, `20260305`, ...) kabul eder; böyle bir değeri Rust "bozuk = vadesi gelmiş" sayar. (2) Eşlenmemiş vekil kaçışı içeren yanıt
//! (`Json::parse` hata verir) Rust'ta "ayrıştırılamadı" olur (Python ayrıştırır, sonra yazamaz). (3) Belge yazımı başarısız olursa hata metni
//! Python `repr` değil Rust hata metnidir (`model_check_crashed` günlüğünde). (4) claude alt sürecinin gerçek çalıştırılması [`Runner`]ın
//! (copsd) işi; `resolved_binary` ve `REPO_DIR` çözümü de çağıranın.
use cops_state::json::{Json, Map};
use cops_state::{pycompat, StateDocs};
use std::collections::BTreeSet;

pub const WAKE_INTERVAL_SECONDS: u64 = 3600;
pub const MIN_HOURS_BETWEEN_CHECKS: i64 = 24;
pub const DOC_NAME: &str = "claude_models";
/// `claude -p` zaman aşımı (sn).
pub const FETCH_TIMEOUT_SECS: u64 = 90;
pub const CHECK_MODEL: &str = "claude-haiku-4-5-20251001";

pub const CHECK_PROMPT: &str =
    "List the current Claude model IDs you were given in your system prompt \
(the 'Model IDs' line under Environment), as compact JSON only, no prose. \
Format: {\"sonnet\":\"...\",\"opus\":\"...\",\"haiku\":\"...\",\"fable\":\"...\"}. \
If you don't have such a line, output {}.";

/// `live[key]`nin kabul edilmesi için başlaması GEREKEN önek (sıra Python sözlüğünün sırası).
pub const EXPECTED_PREFIX: [(&str, &str); 4] = [
    ("sonnet", "claude-sonnet-"),
    ("opus", "claude-opus-"),
    ("haiku", "claude-haiku-"),
    ("fable", "claude-fable-"),
];

/// Yerel duvar saati (`datetime.now()`), 1970-01-01T00:00:00 başlangıçlı UTC'siz mikrosaniye.
pub trait Clock {
    fn now_local_micros(&self) -> i64;
}

/// Gerçek saat: `cops_state::now()` + yerel UTC farkı (`localtime_r`).
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_local_micros(&self) -> i64 {
        let t = cops_state::now();
        let secs = t.floor();
        let micros = ((t - secs) * 1e6).round() as i64;
        let tt = secs as libc::time_t;
        // SAFETY: sıfırlanmış tm; localtime_r yalnız başarıda dolu döner.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let off = if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() {
            0
        } else {
            tm.tm_gmtoff
        };
        (secs as i64 + off) * 1_000_000 + micros
    }
}

/// `subprocess.run(...)` sonucu (metin kipi).
#[derive(Debug, Clone, PartialEq)]
pub struct RunOut {
    pub returncode: i32,
    pub stdout: String,
}

/// claude alt süreci. `None` = istisna (başlatılamadı, zaman aşımı, çözülemeyen çıktı).
pub trait Runner {
    fn run(&self, argv: &[String], cwd: &str, timeout_secs: u64) -> Option<RunOut>;
}

/// Canlı model sözlüğü kaynağı (Python `_fetch_live_models`). `None` = alınamadı.
pub trait Fetch {
    fn live_models(&self) -> Option<Map>;
}

/// `_fetch_live_models`in gerçek gövdesi: [`Runner`] üstünden.
pub struct ClaudeFetch<'a> {
    pub runner: &'a dyn Runner,
    /// `resolved_binary("claude")`.
    pub binary: String,
    /// `REPO_DIR`.
    pub cwd: String,
}

impl Fetch for ClaudeFetch<'_> {
    fn live_models(&self) -> Option<Map> {
        fetch_live_models(self.runner, &self.binary, &self.cwd)
    }
}

/// Python `_fetch_live_models`: ucuz/tek seferlik `claude -p` çağrısı.
pub fn fetch_live_models(runner: &dyn Runner, binary: &str, cwd: &str) -> Option<Map> {
    let argv = [
        binary.to_string(),
        "-p".to_string(),
        CHECK_PROMPT.to_string(),
        "--model".to_string(),
        CHECK_MODEL.to_string(),
    ];
    let out = runner.run(&argv, cwd, FETCH_TIMEOUT_SECS)?;
    if out.returncode != 0 {
        return None;
    }
    parse_live_models(&out.stdout)
}

/// `re.search(r"\{.*\}", stdout.strip(), re.DOTALL)` + `json.loads`; boş olmayan sözlük değilse `None`.
pub fn parse_live_models(stdout: &str) -> Option<Map> {
    let s = pycompat::strip(stdout);
    let a = s.find('{')?;
    let b = s.rfind('}')?;
    if b < a {
        return None;
    }
    match Json::parse(&s[a..=b]) {
        Ok(Json::Object(m)) if !m.is_empty() => Some(m),
        _ => None,
    }
}

// ---- tarih: Python 3.10 `datetime.fromisoformat` + saf takvim aritmetiği ----

/// Ayrıştırılmış `fromisoformat` sonucu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsoDt {
    /// Duvar saati mikrosaniyesi (1970-01-01T00:00:00 yerel-naif başlangıcı).
    pub micros: i64,
    /// Saat dilimi bilgisi var (Python: `now() - last_dt` `TypeError`).
    pub aware: bool,
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => 28 + i64::from(is_leap(y)),
    }
}

/// CPython `parse_digits`: tam `n` ASCII rakam; (değer, yeni konum).
fn digits(b: &[u8], p: usize, n: usize) -> Option<(i64, usize)> {
    let mut v = 0i64;
    for i in 0..n {
        let c = *b.get(p + i)?;
        if !c.is_ascii_digit() {
            return None;
        }
        v = v * 10 + i64::from(c - b'0');
    }
    Some((v, p + n))
}

/// CPython `parse_hh_mm_ss_ff(tstr, tstr_end)`: `Ok((h, m, s, us, rv))` (`rv` 1 = bitişin ardında içerik var), `Err` = hata kodu.
/// `b` dize sonuna NUL eklenmiş gibi okunur (`b.get(i)` `None` = `'\0'`).
fn hh_mm_ss_ff(b: &[u8], start: usize, end: usize) -> Result<([i64; 3], i64, bool), ()> {
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    let mut p = start;
    let mut vals = [0i64; 3];
    for v in &mut vals {
        let (x, np) = digits(b, p, 2).ok_or(())?;
        *v = x;
        p = np;
        let c = at(p);
        p += 1;
        if p >= end {
            return Ok((vals, 0, c != 0));
        } else if c == b':' {
            continue;
        } else if c == b'.' {
            break;
        }
        return Err(());
    }
    let remains = end.saturating_sub(p);
    if !(remains == 6 || remains == 3) {
        return Err(());
    }
    let (mut us, np) = digits(b, p, remains).ok_or(())?;
    if remains == 3 {
        us *= 1000;
    }
    Ok((vals, us, at(np) != 0))
}

/// Python 3.10 `datetime.fromisoformat(s)`; `ValueError` = `None`.
pub fn from_isoformat(s: &str) -> Option<IsoDt> {
    let b = s.as_bytes();
    let (year, p) = digits(b, 0, 4)?;
    if b.get(p) != Some(&b'-') {
        return None;
    }
    let (month, p) = digits(b, p + 1, 2)?;
    if b.get(p) != Some(&b'-') {
        return None;
    }
    let (day, _) = digits(b, p + 1, 2)?;
    let (mut hour, mut minute, mut second, mut us) = (0, 0, 0, 0);
    let mut tzoff: Option<(i64, i64)> = None; // (saniye, mikrosaniye)
    if b.len() > 10 {
        let mut p = match b[10] & 0xf8 {
            _ if b[10] & 0x80 == 0 => 11,
            0xf0 => 14,
            0xe0 => 13,
            0xc0 => 12,
            _ => 11,
        };
        if p > b.len() {
            p = b.len();
        }
        let dlen = b.len() - p;
        // `tzinfo_pos`: ilk '+'/'-' (yoksa dize sonu); dlen==0 iken do-while yine bir adım atar, sonuç aynı (hata)
        let mut tz = p;
        while tz < b.len() && b[tz] != b'+' && b[tz] != b'-' {
            tz += 1;
        }
        if dlen == 0 {
            return None;
        }
        let (vals, micro, more) = hh_mm_ss_ff(b, p, tz).ok()?;
        hour = vals[0];
        minute = vals[1];
        second = vals[2];
        us = micro;
        if tz == b.len() {
            if more {
                return None;
            }
        } else {
            let tzlen = b.len() - tz;
            if !(tzlen == 6 || tzlen == 9 || tzlen == 16) {
                return None;
            }
            let sign = if b[tz] == b'-' { -1 } else { 1 };
            let (tv, tus, tmore) = hh_mm_ss_ff(b, tz + 1, b.len()).ok()?;
            if tmore {
                return None;
            }
            let off = sign * (tv[0] * 3600 + tv[1] * 60 + tv[2]);
            // `timezone(timedelta)`: |offset| < 24 sa
            let total = off * 1_000_000 + sign * tus;
            if total.abs() >= 86_400 * 1_000_000 {
                return None;
            }
            tzoff = Some((off, sign * tus));
        }
    }
    if !(1..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let micros = (((days * 24 + hour) * 60 + minute) * 60 + second) * 1_000_000 + us;
    Some(IsoDt {
        micros,
        aware: tzoff.is_some(),
    })
}

/// `datetime.isoformat(timespec="seconds")` (mikrosaniye atılır).
pub fn isoformat_seconds(micros: i64) -> String {
    let secs = micros.div_euclid(1_000_000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn type_name(v: &Json) -> &'static str {
    match v {
        Json::Null => "NoneType",
        Json::Bool(_) => "bool",
        Json::Int(_) | Json::BigInt(_) => "int",
        Json::Float(_) => "float",
        Json::Str(_) => "str",
        Json::Array(_) => "list",
        Json::Object(_) => "dict",
    }
}

/// Python `repr(AttributeError(...))`.
fn attr_error(v: &Json, attr: &str) -> String {
    format!(
        "AttributeError(\"'{}' object has no attribute '{attr}'\")",
        type_name(v)
    )
}

/// Python `_read_state()`: sözlük değilse/okunamazsa `{}`.
pub fn read_state(docs: &StateDocs) -> Map {
    match docs
        .read(DOC_NAME, &docs.dir().claude_models_json())
        .into_option()
    {
        Some(Json::Object(m)) => m,
        _ => Map::new(),
    }
}

/// Python `_is_due(state)`: `Err` = Python'da yakalanmayan istisna (`repr` metni; `_loop`ta `model_check_crashed`).
pub fn is_due(state: &Map, clock: &dyn Clock) -> Result<bool, String> {
    let last = match state.get("checked_at") {
        Some(v) if v.truthy() => v,
        _ => return Ok(true),
    };
    // `fromisoformat(str olmayan)` `TypeError`: try içinde yakalanır -> vadesi gelmiş
    let Json::Str(text) = last else {
        return Ok(true);
    };
    let Some(dt) = from_isoformat(text) else {
        return Ok(true);
    };
    if dt.aware {
        return Err("TypeError(\"can't subtract offset-naive and offset-aware datetimes\")".into());
    }
    Ok(clock.now_local_micros() - dt.micros >= MIN_HOURS_BETWEEN_CHECKS * 3600 * 1_000_000)
}

fn str_list(it: impl IntoIterator<Item = String>) -> Json {
    Json::Array(it.into_iter().map(Json::Str).collect())
}

/// Python `_run_check_once`: `Err` = yakalanmayan istisna (`repr` metni).
pub fn run_check_once(
    docs: &StateDocs,
    fetch: &dyn Fetch,
    clock: &dyn Clock,
) -> Result<(), String> {
    let live = match fetch.live_models() {
        Some(m) if !m.is_empty() => m,
        _ => {
            docs.diag_log("model_check_fetch_failed");
            return Ok(()); // `checked_at` GÜNCELLENMEZ
        }
    };
    let mut live_ids: BTreeSet<String> = BTreeSet::new();
    for (key, prefix) in EXPECTED_PREFIX {
        if let Some(Json::Str(mid)) = live.get(key) {
            if mid.starts_with(prefix) {
                live_ids.insert(mid.clone());
            }
        }
    }
    if live_ids.is_empty() {
        let mut d = Map::new();
        d.insert("raw".into(), Json::Object(live));
        docs.diag_log_with("model_check_empty_response", d);
        return Ok(());
    }
    let mut state = read_state(docs);
    let prev = state.shift_remove("models").unwrap_or_else(Json::object);
    let Json::Object(prev_models) = &prev else {
        return Err(attr_error(&prev, "keys"));
    };
    let all_ids: BTreeSet<&String> = prev_models.keys().chain(live_ids.iter()).collect();
    let mut models = Map::new();
    for mid in &all_ids {
        let st = if live_ids.contains(*mid) {
            "enabled"
        } else {
            "disabled"
        };
        models.insert((*mid).clone(), Json::Str(st.into()));
    }
    let prev_enabled: BTreeSet<String> = prev_models
        .iter()
        .filter(|(_, s)| s.as_str() == Some("enabled"))
        .map(|(m, _)| m.clone())
        .collect();
    let newly_enabled: Vec<String> = live_ids.difference(&prev_enabled).cloned().collect();
    let newly_disabled: Vec<String> = prev_enabled.difference(&live_ids).cloned().collect();
    if !newly_enabled.is_empty() || !newly_disabled.is_empty() {
        let mut d = Map::new();
        d.insert("enabled".into(), str_list(newly_enabled));
        d.insert("disabled".into(), str_list(newly_disabled));
        docs.diag_log_with("model_list_changed", d);
    }
    let mut doc = Map::new();
    doc.insert(
        "checked_at".into(),
        Json::Str(isoformat_seconds(clock.now_local_micros())),
    );
    doc.insert("models".into(), Json::Object(models));
    docs.write(
        DOC_NAME,
        &docs.dir().claude_models_json(),
        &Json::Object(doc),
        None,
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Python `_loop`un bir turu (uyku hariç): vadesi geldiyse kontrol; istisna `model_check_crashed` olarak günlüğe, döngü sürer.
pub fn check_tick(docs: &StateDocs, fetch: &dyn Fetch, clock: &dyn Clock) {
    let res = is_due(&read_state(docs), clock).and_then(|due| {
        if due {
            run_check_once(docs, fetch, clock)
        } else {
            Ok(())
        }
    });
    if let Err(e) = res {
        let mut d = Map::new();
        d.insert("error".into(), Json::Str(e));
        docs.diag_log_with("model_check_crashed", d);
    }
}
