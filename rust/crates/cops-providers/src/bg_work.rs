//! Arka plan işi tespiti (`py/claudeops/bg_work.py`): ekran işaretleri ve transkriptte bildirimi gelmemiş iş. SAF
//! işlevler; dosya okuma (süreç kaydı kanıtı `session_record_status` dahil) `live` modülündedir.
//!
//! İki tarafta da beklenmeyen tipte bir satır (nesne olmayan belge, nesne olmayan `message`/`input`/`payload`/`item`,
//! anahtar olamayan kimlik) yalnız o satırı/bloğu atlatır.

use crate::pyfmt::{decimal_value, strip};
use crate::pyjson::Py;
use crate::usage::d_in;
use regex::Regex;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

pub const SCREEN_TAIL_LINES: usize = 14;
pub const TRANSCRIPT_TAIL_BYTES: u64 = 8 * 1024 * 1024;
/// Bildirimi hiç gelmemiş iş bu yaştan sonra sayılmaz (saniye).
pub const PENDING_MAX_AGE_SECONDS: f64 = 6.0 * 3600.0;

/// Saat dilimsiz zaman damgasının yorumlanışı.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// Sürecin yerel dilimi (Python `datetime.timestamp()`; yaz saati damganın tarihine göre).
    Local,
    /// Sabit UTC farkı, saniye (test saati).
    Fixed(i64),
}

/// Saat: Python `time.time()` ve saat dilimsiz zaman damgasının yorumlandığı dilim.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    pub now: f64,
    pub zone: Zone,
}

/// Python `\w` sınıfının içi: Python 3.10'un Unicode 13 tablosundan ([`crate::py_word::WORD`]); `regex`in `\p{L}\p{N}`
/// sınıfı daha yeni Unicode'da 9 917 kod noktasını fazladan harf sayıyordu (R-G6-5).
fn w_in() -> String {
    crate::py_word::WORD
        .iter()
        .map(|(a, b)| format!("\\x{{{a:X}}}-\\x{{{b:X}}}"))
        .collect()
}

/// Python `\s`: Unicode boşlukları ve U+001C..U+001F.
const S: &str = r"[\s\x1c-\x1f]";

/// `{W}` -> Python `\w` sınıfı, `{D}` -> Python `\d` sınıfı, `{S}` -> Python `\s` sınıfı. `re.I`nin `i` ↔ `İ`/`ı` eşlemesi desende açık yazılır.
///
/// Python'un geriye bakışı `(?<![..])` burada "satır başı ya da sınıf dışı bir karakter" olarak TÜKETİLİR, sondaki `\b`
/// ise eşleşmeden sonra elle bakılır: `regex` doğrusal zamanlıdır (geri izlemeli motor uzun satırda sınıra takılıp
/// sessizce "eşleşme yok" diyordu).
fn rx(pat: &str) -> Regex {
    let p = pat
        .replace("{W}", &w_in())
        .replace("{D}", &format!("[{}]", d_in()))
        .replace("{S}", S);
    Regex::new(&p).expect("sabit desen")
}

static COUNT: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"(?i)(?:^|[^{W}.])([1-9]{D}*) (?:background tasks?|shells?|agents?|mon[iİı]tors?)")
});
static WORD_CHAR: LazyLock<Regex> = LazyLock::new(|| rx(r"^[{W}]"));
static HINT: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)to manage|esc to [iİı]nterrupt|to v[iİı]ew|ctrl\+b"));
static WAIT: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"(?i)(?:^|[^{W}])wa[iİı]t[iİı]ng on (?:[iİı]ts own background work|[1-9]{D}* (?:shells?|agents?|background tasks?|mon[iİı]tors?))",
    )
});
static CODEX_BG: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)(?:^|[^{W}.])([1-9]{D}*) background term[iİı]nals? runn[iİı]ng"));
/// Alt satırdaki ajan görünümü ipucu (`← N agent`): boş oturumlarda da var, iş sayısı değil.
static NAV: LazyLock<Regex> = LazyLock::new(|| rx(r"(?i)←{S}*{D}+ agents?"));
static NOTIF_ID: LazyLock<Regex> = LazyLock::new(|| rx(r"<tool-use-id>([^<]+)</tool-use-id>"));
static TASK_ID: LazyLock<Regex> = LazyLock::new(|| rx(r"<task-id>([^<]+)</task-id>"));
static STATUS: LazyLock<Regex> = LazyLock::new(|| rx(r"<status>([^<]+)</status>"));
static RUNNING_ID: LazyLock<Regex> = LazyLock::new(|| rx(r"(?:^|[^{W}])ID: ([A-Za-z0-9]+)"));
const DONE_STATUSES: [&str; 6] = [
    "completed",
    "failed",
    "killed",
    "cancelled",
    "canceled",
    "stopped",
];
/// Araç çağrısı yalnız ileti kaydından (ya da türsüz satırdan); `api-request-blob` isteğin kopyasıdır.
const RECORD_TYPES: [&str; 2] = ["assistant", "user"];
/// Elle durdurulan iş için `<task-notification>` GELMEZ.
const STOP_TOOLS: [&str; 2] = ["TaskStop", "KillShell"];
const LINE_MARKS: [&str; 7] = [
    "run_in_background",
    "task-notification",
    "ackground",
    "\"is_error\"",
    "TaskStop",
    "KillShell",
    "Successfully",
];

/// `(text).rstrip("\n").split("\n")[-SCREEN_TAIL_LINES:]`.
fn screen_tail(text: &str) -> impl Iterator<Item = &str> {
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    let skip = lines.len().saturating_sub(SCREEN_TAIL_LINES);
    lines.into_iter().skip(skip)
}

/// Desenin her eşleşmesinin birinci grubu.
fn groups<'a>(re: &'a Regex, s: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    re.captures_iter(s)
        .filter_map(|c| c.get(1).map(|m| m.as_str()))
}

/// Satırın gezinme ipuçları (sözcük sınırıyla biten `NAV` eşleşmeleri) silinmiş hali.
fn without_nav(line: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut kept = 0;
    for m in NAV
        .find_iter(line)
        .filter(|m| !WORD_CHAR.is_match(&line[m.end()..]))
    {
        out.push_str(&line[kept..m.start()]);
        kept = m.end();
    }
    if kept == 0 {
        return Cow::Borrowed(line);
    }
    out.push_str(&line[kept..]);
    Cow::Owned(out)
}

/// Satırdaki iş sayıları (sözcüğün hemen ardından harf/rakam gelmeyen eşleşmeler).
fn counts(line: &str) -> impl Iterator<Item = &str> {
    COUNT
        .captures_iter(line)
        .filter(|c| {
            c.get(0)
                .is_some_and(|m| !WORD_CHAR.is_match(&line[m.end()..]))
        })
        .filter_map(|c| c.get(1).map(|m| m.as_str()))
}

/// `int()` (Unicode ondalık rakamlar); `u64`e sığmayan değer `u64::MAX`.
fn count_value(digits: &str) -> u64 {
    digits
        .chars()
        .filter_map(decimal_value)
        .fold(0u64, |acc, d| {
            acc.saturating_mul(10).saturating_add(u64::from(d))
        })
}

fn sum_counts<'a>(found: impl Iterator<Item = &'a str>) -> u64 {
    found.fold(0u64, |acc, g| acc.saturating_add(count_value(g)))
}

/// TBD#442 (a): tur bitmiş, yalnız kabuk/Monitor bu kadar süredir açıksa yönerge yine gider (`bg_work.SHELL_ONLY_DIRECTIVE_SECONDS`).
pub const SHELL_ONLY_DIRECTIVE_SECONDS: f64 = 1800.0;

/// Ekrandaki arka plan işi sayısı (alt durum satırındaki N'lerin toplamı; yalnız "waiting on" görünürse en az 1).
pub fn screen_bg_count(text: &str) -> u64 {
    let mut total = 0u64;
    let mut waiting = false;
    for line in screen_tail(text) {
        waiting |= WAIT.is_match(line);
        if HINT.is_match(line) {
            total = total.saturating_add(sum_counts(counts(&without_nav(line))));
        }
    }
    if total > 0 || waiting {
        total.max(1)
    } else {
        0
    }
}

/// ANSI'si ayıklanmış ekranda arka plan işi göstergesi var mı.
pub fn screen_bg_work(text: &str) -> bool {
    screen_tail(text).any(|line| {
        WAIT.is_match(line) || (counts(&without_nav(line)).next().is_some() && HINT.is_match(line))
    })
}

/// codex alt durum satırı: `N background terminal(s) running`.
pub fn codex_screen_count(text: &str) -> u64 {
    screen_tail(text).fold(0u64, |acc, line| {
        acc.saturating_add(sum_counts(groups(&CODEX_BG, line)))
    })
}

/// Python'da sözlük/küme anahtarı olabilen kimlik (`True == 1 == 1.0`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Str(String),
    Num(String),
}

fn key(v: &Py) -> Option<Key> {
    match v {
        Py::Str(s) => Some(Key::Str(s.clone())),
        Py::Bool(b) => Some(Key::Num(u8::from(*b).to_string())),
        Py::Int(i) => Some(Key::Num(i.to_string())),
        Py::BigInt(s) => Some(Key::Num(s.clone())),
        Py::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e18 => {
            Some(Key::Num((*f as i64).to_string()))
        }
        // Python `float == int` tam değerle karşılaştırır: tam sayılı büyük kayan nokta kesin ondalık dökümüyle (R-G6-3)
        Py::Float(f) if f.fract() == 0.0 => Some(Key::Num(format!("{f:.0}"))),
        Py::Float(f) => Some(Key::Num(f.to_string())),
        Py::Null | Py::Array(_) | Py::Object(_) => None,
    }
}

/// `(v or {})`: falsy değer boş sözlük, truthy ama sözlük olmayan değer None (satır/blok atlanır).
fn dict_or_empty(v: Option<&Py>) -> Option<&Py> {
    static EMPTY: Py = Py::Object(Vec::new());
    match v {
        Some(v) if v.truthy() => v.is_object().then_some(v),
        _ => Some(&EMPTY),
    }
}

/// Araç sonucunun metni: listede yalnız metin blokları, gerçek satır sonlarıyla; diğer biçimlerde `str()`.
fn result_text(content: &Py) -> String {
    match content {
        Py::Array(blocks) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Py::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Py::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.py_str(),
    }
}

/// Kayıttaki iş bildirimi metni. Boşta gelen bildirim `user` metni; tur ortasında gelen `queue-operation` ya da
/// `attachment` (`commandMode=task-notification`) kaydıdır. Kuyruktaki kullanıcı yazısı bildirimi alıntılarsa sayılmaz.
fn notification_text<'a>(o: &'a Py, message: &'a Py) -> Option<&'a str> {
    if o.get("type").and_then(Py::as_str) == Some("queue-operation") {
        return o
            .get("content")
            .and_then(Py::as_str)
            .filter(|c| c.starts_with("<task-notification>"));
    }
    if let Some(a) = o.get("attachment").filter(|a| a.is_object()) {
        return a
            .get("prompt")
            .and_then(Py::as_str)
            // Python `if note:`: boş bildirim "bildirim yok" sayılır, kayıt araç çağrısı olarak taranır (R-G6-1)
            .filter(|c| !c.is_empty())
            .filter(|_| a.get("commandMode").and_then(Py::as_str) == Some("task-notification"));
    }
    message
        .get("content")
        .and_then(Py::as_str)
        .filter(|c| c.contains("<task-notification>"))
}

/// Transkript satırlarında bildirimi gelmemiş `run_in_background` işi var mı.
pub fn transcript_pending<'a>(lines: impl IntoIterator<Item = &'a str>, clock: Clock) -> bool {
    // tool_use_id -> (epoch, task_id)
    let mut pending: HashMap<Key, (f64, Option<String>)> = HashMap::new();
    let mut done_use: HashSet<Key> = HashSet::new();
    let mut done_task: HashSet<String> = HashSet::new();
    // durdurma çağrısı tool_use_id -> hedef task_id
    let mut stops: HashMap<Key, String> = HashMap::new();
    for line in lines {
        if !LINE_MARKS.iter().any(|m| line.contains(m)) {
            continue;
        }
        let Some(o) = Py::parse(line).filter(Py::is_object) else {
            continue;
        };
        let Some(message) = dict_or_empty(o.get("message")) else {
            continue;
        };
        let ts = o.get("timestamp").and_then(|v| iso_epoch(v, clock.zone));
        if let Some(note) = notification_text(&o, message) {
            let done = groups(&STATUS, note)
                .next()
                .is_some_and(|s| DONE_STATUSES.contains(&strip(s).to_lowercase().as_str()));
            if done {
                done_use.extend(groups(&NOTIF_ID, note).map(|s| Key::Str(s.to_string())));
                done_task.extend(groups(&TASK_ID, note).map(str::to_string));
            }
            continue;
        }
        let message_record = match o.get("type") {
            None | Some(Py::Null) => true,
            Some(kind) => kind.as_str().is_some_and(|k| RECORD_TYPES.contains(&k)),
        };
        if !message_record {
            continue;
        }
        let Some(Py::Array(blocks)) = message.get("content") else {
            continue;
        };
        for b in blocks.iter().filter(|b| b.is_object()) {
            match b.get("type").and_then(Py::as_str) {
                Some("tool_use") => {
                    let Some(k) = b.get("id").filter(|v| v.truthy()).and_then(key) else {
                        continue;
                    };
                    let input = b.get("input").filter(|i| i.is_object());
                    let field = |name| input.and_then(|i| i.get(name));
                    let stop = b
                        .get("name")
                        .and_then(Py::as_str)
                        .is_some_and(|n| STOP_TOOLS.contains(&n));
                    if stop {
                        let target = field("task_id")
                            .filter(|v| v.truthy())
                            .or_else(|| field("shell_id").filter(|v| v.truthy()))
                            .map(Py::py_str);
                        stops.insert(k, target.unwrap_or_default());
                    } else if field("run_in_background") == Some(&Py::Bool(true)) {
                        let at = ts.filter(|t| *t != 0.0).unwrap_or(clock.now);
                        pending.insert(k, (at, None));
                    }
                }
                Some("tool_result") => {
                    let Some(k) = b.get("tool_use_id").and_then(key) else {
                        continue;
                    };
                    let failed = b.get("is_error") == Some(&Py::Bool(true));
                    if let Some(target) = stops.remove(&k) {
                        if !target.is_empty() && !failed {
                            done_task.insert(target);
                        }
                        continue;
                    }
                    if !pending.contains_key(&k) {
                        continue;
                    }
                    if failed {
                        // çağrı reddedildi/düştü: iş hiç başlamadı, bildirim de gelmeyecek
                        pending.remove(&k);
                        continue;
                    }
                    let text: String = result_text(b.get("content").unwrap_or(&Py::Null))
                        .chars()
                        .take(400)
                        .collect();
                    let task = groups(&RUNNING_ID, &text).next().map(str::to_string);
                    if let (Some(task), Some(slot)) = (task, pending.get_mut(&k)) {
                        slot.1 = Some(task);
                    }
                }
                _ => {}
            }
        }
    }
    pending.iter().any(|(id, (at, task))| {
        !done_use.contains(id)
            && !task.as_ref().is_some_and(|t| done_task.contains(t))
            && fresh(clock.now, *at)
    })
}

/// Başlangıç `PENDING_MAX_AGE_SECONDS` içinde mi; iki YÖNDE: gelecek tarihli damga (saatin geri sıçraması, bozuk damga)
/// da sınırı aşınca sayılmaz, yoksa bildirimi gelmeyen iş saat o ana yetişene dek "meşgul" kalıyordu (R-G6-6).
fn fresh(now: f64, at: f64) -> bool {
    (now - at).abs() < PENDING_MAX_AGE_SECONDS
}

/// codex rollout: `SubAgentActivity` `started` olup aynı `agent_thread_id` için bitiş gelmemiş ajan sayısı.
pub fn codex_subagents_pending<'a>(lines: impl IntoIterator<Item = &'a str>, clock: Clock) -> u64 {
    let mut started: HashMap<String, f64> = HashMap::new();
    let mut done: HashSet<String> = HashSet::new();
    for line in lines {
        if !line.contains("SubAgentActivity") {
            continue;
        }
        let Some(o) = Py::parse(line).filter(Py::is_object) else {
            continue;
        };
        let Some(item) = dict_or_empty(o.get("payload")).and_then(|p| dict_or_empty(p.get("item")))
        else {
            continue;
        };
        if item.get("type").and_then(Py::as_str) != Some("SubAgentActivity") {
            continue;
        }
        let Some(agent) = item
            .get("agent_thread_id")
            .filter(|v| v.truthy())
            .map(Py::py_str)
        else {
            continue;
        };
        match item.get("kind").and_then(Py::as_str) {
            Some("started") => {
                let at = o
                    .get("timestamp")
                    .and_then(|v| iso_epoch(v, clock.zone))
                    .filter(|t| *t != 0.0);
                started.insert(agent, at.unwrap_or(clock.now));
            }
            Some("completed" | "failed" | "cancelled" | "canceled" | "closed") => {
                done.insert(agent);
            }
            _ => {}
        }
    }
    started
        .iter()
        .filter(|(a, at)| !done.contains(*a) && fresh(clock.now, **at))
        .count() as u64
}

/// Dosya kuyruğu baytlarının satırları (`decode("utf-8", "replace").split("\n")`).
pub fn decode_lines(data: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(data)
        .split('\n')
        .map(str::to_string)
        .collect()
}

// ---------------------------------------------------------------------------------------------- zaman damgası

/// `datetime.fromisoformat(v.replace("Z", "+00:00")).timestamp()` (Python 3.10 sözdizimi); dize değilse ya da
/// ayrıştırılamazsa None. Saat dilimsiz damga `zone` ile yorumlanır.
pub fn iso_epoch(v: &Py, zone: Zone) -> Option<f64> {
    let s = v.as_str()?.replace('Z', "+00:00");
    let b = s.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let year = digits(&b[0..4])?;
    let month = digits(&b[5..7])?;
    let day = digits(&b[8..10])?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + i64::from(leap),
        _ => return None,
    };
    if year < 1 || day < 1 || day > days_in_month {
        return None;
    }
    let day_seconds = days_from_civil(year, month, day) * 86_400;
    let (mut seconds, mut micro, mut offset_micro) = (day_seconds, 0i64, None);
    if b.len() > 10 {
        // 10. konumda tek bir ayraç karakteri (herhangi bir kod noktası)
        let sep = s.get(10..)?.chars().next()?.len_utf8();
        let time = &b[10 + sep..];
        let zone_at = time.iter().position(|c| matches!(c, b'+' | b'-'));
        let (clock_part, zone) = match zone_at {
            Some(i) => (&time[..i], Some(&time[i..])),
            None => (time, None),
        };
        // saat dilimi izliyorsa saat kısmının sonundaki tek artık karakter Python'da kabul edilir
        let (t, trailing) = hms(clock_part, zone.map(|z| z[0]))?;
        if (trailing && zone.is_none()) || t[0] > 23 || t[1] > 59 || t[2] > 59 {
            return None;
        }
        seconds += t[0] * 3600 + t[1] * 60 + t[2];
        micro = t[3];
        if let Some(zone) = zone {
            if ![6, 9, 16].contains(&zone.len()) {
                return None;
            }
            let sign = if zone[0] == b'-' { -1 } else { 1 };
            let (z, trailing) = hms(&zone[1..], None)?;
            let whole = z[0] * 3600 + z[1] * 60 + z[2];
            let off = sign * (whole * 1_000_000 + if whole == 0 { 0 } else { z[3] });
            if trailing || off.abs() >= 86_400_000_000 {
                return None;
            }
            offset_micro = Some(off);
        }
    }
    // Python: dilimli damga mikro saniye farkı / 1e6, dilimsiz damga tam saniye + mikro / 1e6
    Some(match offset_micro {
        Some(off) => (seconds * 1_000_000 + micro - off) as f64 / 1e6,
        None => naive_epoch(seconds, zone)? as f64 + micro as f64 / 1e6,
    })
}

const MIN_SECS: i64 = -62_135_596_800; // 0001-01-01T00:00:00
const MAX_SECS: i64 = 253_402_300_799; // 9999-12-31T23:59:59

/// Dilimsiz duvar saati (1970'ten saniye) -> epoch. CPython `local_to_seconds` yerel saati `t + fark` ve `t - 1 gün`
/// noktalarında da yoklar; 1-9999 dışına taşan yoklama `ValueError` (yıl 1'in ilk günü, 9999'un son saatleri), Python
/// `_epoch` None döner (R-G6-2).
fn naive_epoch(t: i64, zone: Zone) -> Option<i64> {
    match zone {
        Zone::Fixed(offset) => {
            (t - 86_400 >= MIN_SECS && t + offset <= MAX_SECS).then(|| t - offset)
        }
        Zone::Local => local_to_epoch(t, local_wall),
    }
}

/// CPython 3.10 `local_to_seconds` (`fold=0`): `wall(u) == t` çözümü. Geri alınan saatte (iki çözüm) erken olan,
/// atlanan saatte (çözüm yok) geçişten önceki farkla bulunan an.
fn local_to_epoch(t: i64, wall: impl Fn(i64) -> Option<i64>) -> Option<i64> {
    let a = wall(t)? - t;
    let u1 = t - a;
    let t1 = wall(u1)?;
    let b = if t1 == t {
        let probe = u1 - 86_400;
        let b = wall(probe)? - probe;
        if a == b {
            return Some(u1);
        }
        b
    } else {
        t1 - u1
    };
    let u2 = t - b;
    let t2 = wall(u2)?;
    Some(if t2 == t {
        u2
    } else if t1 == t {
        u1
    } else {
        u1.max(u2)
    })
}

/// `u` anının yerel duvar saati (1970'ten saniye); 1-9999 dışı ya da `localtime_r` hatası None.
fn local_wall(u: i64) -> Option<i64> {
    let time = libc::time_t::try_from(u).ok()?;
    // SAFETY: `tm` düz C yapısıdır, sıfır geçerli bir başlangıçtır; iki işaretçi de çağrı boyunca yaşar.
    let mut out: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: geçerli girdi ve çıktı işaretçileri.
    if unsafe { libc::localtime_r(&time, &mut out) }.is_null() {
        return None;
    }
    let wall = u.checked_add(out.tm_gmtoff)?;
    (MIN_SECS..=MAX_SECS).contains(&wall).then_some(wall)
}

fn digits(b: &[u8]) -> Option<i64> {
    b.iter().try_fold(0i64, |acc, c| {
        c.is_ascii_digit().then(|| acc * 10 + i64::from(c - b'0'))
    })
}

/// CPython 3.10 `parse_hh_mm_ss_ff`: `([saat, dk, sn, mikro], artık karakter var mı)`. `end` kısmı izleyen bayt
/// (saat dilimi işareti); dize sonu None. `.` herhangi bir alandan sonra kesir başlatır, saniyeden sonraki `:` de.
fn hms(b: &[u8], end: Option<u8>) -> Option<([i64; 4], bool)> {
    let mut v = [0i64; 4];
    let mut at = 0;
    for slot in 0..3 {
        v[slot] = digits(b.get(at..at + 2)?)?;
        at += 2;
        let c = b.get(at).copied().or(end);
        at += 1;
        if at >= b.len() {
            return Some((v, c.is_some()));
        }
        match c {
            Some(b':') => {}
            Some(b'.') => break,
            _ => return None,
        }
    }
    let fraction = b.get(at..)?;
    v[3] = match fraction.len() {
        3 => digits(fraction)? * 1000,
        6 => digits(fraction)?,
        _ => return None,
    };
    Some((v, false))
}

/// 1970-01-01'den gün sayısı (proleptik Gregoryen).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_forms() {
        let at = |s: &str| iso_epoch(&Py::Str(s.into()), Zone::Fixed(3 * 3600));
        assert_eq!(at("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(at("1970-01-01T03:00:00"), Some(0.0));
        assert_eq!(at("1970-01-02"), Some(86_400.0 - 10_800.0));
        assert_eq!(at("2026-11-23T10:00:00.250+00:00"), Some(1_795_428_000.25));
        for bad in [
            "",
            "2026-11-23T",
            "2026-13-01",
            "2026-02-29",
            "2026-11-23T10:00:00.1Z",
            "ğğğğğğğğğğğ",
            "2026-11-23ğ",
        ] {
            assert_eq!(at(bad), None, "{bad}");
        }
    }

    #[test]
    fn very_long_screen_line_is_still_scanned() {
        // geri izlemeli motor bu uzunlukta sınıra takılıp sessizce 0 sayıyordu
        let line = "x ".repeat(2_000_000);
        assert_eq!(screen_bg_count(&format!("{line}2 shells · to manage")), 2);
        assert_eq!(screen_bg_count(&format!("{line}waiting on 1 shell")), 1);
        assert_eq!(
            codex_screen_count(&format!("{line}3 background terminals running")),
            3
        );
        assert!(screen_bg_work(&format!("{line}waiting on 1 shell")));
    }

    /// Her bayt konumunda kesilmiş ve bir baytı değiştirilmiş girdi: panik yok.
    #[test]
    fn truncated_and_mutated_input_never_panics() {
        let seed = "{\"timestamp\":\"2026-11-23ğ10:00:00.123+03:00\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"t\",\"input\":{\"run_in_background\":true}},-1.5e+3,NaN,\"\\ud83d\\ude00 background 🙂 SubAgentActivity\"]}}";
        let clock = Clock {
            now: 0.0,
            zone: Zone::Fixed(0),
        };
        let mut variants: Vec<String> = Vec::new();
        for (at, _) in seed.char_indices() {
            variants.push(seed[..at].to_string());
            variants.push(seed[at..].to_string());
            for c in ['"', '\\', '{', '[', '-', 'u', 'ğ', '\u{0}'] {
                variants.push(format!("{}{c}{}", &seed[..at], &seed[at..]));
            }
        }
        for v in &variants {
            let _ = Py::parse(v).map(|p| (p.py_repr(), p.dumps()));
            let _ = iso_epoch(&Py::Str(v.clone()), Zone::Fixed(0));
            let _ = transcript_pending([v.as_str()], clock);
            let _ = codex_subagents_pending([v.as_str()], clock);
            let _ = (screen_bg_count(v), screen_bg_work(v), codex_screen_count(v));
        }
        let stamp = "2026-11-23T10:00:00.123456+03:00:00.000001";
        for at in 0..=stamp.len() {
            for c in ["", "ğ", ":", "+", ".", "9"] {
                let _ = iso_epoch(
                    &Py::Str(format!("{}{c}{}", &stamp[..at], &stamp[at..])),
                    Zone::Fixed(0),
                );
                let _ = iso_epoch(&Py::Str(format!("{}{c}", &stamp[..at])), Zone::Fixed(0));
            }
        }
        let deep = "[".repeat(100_000);
        assert_eq!(Py::parse(&deep), None);
    }
}
