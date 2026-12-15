//! Maliyet defteri (`ucli_cost.py`): oturum başına `--usage-log` dosyalarının taranması, günlük tavan ve başlatma payı.
//!
//! **Defterin yazarı claudeops DEĞİL**: dosyalara yalnız `ucli` ekler (satır satır), iki dil de yalnız OKUR. Bu yüzden
//! günlükte paylaşılan bir yazım ya da dosya kilidi yoktur; satır sonusuz (yarım yazılmış) son satır atlanır ve okuma
//! orada durur. Başlatma payı (rezervasyon) SÜREÇLER ARASI ortaktır (TBD#397 madde 4): yazma dizinindeki küçük SQLite
//! deposu ([`RESERVE_DB`], WAL, 0600, `user_version` 1; Python `ucli_cost` ile aynı dosya ve şema, claudeops.db'ye
//! dokunmaz). Sayım ve yazım tek `BEGIN IMMEDIATE` işleminde; payın ömrü süreçten bağımsız, yalnız TTL ile düşer.
//!
//! Para sınırı kapalı yöne düşer: tavan açıkken okunamayan dizin/dosya, normal olmayan dosya, geçersiz sayaç, satır
//! sonlu ama ayrıştırılamayan satır ya da kullanılamayan pay deposu başlatmayı reddeder; ayar belgesi okunamıyor/bozuksa
//! ya da tavan değeri geçersizse tavan bilinemediğinden yine reddedilir.

use crate::cost::{
    credit_window, py_round, write_mult, CostRefusal, UsageScan, BY_SESSION_TOP, RESERVE_TTL,
    RESERVE_USD, TTL,
};
use crate::probe::Diag;
use crate::pyfmt::parse_int;
use crate::pyjson::Py;
use crate::real::{docs::DOC_MAX_BYTES, fsio};
use crate::settings::{Settings, UcliCostConfig, BAD_CAP, BAD_COST_BLOCK};
use cops_review_core::usage::{self, Raw};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, BufReader};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// `time.time()`.
pub type WallClock = Arc<dyn Fn() -> f64 + Send + Sync>;
/// `ucli_cost_config()`: HER çağrıda güncel ayar. `Err` = ayar okunamadı (tavan bilinemiyor).
pub type CostSettings = Arc<dyn Fn() -> Result<UcliCostConfig, String> + Send + Sync>;

pub fn system_clock() -> WallClock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    })
}

/// `settings.json` dosyasından ayar: dosya yoksa varsayılan (tavan yok). Var ama okunamıyor, ayrıştırılamıyor ya da
/// nesne değilse `Err`; geçersiz tavan [`UcliCostConfig::cap_problem`]de. İkisi de başlatmayı reddettirir (Python
/// `_ucli_cap_problem`). `db` kipi ve birleştirme için rs/state yükleyicisi bağlanır.
pub fn file_cost_settings(path: impl Into<String>) -> CostSettings {
    let path = path.into();
    Arc::new(move || {
        match fs::metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Settings::default().ucli_cost_config())
            }
            _ => {}
        }
        let parsed = fsio::read_bytes(&path, DOC_MAX_BYTES)
            .and_then(|b| Py::parse(std::str::from_utf8(&b).ok()?))
            .filter(Py::is_object)
            .ok_or_else(|| BAD_SETTINGS.to_string())?;
        let mut cfg = Settings::from_json(&parsed.to_value().to_string()).ucli_cost_config();
        cfg.cap_problem = cfg.cap_problem.or_else(|| non_finite_cap(&parsed));
        Ok(cfg)
    })
}

const BAD_SETTINGS: &str = "settings.json okunamadı ya da bozuk";

/// `serde_json` sonlu olmayan sayıyı `null` yapar ("tavan yok" gibi görünür): ham belgeden ayrıca bakılır.
fn non_finite_cap(doc: &Py) -> Option<&'static str> {
    let non_finite = |v: &Py| match v {
        Py::Float(f) => !f.is_finite(),
        Py::BigInt(s) => !s.parse::<f64>().is_ok_and(f64::is_finite),
        _ => false,
    };
    let block = doc.get("ucli_cost")?;
    if non_finite(block) {
        return Some(BAD_COST_BLOCK);
    }
    non_finite(block.get("daily_cap_usd")?).then_some(BAD_CAP)
}

fn local_tm(now: f64) -> Option<libc::tm> {
    let secs = now.floor() as libc::time_t;
    // SAFETY: `tm` yalnız tam sayı ve işaretçi alanlıdır; sıfır geçerli başlangıçtır.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: iki işaretçi de geçerli ve bu çağrıya özel; `localtime_r` yeniden girilebilir.
    (!unsafe { libc::localtime_r(&secs, &mut tm) }.is_null()).then_some(tm)
}

/// `time.mktime((y, m, d, 0, 0, 0, 0, 0, -1))`; gösterilemeyen tarih None.
fn local_midnight(year: i64, month: i64, day: i64) -> Option<f64> {
    // SAFETY: bkz. `local_tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = i32::try_from(year.checked_sub(1900)?).ok()?;
    tm.tm_mon = i32::try_from(month.checked_sub(1)?).ok()?;
    tm.tm_mday = i32::try_from(day).ok()?;
    tm.tm_isdst = -1;
    tm.tm_wday = -1;
    // SAFETY: geçerli, bu çağrıya özel yapı.
    let t = unsafe { libc::mktime(&mut tm) };
    (t != -1 || tm.tm_wday != -1).then_some(t as f64)
}

/// `_day_start_ms`: yerel gün başı (epoch ms).
pub fn day_start_ms(now: f64) -> f64 {
    local_tm(now)
        .and_then(|t| {
            local_midnight(
                i64::from(t.tm_year) + 1900,
                i64::from(t.tm_mon) + 1,
                i64::from(t.tm_mday),
            )
        })
        .map_or(0.0, |s| s * 1000.0)
}

/// `time.strftime("%Y-%m-%d", time.localtime(now))`.
fn day_key(now: f64) -> String {
    local_tm(now)
        .map(|t| {
            format!(
                "{:04}-{:02}-{:02}",
                i64::from(t.tm_year) + 1900,
                t.tm_mon + 1,
                t.tm_mday
            )
        })
        .unwrap_or_default()
}

/// `_date_ms`: `YYYY-MM-DD` -> yerel gün başı (`end`: ertesi gün başı) epoch ms; bozuksa 0.
pub fn date_ms(day: &str, end: bool) -> f64 {
    let parts: Vec<Option<i64>> = day.split('-').map(parse_int).collect();
    let [Some(y), Some(m), Some(d)] = parts.as_slice() else {
        return 0.0;
    };
    local_midnight(*y, *m, *d).map_or(0.0, |t| (t + if end { 86400.0 } else { 0.0 }) * 1000.0)
}

/// `review._BAD_SEEN_MAX`.
const BAD_SEEN_MAX: usize = 1000;

#[derive(Default)]
struct BadLog {
    seen: HashSet<(&'static str, String)>,
    pending: Vec<Diag>,
}

static BAD_LOG: LazyLock<Mutex<BadLog>> = LazyLock::new(Mutex::default);

/// `review._log_bad`: atlanan bozuk kayıt (tür, anahtar) başına bir kez günlüğe girer; bozuk değer yazılmaz.
fn log_bad(what: &'static str, key: &str) {
    let key: String = key.chars().take(200).collect();
    let mut log = BAD_LOG.lock().unwrap_or_else(PoisonError::into_inner);
    if log.seen.contains(&(what, key.clone())) {
        return;
    }
    if log.seen.len() >= BAD_SEEN_MAX {
        log.seen.clear();
        log.pending.clear(); // kimse almıyorsa sınırsız büyümesin
    }
    log.seen.insert((what, key.clone()));
    log.pending.push(Diag {
        event: "review_bad_record",
        fields: vec![("what", what.into()), ("key", key.into())],
    });
}

/// Birikmiş `review_bad_record` olayları; çağıran günlüğe yazar.
pub fn take_bad_record_diags() -> Vec<Diag> {
    std::mem::take(
        &mut BAD_LOG
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending,
    )
}

/// Tekrar süzgecini sıfırlar (süreç yeniden başlamış gibi).
pub fn forget_bad_records() {
    BAD_LOG
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .seen
        .clear();
}

/// `review._scan_usage(path, ..)`: dosyayı satır satır toplar (yalnız `\n` satır ayırır, UTF-8 olmayan satır atlanır). Olmayan dosya
/// sorunsuz 0. FIFO/aygıt açılışta bloklamaz.
pub fn scan_usage(path: impl AsRef<Path>, model: &str, since_ms: f64, mult: f64) -> UsageScan {
    let key = path.as_ref().to_string_lossy().into_owned();
    let mut scan = UsageScan::new(model, since_ms, mult);
    read_windows(path.as_ref(), std::slice::from_mut(&mut scan));
    for what in scan.skipped.drain(..) {
        log_bad(what, &key);
    }
    scan
}

/// `review._scan_usage_windows`: dosya TEK geçişte okunur, her satır bütün toplayıcılara beslenir. Günlüğe yazmaz: her
/// toplayıcının `skipped`i atlanan türleri ilk görülme sırasıyla (her tür bir kez) taşır.
fn read_windows(path: &Path, scans: &mut [UsageScan]) {
    let fail = |scans: &mut [UsageScan], why| {
        for scan in scans {
            scan.problem = Some(why);
        }
    };
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let file = match opened {
        Ok(f) => f,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                fail(scans, "okunamadı");
            }
            return;
        }
    };
    match file.metadata() {
        Ok(m) if m.is_file() => {}
        Ok(_) => return fail(scans, "normal dosya değil"),
        Err(_) => return fail(scans, "okunamadı"),
    }
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        if !line.is_empty() && !line.ends_with(b"\n") {
            break; // satır sonusuz satır o anki dosya sonuydu ([`usage::next_line`])
        }
        match usage::next_line(&mut reader, &mut line) {
            Ok(Raw::End) => break,
            Ok(Raw::TooLong) => UsageScan::apply(scans, usage::too_long()),
            // Python ikili okur: yalnız `\n` satır ayırır; UTF-8 olmayan satır atlanır
            Ok(Raw::Line) => match std::str::from_utf8(&line) {
                Ok(text) => UsageScan::feed_all(scans, text),
                // satır sonlu UTF-8 olmayan satır sayılamadı (TBD#397 madde 5); satır sonusuz son satır yazılıyor olabilir
                Err(_) if line.ends_with(b"\n") => UsageScan::apply(scans, usage::unparsable()),
                Err(_) => {
                    for scan in scans.iter_mut() {
                        scan.skipped.push("usage.line");
                    }
                }
            },
            Err(_) => {
                fail(scans, "okunamadı");
                break;
            }
        }
        // bozuk satır sayısı kadar büyümesin
        for scan in scans.iter_mut() {
            let mut seen: Vec<&str> = Vec::new();
            scan.skipped.retain(|what| {
                let first = !seen.contains(what);
                seen.push(what);
                first
            });
        }
    }
}

/// Tek bir açılış denetimi boyunca okunan günlükler (`ucli_cost._ReadPass`): her dosya bir kez açılır, bütün pencereler
/// o geçişte toplanır. Denetim bitince atılır.
#[derive(Default)]
struct ReadPass {
    /// Denetimin isteyeceği pencereler (`since_ms`).
    windows: Vec<f64>,
    /// (yol, yazma çarpanının bitleri) -> pencere başına toplayıcı
    files: HashMap<(PathBuf, u64), Vec<UsageScan>>,
}

impl ReadPass {
    fn scan(&mut self, path: &Path, since_ms: f64, mult: f64) -> (f64, Option<&'static str>) {
        let scans = self
            .files
            .entry((path.to_path_buf(), mult.to_bits()))
            .or_default();
        let wanted = |s: &UsageScan| s.since_ms().to_bits() == since_ms.to_bits();
        if !scans.iter().any(wanted) {
            *scans = std::iter::once(&since_ms)
                .chain(&self.windows)
                .map(|since| UsageScan::new("", *since, mult))
                .collect();
            read_windows(path, scans);
        }
        let key = path.to_string_lossy();
        scans
            .iter()
            .find(|s| wanted(s))
            .map_or((0.0, None), |scan| {
                // her çağrı eskisi gibi günlüğe bildirir; tekrarı `log_bad` eler
                for what in &scan.skipped {
                    log_bad(what, &key);
                }
                (scan.total, scan.problem)
            })
    }
}

/// (usd, sorun): açılış denetimindeyse ortak okumadan, değilse dosyayı okuyarak.
fn usage_of(
    pass: Option<&mut ReadPass>,
    path: &Path,
    since_ms: f64,
    mult: f64,
) -> (f64, Option<&'static str>) {
    match pass {
        Some(pass) => pass.scan(path, since_ms, mult),
        None => {
            let scan = scan_usage(path, "", since_ms, mult);
            (scan.total, scan.problem)
        }
    }
}

/// Bir kullanım günlüğü adayı. `stem` gösterim içindir; yol dosya adının ham baytlarını taşır (UTF-8 olmayan adlı
/// dosya sayımdan düşmesin).
struct Log {
    stem: String,
    path: PathBuf,
}

/// `.jsonl` adlı girdiler, okuma sırasıyla (`os.listdir`).
fn entries(base: &str) -> io::Result<Vec<Log>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(stem) = name.to_string_lossy().strip_suffix(".jsonl") {
            out.push(Log {
                stem: stem.to_string(),
                path: entry.path(),
            });
        }
    }
    Ok(out)
}

/// `os.path.getmtime(p) * 1000.0`.
fn mtime_ms(path: &Path) -> io::Result<f64> {
    let m = fs::metadata(path)?;
    Ok((m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9) * 1000.0)
}

/// Günlükler; `since_ms` verilirse son yazımı ondan eski ya da `stat`ı alınamayan atlanır. Okunamayan dizin boş.
fn logs(base: &str, since_ms: Option<f64>) -> Vec<Log> {
    let mut all = entries(base).unwrap_or_default();
    if let Some(since) = since_ms {
        all.retain(|l| mtime_ms(&l.path).is_ok_and(|t| t >= since));
    }
    all
}

/// `per_session_usd`: bugünkü $, oturum başına.
pub fn per_session_usd(now: f64, base: &str, mult: f64) -> Vec<(String, f64)> {
    per_session_in(now, &[base.to_string()], mult)
}

/// Aynı oturum adı birden çok dizindeyse toplanır (ikinci örnek: ortak + kendi dizini, TBD#412 b).
fn add_to(out: &mut Vec<(String, f64)>, name: String, usd: f64) {
    match out.iter_mut().find(|(n, _)| *n == name) {
        Some(slot) => slot.1 += usd,
        None => out.push((name, usd)),
    }
}

fn logs_in(dirs: &[String], since_ms: Option<f64>) -> impl Iterator<Item = Log> + '_ {
    dirs.iter().flat_map(move |d| logs(d, since_ms))
}

/// `per_session_usd`in çok dizinlisi ([`crate::Paths::usage_read_dirs`]).
pub fn per_session_in(now: f64, dirs: &[String], mult: f64) -> Vec<(String, f64)> {
    per_session_from(None, now, dirs, mult)
}

fn per_session_from(
    mut pass: Option<&mut ReadPass>,
    now: f64,
    dirs: &[String],
    mult: f64,
) -> Vec<(String, f64)> {
    let since = day_start_ms(now);
    let mut out = Vec::new();
    for l in logs_in(dirs, Some(since)) {
        let usd = usage_of(pass.as_deref_mut(), &l.path, since, mult).0;
        add_to(&mut out, l.stem, usd);
    }
    out
}

/// `today_usd`.
pub fn today_usd(now: f64, base: &str, mult: f64) -> f64 {
    per_session_usd(now, base, mult)
        .iter()
        .fold(0.0, |a, (_, v)| a + v)
}

/// `rate_by_session`: son `window_min` dakikanın hızı (USD/saat), yalnız > 0 olanlar.
pub fn rate_by_session(now: f64, window_min: f64, base: &str, mult: f64) -> Vec<(String, f64)> {
    rate_in(now, window_min, &[base.to_string()], mult)
}

/// `rate_by_session`in çok dizinlisi ([`crate::Paths::usage_read_dirs`]).
pub fn rate_in(now: f64, window_min: f64, dirs: &[String], mult: f64) -> Vec<(String, f64)> {
    rate_from(None, now, window_min, dirs, mult)
}

/// `_rate_since`.
fn rate_since(now: f64, window_min: f64) -> f64 {
    now * 1000.0 - window_min * 60_000.0
}

fn rate_from(
    mut pass: Option<&mut ReadPass>,
    now: f64,
    window_min: f64,
    dirs: &[String],
    mult: f64,
) -> Vec<(String, f64)> {
    if window_min <= 0.0 {
        return Vec::new();
    }
    let since = rate_since(now, window_min);
    let mut out = Vec::new();
    for l in logs_in(dirs, Some(since)) {
        let usd = usage_of(pass.as_deref_mut(), &l.path, since, mult).0;
        if usd > 0.0 {
            add_to(&mut out, l.stem, usd * 60.0 / window_min);
        }
    }
    out
}

/// `rate_usd_per_hour`.
pub fn rate_usd_per_hour(now: f64, window_min: f64, base: &str, mult: f64) -> f64 {
    rate_by_session(now, window_min, base, mult)
        .iter()
        .fold(0.0, |a, (_, v)| a + v)
}

/// `total_usd`: birikmiş toplam; `since_ms` > 0 ise yalnız o andan sonrası.
pub fn total_usd(base: &str, mult: f64, since_ms: f64) -> f64 {
    total_in(&[base.to_string()], mult, since_ms)
}

/// `total_usd`in çok dizinlisi ([`crate::Paths::usage_read_dirs`]).
pub fn total_in(dirs: &[String], mult: f64, since_ms: f64) -> f64 {
    total_from(None, dirs, mult, since_ms)
}

fn total_from(mut pass: Option<&mut ReadPass>, dirs: &[String], mult: f64, since_ms: f64) -> f64 {
    let filter = (since_ms > 0.0).then_some(since_ms);
    logs_in(dirs, filter).fold(0.0, |a, l| {
        a + usage_of(pass.as_deref_mut(), &l.path, since_ms, mult).0
    })
}

/// `_ledger_problem`: bugünün harcaması sayılamıyorsa nedeni (yalnız dosya adı; içerik yok).
pub fn ledger_problem(now: f64, base: &str, mult: f64) -> Option<String> {
    ledger_problem_in(now, &[base.to_string()], mult)
}

/// [`ledger_problem`], toplamın okuduğu bütün dizinlerde ([`crate::Paths::usage_read_dirs`]).
pub fn ledger_problem_in(now: f64, dirs: &[String], mult: f64) -> Option<String> {
    ledger_problem_from(None, now, dirs, mult)
}

fn ledger_problem_from(
    mut pass: Option<&mut ReadPass>,
    now: f64,
    dirs: &[String],
    mult: f64,
) -> Option<String> {
    let since = day_start_ms(now);
    for dir in dirs {
        let all = match entries(dir) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Some("günlük dizini okunamadı".into()),
        };
        for log in all {
            let why = match mtime_ms(&log.path) {
                Ok(t) if t < since => continue,
                Ok(_) => usage_of(pass.as_deref_mut(), &log.path, since, mult).1,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => Some("okunamadı"),
            };
            if let Some(why) = why {
                return Some(format!("{}.jsonl: {why}", log.stem));
            }
        }
    }
    None
}

/// Bir taramanın sonucu (`_CACHE`).
#[derive(Debug, Clone, Default)]
struct Snapshot {
    at: f64,
    day: String,
    usd: f64,
    total: f64,
    by: Vec<(String, f64)>,
    rate_1h: Vec<(String, f64)>,
    rate_15m: Vec<(String, f64)>,
}

/// `sum(dict.values())` -> `round(.., 4)`: boş sözlükte Python tam sayı 0 döner.
fn rounded_sum(rates: &[(String, f64)]) -> Value {
    if rates.is_empty() {
        json!(0)
    } else {
        json!(py_round(rates.iter().fold(0.0, |a, (_, v)| a + v), 4))
    }
}

/// Pay deposunun dosya adı (`ucli_cost.RESERVE_DB`): yazma dizininde; `.jsonl` olmadığı için harcama taramasına girmez.
pub const RESERVE_DB: &str = ".reservations.db";
/// `ucli_cost.RESERVE_DB_VERSION` (`PRAGMA user_version`).
pub const RESERVE_DB_VERSION: i64 = 1;
/// Başka sürecin yazım kilidi en çok bu kadar beklenir (sonra ret; `ucli_cost.RESERVE_BUSY_S`).
pub const RESERVE_BUSY: Duration = Duration::from_secs(5);
/// `ucli_cost.SHARES_SCHEMA`: iki dil AYNI tabloyu kurar.
pub const SHARES_SCHEMA: &str =
    "CREATE TABLE IF NOT EXISTS shares (session TEXT PRIMARY KEY NOT NULL, usd REAL NOT \
                                 NULL, until REAL NOT NULL, pid INTEGER NOT NULL)";
/// Pay deposu kullanılamıyorken tavan reddinin nedeni (`ucli_cost.SHARE_STORE_PROBLEM`).
pub const SHARE_STORE_PROBLEM: &str = "başlatma payı deposu kullanılamıyor: .reservations.db";

/// Pay deposu açılamadı, okunamadı ya da içeriği güvenilmez (`ucli_cost._ShareStoreError`).
/// İçindeki metin yalnız tanı içindir (testler yazdırır); ret nedeni dışarıya [`SHARE_STORE_PROBLEM`] olarak çıkar.
#[derive(Debug)]
struct StoreError(#[cfg_attr(not(test), allow(dead_code))] String);

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> StoreError {
        StoreError(format!("sqlite: {e}"))
    }
}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> StoreError {
        StoreError(format!("io: {e}"))
    }
}

/// `ucli_cost._retry_locked`: SQLite meşgul/kilitli derse `wait` dolana dek 20 ms aralıkla yeniden dener. Yeni depoyu aynı
/// anda açan iki süreçten biri WAL'a geçerken meşgul bekleyicisi çağrılmadan `SQLITE_BUSY` alabilir (kilitlenme önleme).
pub(crate) fn retry_locked<T>(
    wait: Duration,
    mut f: impl FnMut() -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        match f() {
            Err(rusqlite::Error::SqliteFailure(e, _))
                if matches!(
                    e.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

/// Hata metnine adımı ekler (tanı).
fn at(step: &'static str) -> impl Fn(rusqlite::Error) -> StoreError {
    move |e| StoreError(format!("{step}: sqlite: {e}"))
}

/// `ucli_cost._install_schema`: ilk kurulum, tek yazım işleminde (iki süreç aynı anda kurmasın). Kilit alınınca sürüm
/// yeniden okunur: bu arada başkası kurduysa hiçbir şey YAZILMAZ, işlem geri alınır. Gerekçe: yeni depoyu aynı anda açan
/// N süreç sürümü 0 görüp sıraya girer; her biri kurulumu yeniden yazsaydı her biri bir `fsync`li COMMIT yapar, en sondaki
/// N COMMIT boyunca bekler ve disk yükünde [`RESERVE_BUSY`]i aşıp reddedilirdi (16 açılışta 15'i, 857f05c4 testi).
fn install_schema(con: &Connection) -> Result<(), StoreError> {
    con.execute_batch("BEGIN IMMEDIATE")
        .map_err(at("kurulum kilidi"))?;
    let setup = (|| {
        let found = con
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .map_err(at("kilitli sürüm okuma"))?;
        if found == RESERVE_DB_VERSION {
            return Ok(false); // başkası kurdu
        }
        if found != 0 {
            return Err(StoreError(format!("bilinmeyen şema sürümü {found}")));
        }
        con.execute_batch(SHARES_SCHEMA).map_err(at("şema"))?;
        con.execute_batch(&format!("PRAGMA user_version = {RESERVE_DB_VERSION}"))
            .map_err(at("sürüm yazma"))?;
        Ok(true)
    })();
    match setup {
        Ok(true) => con.execute_batch("COMMIT").map_err(at("kurulum COMMIT")),
        other => {
            let _ = con.execute_batch("ROLLBACK");
            other.map(|_| ())
        }
    }
}

/// `ucli_cost._connect_shares`: depoya bağlanır (yoksa `create` ile 0600 kurulur, aksi None). Bağlantı (sembolik bağ),
/// başkasına ait ya da normal olmayan dosya, bilinmeyen şema sürümü hata.
fn connect_shares(path: &Path, create: bool) -> Result<Option<Connection>, StoreError> {
    connect_shares_wait(path, create, RESERVE_BUSY)
}

/// [`connect_shares`] kilit bekleme süresi parametreli (üretim hep [`RESERVE_BUSY`]; test yük altında fsync duraklamasını
/// kilit hatasından ayırmak için uzun verir).
fn connect_shares_wait(
    path: &Path,
    create: bool,
    wait: Duration,
) -> Result<Option<Connection>, StoreError> {
    if create {
        if let Some(dir) = path.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
    }
    let opened = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let file = match opened {
        Ok(f) => f,
        Err(e) if !create && e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    // SAFETY: `getuid` her zaman başarılı, argümansız sistem çağrısı.
    if !meta.is_file() || meta.uid() != unsafe { libc::getuid() } {
        return Err(StoreError("normal dosya değil ya da başkasının".into()));
    }
    if meta.mode() & 0o077 != 0 {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    drop(file);
    let con = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(at("açılış"))?;
    con.busy_timeout(wait).map_err(at("busy_timeout"))?;
    let mode: String = retry_locked(wait, || {
        con.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))
    })
    .map_err(at("WAL geçişi"))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StoreError(format!("journal_mode={mode}")));
    }
    let version: i64 = con
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(at("sürüm okuma"))?;
    if version != RESERVE_DB_VERSION {
        install_schema(&con)?;
    }
    Ok(Some(con))
}

/// `ucli_cost._live_shares`: açık işlem içinde süresi dolanı siler, saati geri gitmiş (ya da bozuk) uzak bitişi
/// `now + RESERVE_TTL`e çeker; kalanlar (oturum, usd, bitiş). Sayı olmayan, sonlu olmayan ya da eksi pay hata.
fn live_shares(con: &Connection, now: f64) -> Result<Vec<(String, f64, f64)>, StoreError> {
    con.execute("DELETE FROM shares WHERE until <= ?1", [now])?;
    con.execute(
        "UPDATE shares SET until = ?1 WHERE until > ?1",
        [now + RESERVE_TTL],
    )?;
    let number = |v: ValueRef| match v {
        ValueRef::Real(f) => Some(f),
        ValueRef::Integer(i) => Some(i as f64),
        _ => None,
    };
    let mut stmt = con.prepare("SELECT session, usd, until FROM shares")?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let name = match row.get_ref(0)? {
            ValueRef::Text(t) => std::str::from_utf8(t)
                .map_err(|_| StoreError("UTF-8 olmayan oturum adı".into()))?
                .to_string(),
            _ => return Err(StoreError("metin olmayan oturum adı".into())),
        };
        let usd = number(row.get_ref(1)?).filter(|u| u.is_finite() && *u >= 0.0);
        let until = number(row.get_ref(2)?);
        match (usd, until) {
            (Some(usd), Some(until)) => out.push((name, usd, until)),
            _ => return Err(StoreError("geçersiz pay ya da bitiş".into())),
        }
    }
    Ok(out)
}

/// Tek yazım işleminin sonucu.
enum Taken {
    Held,
    /// başkalarının payıyla tavan dolu: (bugün + başkaları)
    Full(f64),
}

/// `ucli_cost._take_share`: tek yazım işleminde (süreçler arası kilit) başkalarının payını say, sığıyorsa bu payı yaz.
fn take_share(
    path: &Path,
    session: &str,
    today: f64,
    cap: f64,
    now: f64,
) -> Result<Taken, StoreError> {
    let con = connect_shares(path, true)?.ok_or_else(|| StoreError("depo yok".into()))?;
    con.execute_batch("BEGIN IMMEDIATE")?;
    let done = (|| {
        let others = live_shares(&con, now)?
            .iter()
            .filter(|(n, _, _)| n != session)
            .fold(0.0, |a, (_, u, _)| a + u);
        if today + others >= cap {
            con.execute_batch("COMMIT")?; // süresi dolanların silinmesi kalsın
            return Ok(Taken::Full(today + others));
        }
        con.execute(
            "INSERT OR REPLACE INTO shares (session, usd, until, pid) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                session,
                RESERVE_USD,
                now + RESERVE_TTL,
                i64::from(std::process::id())
            ],
        )?;
        con.execute_batch("COMMIT")?;
        Ok(Taken::Held)
    })();
    if done.is_err() && !con.is_autocommit() {
        let _ = con.execute_batch("ROLLBACK");
    }
    done
}

/// `ucli_cost._drop_share`: en iyi çaba (yoksa ya da silinemezse TTL ile düşer).
fn drop_share(path: &Path, session: &str) {
    if let Ok(Some(con)) = connect_shares(path, false) {
        let _ = con.execute("DELETE FROM shares WHERE session = ?1", [session]);
    }
}

/// `ucli_cost` modül durumu: önbellek (`_CACHE`) + başlatma payları (ortak depo, süreç içi sıra `_RESERVE_LOCK`).
pub struct CostLedger {
    /// Okunan dizinler (`ucli_cost.read_dirs`): ilki `base`, ikinci örnekte ek olarak kendi yazma dizini.
    dirs: Vec<String>,
    settings: CostSettings,
    clock: WallClock,
    cache: Mutex<Option<Snapshot>>,
    /// `_RESERVE_LOCK`: bu süreçteki başlatmalar sırayla (süreçler arası sıra depodaki işlemde)
    gate: Mutex<()>,
}

impl CostLedger {
    /// `base` = [`crate::Paths::ucli_usage_dir`].
    pub fn new(base: impl Into<String>, settings: CostSettings) -> CostLedger {
        CostLedger {
            dirs: vec![base.into()],
            settings,
            clock: system_clock(),
            cache: Mutex::new(None),
            gate: Mutex::new(()),
        }
    }

    /// Pay deposunun yolu (`ucli_cost.reserve_db_path`): yazma dizininde ([`CostLedger::with_write_dir`]).
    pub fn reserve_db_path(&self) -> PathBuf {
        Path::new(self.dirs.last().map_or("", String::as_str)).join(RESERVE_DB)
    }

    /// Yazma dizini ([`crate::Paths::usage_write_dir`]) `base`ten farklıysa harcama da sayılabilirlik denetimi de
    /// ikisine bakar.
    pub fn with_write_dir(mut self, dir: String) -> CostLedger {
        if !self.dirs.contains(&dir) {
            self.dirs.push(dir);
        }
        self
    }

    pub fn with_clock(mut self, clock: WallClock) -> CostLedger {
        self.clock = clock;
        self
    }

    /// `state`: panel özeti. Ayar okunamıyorsa varsayılanla gösterilir (kapı ayrıca reddeder).
    pub fn state(&self, now: f64, use_cache: bool) -> Value {
        let cfg = (self.settings)().unwrap_or_else(|_| Settings::default().ucli_cost_config());
        self.state_with(&cfg, now, use_cache, None)
    }

    fn state_with(
        &self,
        cfg: &UcliCostConfig,
        now: f64,
        use_cache: bool,
        mut pass: Option<&mut ReadPass>,
    ) -> Value {
        let cached = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let snap = match cached.filter(|s| use_cache && now - s.at <= TTL && s.day == day_key(now))
        {
            Some(s) => s,
            None => {
                let mult = write_mult(cfg);
                let credit_since = date_ms(&cfg.credit_since, false);
                if let Some(pass) = pass.as_deref_mut() {
                    pass.windows = vec![
                        day_start_ms(now),
                        credit_since,
                        rate_since(now, 60.0),
                        rate_since(now, 15.0),
                    ];
                }
                let by = per_session_from(pass.as_deref_mut(), now, &self.dirs, mult);
                let fresh = Snapshot {
                    at: now,
                    day: day_key(now),
                    total: total_from(pass.as_deref_mut(), &self.dirs, mult, credit_since),
                    usd: by.iter().fold(0.0, |a, (_, v)| a + v),
                    by,
                    rate_1h: rate_from(pass.as_deref_mut(), now, 60.0, &self.dirs, mult),
                    rate_15m: rate_from(pass, now, 15.0, &self.dirs, mult),
                };
                *self.cache.lock().unwrap_or_else(PoisonError::into_inner) = Some(fresh.clone());
                fresh
            }
        };
        let (cap, usd) = (cfg.daily_cap_usd, snap.usd);
        let mut top = snap.by.clone();
        top.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top.truncate(BY_SESSION_TOP);
        let by_session: Vec<Value> = top
            .iter()
            .filter(|(_, v)| *v > 0.0)
            .map(|(n, v)| json!({"session": n, "usd": py_round(*v, 4)}))
            .collect();
        let mut out = Map::new();
        let mut put = |k: &str, v: Value| out.insert(k.to_string(), v);
        put("today_usd", json!(py_round(usd, 4)));
        put("cap_usd", json!(cap));
        put(
            "pct",
            if cap > 0.0 {
                json!(py_round(100.0 * usd / cap, 1))
            } else {
                Value::Null
            },
        );
        put("cache_ttl", json!(cfg.cache_ttl));
        put("by_session", Value::Array(by_session));
        put("rate_1h_usd", rounded_sum(&snap.rate_1h));
        put("rate_15m_usd", rounded_sum(&snap.rate_15m));
        let credit = cfg.credit_total_usd;
        if credit > 0.0 {
            let spent = snap.total;
            put("credit_total_usd", json!(credit));
            put("spent_total_usd", json!(py_round(spent, 4)));
            put(
                "credit_left_usd",
                json!(py_round((credit - spent).max(0.0), 4)),
            );
            out.extend(credit_window(cfg, spent, now, &|d| date_ms(d, true)));
        }
        for (k, v) in [
            ("credit_since", &cfg.credit_since),
            ("credit_until", &cfg.credit_until),
        ] {
            if !v.is_empty() {
                out.insert(k.to_string(), json!(v));
            }
        }
        Value::Object(out)
    }

    /// `invalidate` (ayar kaydedilince).
    pub fn invalidate(&self) {
        *self.cache.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn config(&self) -> Result<UcliCostConfig, CostRefusal> {
        (self.settings)().map_err(CostRefusal::BadSettings)
    }

    /// (yuvarlanmış bugünkü harcama, tavan) — taze tarama.
    fn fresh_totals(
        &self,
        cfg: &UcliCostConfig,
        now: f64,
        pass: Option<&mut ReadPass>,
    ) -> (f64, f64) {
        let state = self.state_with(cfg, now, false, pass);
        // sonlu olmayan sayı JSON'a giremez (`null`): sayaçlar sınırlı olduğundan beklenmez, olursa kapalı yön
        (
            state
                .get("today_usd")
                .and_then(Value::as_f64)
                .unwrap_or(f64::INFINITY),
            cfg.daily_cap_usd,
        )
    }

    /// `cap_exceeded`. Ayar okunamıyorsa hata.
    pub fn cap_exceeded(&self, now: f64) -> Result<bool, CostRefusal> {
        let cfg = self.config()?;
        let (usd, cap) = self.fresh_totals(&cfg, now, None);
        Ok(cap > 0.0 && usd >= cap)
    }

    /// `reserve`: başlatma payı ayır. Tavan (bugün + başkalarının payı) doluysa ya da harcama sayılamıyorsa ret.
    pub fn reserve(&self, session: &str, now: f64) -> Result<(), CostRefusal> {
        self.reserve_from(session, now, None)
    }

    fn reserve_from(
        &self,
        session: &str,
        now: f64,
        mut pass: Option<&mut ReadPass>,
    ) -> Result<(), CostRefusal> {
        let _gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        let cfg = self.config()?;
        let (usd, cap) = self.fresh_totals(&cfg, now, pass.as_deref_mut());
        if let Some(why) = cfg.cap_problem {
            return Err(CostRefusal::BadSettings(why.to_string()));
        }
        if cap <= 0.0 {
            drop_share(&self.reserve_db_path(), session);
            return Ok(());
        }
        if let Some(why) = ledger_problem_from(pass, now, &self.dirs, write_mult(&cfg)) {
            return Err(CostRefusal::Unverifiable(why));
        }
        match take_share(&self.reserve_db_path(), session, usd, cap, now) {
            Ok(Taken::Held) => Ok(()),
            Ok(Taken::Full(today_usd)) => Err(CostRefusal::CapExceeded {
                today_usd,
                cap_usd: cap,
            }),
            // sayılamayan pay "tavanın altında" DEĞİLDİR: kapalı yön
            Err(StoreError(_)) => Err(CostRefusal::Unverifiable(SHARE_STORE_PROBLEM.into())),
        }
    }

    /// `release`: başlatma başarısız oldu, payı hemen geri ver (en iyi çaba; yoksa TTL ile düşer).
    pub fn release(&self, session: &str) {
        drop_share(&self.reserve_db_path(), session);
    }

    /// Depoda payı duran oturumlar (süre dolumu uygulanmadan; depo yok ya da okunamıyorsa boş).
    pub fn reserved_sessions(&self) -> Vec<String> {
        let Ok(Some(con)) = connect_shares(&self.reserve_db_path(), false) else {
            return Vec::new();
        };
        let names = con
            .prepare("SELECT session FROM shares ORDER BY rowid")
            .and_then(|mut stmt| {
                stmt.query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()
            });
        names.unwrap_or_default()
    }

    /// `_claude_service_flags`in kapısı: `cap_exceeded` + `reserve`; iki adım günlükleri birlikte, dosya başına bir kez
    /// okur (`ucli_cost._one_read`).
    pub fn check_and_reserve_at(&self, session: &str, now: f64) -> Result<(), CostRefusal> {
        let cfg = self.config()?;
        let mut pass = ReadPass::default();
        let (usd, cap) = self.fresh_totals(&cfg, now, Some(&mut pass));
        if cap > 0.0 && usd >= cap {
            return Err(CostRefusal::CapExceeded {
                today_usd: usd,
                cap_usd: cap,
            });
        }
        self.reserve_from(session, now, Some(&mut pass))
    }
}

impl crate::real::probe::CostGate for CostLedger {
    fn check_and_reserve(&self, session: &str) -> Result<(), CostRefusal> {
        self.check_and_reserve_at(session, (self.clock)())
    }

    fn release(&self, session: &str) {
        CostLedger::release(self, session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn busy() -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            Some("database is locked".into()),
        )
    }

    /// Anlık kilit yeniden denenir, kalıcı kilit süre dolunca, başka hata hemen döner (Python
    /// `test_a_transient_lock_while_switching_to_wal_is_retried`).
    #[test]
    fn a_transient_lock_is_retried_and_a_lasting_one_gives_up() {
        let mut left = 3;
        let got = retry_locked(Duration::from_secs(5), || {
            if left > 0 {
                left -= 1;
                return Err(busy());
            }
            Ok(7)
        });
        assert_eq!((got.ok(), left), (Some(7), 0));
        let start = std::time::Instant::now();
        assert!(retry_locked(Duration::from_millis(200), || Err::<(), _>(busy())).is_err());
        assert!(
            start.elapsed() >= Duration::from_millis(200)
                && start.elapsed() < Duration::from_secs(3)
        );
        let mut calls = 0;
        let other = retry_locked(Duration::from_secs(5), || {
            calls += 1;
            Err::<(), _>(rusqlite::Error::InvalidQuery)
        });
        assert!(other.is_err() && calls == 1);
    }

    /// Kurulumu başkası bitirmişse kilidi alan ikinci kurucu hiçbir şey yazmaz (COMMIT yok: gözlemcinin `data_version`ı
    /// değişmez); kurulmamış depoda yazar, bilinmeyen sürümde ret (Python `test_a_finished_setup_is_not_rewritten`).
    #[test]
    fn a_finished_setup_is_not_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(RESERVE_DB);
        let observer = connect_shares(&path, true).unwrap().unwrap();
        let data_version = || {
            observer
                .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        let before = data_version();
        let late = connect_shares(&path, false).unwrap().unwrap();
        install_schema(&late).unwrap();
        assert_eq!(data_version(), before, "kurulu depoya yeniden yazıldı");
        assert!(late.is_autocommit(), "işlem açık kaldı");
        late.execute_batch("PRAGMA user_version = 7").unwrap();
        let Err(StoreError(why)) = install_schema(&late) else {
            panic!("bilinmeyen sürüm kabul edildi");
        };
        assert!(why.contains("bilinmeyen şema sürümü 7"), "{why}");
        assert!(late.is_autocommit());
        let fresh_dir = tempfile::tempdir().unwrap();
        let fresh = fresh_dir.path().join(RESERVE_DB);
        fs::File::create(&fresh).unwrap();
        let con = Connection::open(&fresh).unwrap();
        install_schema(&con).unwrap();
        let v: i64 = con
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, RESERVE_DB_VERSION);
    }

    /// Yeni depoyu aynı anda ilk kez açan defterler (gerçek SQLite, iş parçacığı başına ayrı bağlantı) kilit yüzünden
    /// reddedilmez. Bekleme 60 sn: yüklü diskte tek açanın `fsync`i 5 sn'yi aşıp (gözlem: 15/16 "WAL geçişi: database is
    /// locked (5.02s)", kilit kilitlenmesi DEĞİL) testi aralıklı düşürüyordu; burada sınanan şey kilit yarışıdır, gecikme değil.
    #[test]
    fn many_first_openers_of_a_new_store_all_get_in() {
        for _ in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(RESERVE_DB);
            let failed = Mutex::new(Vec::new());
            std::thread::scope(|s| {
                for _ in 0..16 {
                    s.spawn(|| {
                        let t = std::time::Instant::now();
                        if let Err(StoreError(why)) =
                            connect_shares_wait(&path, true, Duration::from_secs(60))
                        {
                            failed
                                .lock()
                                .unwrap()
                                .push(format!("{why} ({:?})", t.elapsed()));
                        }
                    });
                }
            });
            let failed = failed.into_inner().unwrap();
            assert!(
                failed.is_empty(),
                "{} / 16 açılış reddedildi: {failed:#?}",
                failed.len()
            );
        }
    }
}
