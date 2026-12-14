//! Koşu çıktısı metin yardımcıları (Python `web_review.py`): kullanım olayları, cevap metni çıkarma, kurtarıcılar, hata
//! günlüğü, `.io.jsonl`/akış yolları. Saf işlevler ve deterministik dosya G/Ç; süreç/ağ YOK (docs/rs-c9.md D3).
use crate::iolog::IoLog;
use cops_review_core::limits::is_short_banner;
use cops_review_core::paths::{draft_path, error_path, finding_paths, partial_path};
use cops_review_core::py;
use cops_review_core::redact::redact_secrets;
use cops_review_core::targets::UCLI_MODES;
use cops_state::fsutil::atomic_write_text;
use cops_state::json::{Json, Map};
use cops_state::pycompat::{is_alnum_str, is_re_digit};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

pub const IO_SUFFIX: &str = ".io.jsonl";
/// Hata günlüğünde stdout/stderr kuyruğu (her biri; Python karakter sayar).
pub const ERROR_LOG_KEEP: usize = 16 * 1024;
/// `_tail` üst sınırı (karakter).
pub const STDERR_KEEP: usize = 300;

/// Python'da yakalanmadan yukarı çıkan istisna (ör. `float("abc")` ValueError): çağıran `_execute`in dış `except`ine düşer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PyException(pub String);

fn stem(md: &str) -> &str {
    md.strip_suffix(".md").unwrap_or(md)
}

pub fn io_path_for(md_path: &str) -> String {
    format!("{}{IO_SUFFIX}", stem(md_path))
}

/// (`.stdout`, `.stderr`, `.rc`).
pub fn stream_paths(md_path: &str) -> (String, String, String) {
    let b = stem(md_path);
    (
        format!("{b}.stdout"),
        format!("{b}.stderr"),
        format!("{b}.rc"),
    )
}

/// Python `re.I`nin `İ`/`ı` ~ `i` eşitliği (Rust `(?i)` bunları eşitlemez).
fn ci(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains(['İ', 'ı']) {
        s.replace(['İ', 'ı'], "i").into()
    } else {
        s.into()
    }
}

// ── JSON sonuç/kullanım ───────────────────────────────────────────────────────

/// `claude -p --output-format json` çıktısındaki `type: result` nesnesi (tek nesne ya da dizinin SON result'ı).
pub fn claude_result(stdout: &str) -> Option<Map> {
    let val = Json::parse(stdout).ok()?;
    let val = match val {
        Json::Array(a) => a.into_iter().rev().find(|v| {
            v.as_object()
                .and_then(|m| m.get("type"))
                .and_then(Json::as_str)
                == Some("result")
        })?,
        other => other,
    };
    match val {
        Json::Object(m) if m.contains_key("result") || m.contains_key("usage") => Some(m),
        _ => None,
    }
}

fn big(n: i128) -> Json {
    i64::try_from(n).map_or_else(|_| Json::BigInt(n.to_string()), Json::Int)
}

/// `num(k)`: bool OLMAYAN, `>= 0` sayı -> `int(v)`; yoksa 0.
fn usage_num(u: &Map, k: &str) -> i128 {
    match u.get(k) {
        Some(Json::Int(i)) if *i >= 0 => i128::from(*i),
        Some(Json::BigInt(t)) => t.parse::<i128>().unwrap_or(0).max(0),
        Some(Json::Float(f)) if *f >= 0.0 && f.is_finite() => *f as i128,
        _ => 0,
    }
}

/// Python `float(x)` (yalnız JSON değerleri): sayı, bool, sayısal dize; başka (liste, nesne, bozuk dize) istisna.
fn py_float(v: &Json) -> Result<f64, PyException> {
    match v {
        Json::Int(i) => Ok(*i as f64),
        Json::BigInt(t) => Ok(t.parse::<f64>().unwrap_or(f64::INFINITY)),
        Json::Float(f) => Ok(*f),
        Json::Bool(b) => Ok(f64::from(u8::from(*b))),
        Json::Str(s) => py::float_str(s).ok_or_else(|| {
            PyException(format!(
                "ValueError: could not convert string to float: {}",
                py::repr(v)
            ))
        }),
        _ => Err(PyException("TypeError: float() argument".into())),
    }
}

/// claude JSON sonucundan `review usage`un okuduğu tek `request` olayı (yalnız SAYILAR); sayı yoksa `None`.
pub fn claude_usage_event(stdout: &str) -> Result<Option<Json>, PyException> {
    let Some(res) = claude_result(stdout) else {
        return Ok(None);
    };
    let u = match res.get("usage") {
        Some(Json::Object(u)) if !u.is_empty() => u,
        _ => return Ok(None),
    };
    let cached = usage_num(u, "cache_read_input_tokens");
    let prompt =
        usage_num(u, "input_tokens") + cached + usage_num(u, "cache_creation_input_tokens");
    let mut usage = Map::new();
    usage.insert("prompt_tokens".into(), big(prompt));
    usage.insert(
        "completion_tokens".into(),
        big(usage_num(u, "output_tokens")),
    );
    usage.insert("cached_tokens".into(), big(cached));
    let dur = match res.get("duration_ms") {
        Some(v) if v.truthy() => py_float(v)?,
        _ => 0.0,
    };
    let mut ev = Map::new();
    ev.insert("event".into(), "request".into());
    ev.insert("usage".into(), Json::Object(usage));
    ev.insert(
        "seconds".into(),
        Json::Float(cops_review_core::store::round_to(dur / 1000.0, 1)),
    );
    if let Some(c @ (Json::Int(_) | Json::BigInt(_) | Json::Float(_))) = res.get("total_cost_usd") {
        ev.insert("cost_usd".into(), Json::Float(py_float(c)?));
    }
    Ok(Some(Json::Object(ev)))
}

/// codex stderr'indeki SON `tokens used` + sayı (yalnız TOPLAM). Yoksa `None`.
pub fn codex_usage_event(stderr: &str) -> Option<Json> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)tokens used[{S}]*[:\n][{S}]*([0-9][0-9.,]*)",
            S = py::S
        ))
        .unwrap()
    });
    let last = RE.captures_iter(stderr).last()?;
    let digits: String = last[1].chars().filter(|c| *c != '.' && *c != ',').collect();
    if digits.is_empty() {
        return None;
    }
    let trimmed = digits.trim_start_matches('0');
    let total = match trimmed.parse::<i64>() {
        Ok(n) => Json::Int(n),
        Err(_) if trimmed.is_empty() => Json::Int(0),
        Err(_) => Json::BigInt(trimmed.to_string()),
    };
    let mut usage = Map::new();
    usage.insert("total_tokens".into(), total);
    let mut ev = Map::new();
    ev.insert("event".into(), "request".into());
    ev.insert("usage".into(), Json::Object(usage));
    Some(Json::Object(ev))
}

/// `json.dumps(olay) + "\n"` (`<ts>.usage.jsonl` satırı).
pub fn usage_line(ev: &Json) -> String {
    format!("{}\n", ev.to_compact())
}

// ── rapor başlığı ─────────────────────────────────────────────────────────────

/// `_REPORT_HEAD_RE.search`: `^(?:## R-\d+ \||\s*BULGU YOK\b)` (MULTILINE). `^` yalnız `\n` sonrasında; `\s*` satır sonu aşar.
pub fn report_head(text: &str) -> bool {
    let b = text.as_bytes();
    let mut starts = vec![0usize];
    starts.extend(
        b.iter()
            .enumerate()
            .filter(|(_, c)| **c == b'\n')
            .map(|(i, _)| i + 1),
    );
    starts.into_iter().any(|p| head_at(&text[p..]))
}

fn head_at(s: &str) -> bool {
    if let Some(r) = s.strip_prefix("## R-") {
        let n = r
            .chars()
            .take_while(|c| is_re_digit(*c))
            .map(char::len_utf8)
            .sum::<usize>();
        if n > 0 && r[n..].starts_with(" |") {
            return true;
        }
    }
    let Some(r) = py::lstrip(s).strip_prefix("BULGU YOK") else {
        return false;
    };
    // `\b`: önceki karakter harf (K) ve sonraki karakter sözcük karakteri DEĞİLSE sınır var
    !r.chars()
        .next()
        .is_some_and(|c| c == '_' || is_alnum_str(c.encode_utf8(&mut [0; 4])))
}

/// `_report_tail`: SON `## R-1 | P# |` başlığından itibaren kısım; yoksa son satır tam "bulgu yok" ise o; yoksa "".
pub fn report_tail(txt: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?m)^#{{2,4}}[{S}]*R-1[{S}]*\|[{S}]*P[123][{S}]*\|",
            S = py::S
        ))
        .unwrap()
    });
    if let Some(m) = RE.find_iter(txt).last() {
        return py::strip(&txt[m.start()..]).to_string();
    }
    let last = py::splitlines(txt)
        .into_iter()
        .map(py::strip)
        .rfind(|l| !l.is_empty());
    if let Some(l) = last {
        static NONE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)^(?:bulgu yok|no findings)\.?$").unwrap());
        if NONE.is_match(&ci(l)) {
            return l.to_string();
        }
    }
    String::new()
}

// ── cevap metni ───────────────────────────────────────────────────────────────

/// `_extract_text`: (metin, hata).
pub fn extract_text(mode: &str, stdout: &str) -> (String, String) {
    if mode == "claude" {
        let Some(res) = claude_result(stdout) else {
            return (stdout.to_string(), String::new());
        };
        let txt = res.get("result");
        let txt_s = txt.and_then(Json::as_str);
        if res.get("is_error").is_some_and(Json::truthy) {
            let err = match txt {
                Some(v) if txt_s.is_some_and(|s| !s.is_empty()) => py::to_str(v),
                _ => "claude is_error".to_string(),
            };
            let body = txt_s.filter(|s| report_head(s)).unwrap_or("");
            return (body.to_string(), err);
        }
        return (txt_s.unwrap_or("").to_string(), String::new());
    }
    if !UCLI_MODES.contains(&mode) {
        return (stdout.to_string(), String::new());
    }
    match Json::parse(stdout) {
        Ok(Json::Object(m)) => {
            if m.get("error").is_some_and(Json::truthy) {
                return (String::new(), py::to_str(&m["error"]));
            }
            (py::str_or_empty(m.get("answer")), String::new())
        }
        _ => (stdout.to_string(), String::new()),
    }
}

/// `_partial_turn_text`: ucli başarısız tek-atımlık chat'te `partial_turn` (yoksa "").
pub fn partial_turn_text(stdout: &str) -> String {
    let Ok(Json::Object(m)) = Json::parse(stdout) else {
        return String::new();
    };
    let pt = match m.get("partial_turn") {
        Some(Json::Object(p)) => ["assistant_text", "answer", "text"]
            .iter()
            .filter_map(|k| p.get(*k))
            .find(|v| v.truthy())
            .or_else(|| p.get("text")),
        other => other,
    };
    pt.and_then(Json::as_str).unwrap_or("").to_string()
}

// ── hata metni ────────────────────────────────────────────────────────────────

/// `_tail`: maskele, son `STDERR_KEEP` karakter.
pub fn tail(s: &str, learned: &[String]) -> String {
    let r = redact_secrets(py::strip(s), learned);
    py::tail(&r, STDERR_KEEP).to_string()
}

/// `_error_text`: `jerr` esas; yoksa stderr yalnız KISA mesajsa.
pub fn error_text(jerr: &str, err: &str) -> String {
    if !jerr.is_empty() {
        jerr.to_string()
    } else if is_short_banner(err) {
        err.to_string()
    } else {
        String::new()
    }
}

/// `_provider_failure`: hata sağlayıcıdan/ağdan mı.
pub fn provider_failure(jerr: &str, err: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)\b(?:429 Too Many Requests|500 Internal Server Error|502 Bad Gateway|503 Service Unavailable|504 Gateway Time-?out)\b",
            r"|returned HTTP (?:429|5\d\d)\b|\(HTTP 429\)",
            r"|model_capacity_exhausted|rate_limit_error|overloaded_error|fair_share_limit_exceeded|concurrency_limit_exceeded",
            r"|before any request reached the server"
        ))
        .unwrap()
    });
    RE.is_match(&ci(&error_text(jerr, err)))
}

/// `_UCLI_CAPACITY_NOTICE_RE.findall(err)`: ucli'nin stderr'e yazdığı sıkışıklık satırları.
pub fn ucli_capacity_notices(err: &str) -> Vec<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^UnifiedCLI: model endpoint (?:returned HTTP (?:429|503)\b|rate-limited \(HTTP 429\)).*$").unwrap()
    });
    RE.find_iter(err).map(|m| m.as_str().to_string()).collect()
}

// ── dosya G/Ç ─────────────────────────────────────────────────────────────────

/// Python `open(fp, encoding="utf-8", errors="replace").read()`: evrensel satır sonu (`\r\n`, `\r` -> `\n`).
fn read_universal(fp: &str) -> std::io::Result<String> {
    let raw = std::fs::read(fp)?;
    let s = String::from_utf8_lossy(&raw);
    Ok(if s.contains('\r') {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        s.into_owned()
    })
}

fn is_symlink(p: &str) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// `_read_text`: ikili okuma, `replace` kodlama; okunamazsa "".
pub fn read_text(fp: &str) -> String {
    std::fs::read(fp).map_or_else(
        |_| String::new(),
        |b| String::from_utf8_lossy(&b).into_owned(),
    )
}

/// `_remove_streams`: ham `.stdout/.stderr/.rc` dosyaları.
pub fn remove_streams(md_path: &str) {
    let (a, b, c) = stream_paths(md_path);
    for fp in [a, b, c] {
        let _ = std::fs::remove_file(fp);
    }
}

/// `_write_report`: 0600, atomik.
pub fn write_report(path: &str, text: &str) -> std::io::Result<()> {
    atomic_write_text(Path::new(path), text, Some(0o600))
}

/// `_recover_partial`: `--partial-file` içindeki `assistant_text` (rapor başlığı yoksa ""). Dosya maskeli yeniden yazılır.
pub fn recover_partial(path: &str, learned: &[String]) -> String {
    let pp = partial_path(path);
    if is_symlink(&pp) {
        return String::new();
    }
    let Ok(raw) = read_universal(&pp) else {
        return String::new();
    };
    let Ok(val) = Json::parse(&raw) else {
        return String::new();
    };
    let red = redact_secrets(&raw, learned);
    let _ = atomic_write_text(Path::new(&pp), &red, Some(0o600));
    let text = match val.get("assistant_text") {
        Some(Json::Str(t)) => redact_secrets(t, learned),
        _ => String::new(),
    };
    if report_head(&text) {
        text
    } else {
        String::new()
    }
}

/// `_recover_findings`: `<ts>.fNN.md` bulgu dosyaları maskeli yeniden yazılır; birleşimi ("" = yok).
pub fn recover_findings(path: &str, learned: &[String]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for fp in finding_paths(path) {
        let Ok(raw) = read_universal(&fp) else {
            continue;
        };
        let red = redact_secrets(&raw, learned);
        let _ = atomic_write_text(Path::new(&fp), &red, None);
        if !py::strip(&red).is_empty() {
            parts.push(py::strip(&red).to_string());
        }
    }
    parts.join("\n\n")
}

/// `_recover_draft`: (metin, taslaktan_mı).
pub fn recover_draft(path: &str, text: &str, learned: &[String]) -> (String, bool) {
    let found = recover_findings(path, learned);
    let dp = draft_path(path);
    let raw = if is_symlink(&dp) {
        None
    } else {
        read_universal(&dp).ok()
    };
    let blank = |s: &str| py::strip(s).is_empty();
    let Some(raw) = raw else {
        if !blank(text) && report_head(text) {
            return (text.to_string(), false);
        }
        return if blank(&found) {
            (text.to_string(), false)
        } else {
            (found, true)
        };
    };
    let mut red = redact_secrets(&raw, learned);
    if !report_head(&red) && !blank(&found) {
        red = found;
    }
    let _ = atomic_write_text(Path::new(&dp), &red, None);
    if !blank(text) && report_head(text) {
        return (text.to_string(), false);
    }
    if report_head(&red) {
        return (red, true);
    }
    if blank(text) {
        let rec = !blank(&red);
        (red, rec)
    } else {
        (text.to_string(), false)
    }
}

/// `_write_error_log`: `<ts>.error.txt` (0600, maskeli). Yazılan yol ("" = yazılamadı).
#[allow(clippy::too_many_arguments)]
pub fn write_error_log(
    path: &str,
    status: &str,
    error: &str,
    rc: Option<i64>,
    timed_out: bool,
    jerr: &str,
    out: &str,
    err: &str,
    learned: &[String],
) -> String {
    let ep = error_path(path);
    let rc_s = rc.map_or_else(|| "None".to_string(), |n| n.to_string());
    let body = format!(
        "durum: {status}\nhata: {error}\nçıkış_kodu: {rc_s}\nzaman_aşımı: {}\njson_hata: {jerr}\n\n--- stdout (son {ERROR_LOG_KEEP} bayt) ---\n{}\n\n--- stderr (son {ERROR_LOG_KEEP} bayt) ---\n{}\n",
        if timed_out { "True" } else { "False" },
        py::tail(out, ERROR_LOG_KEEP),
        py::tail(err, ERROR_LOG_KEEP),
    );
    match atomic_write_text(Path::new(&ep), &redact_secrets(&body, learned), Some(0o600)) {
        Ok(()) => ep,
        Err(_) => String::new(),
    }
}

/// `_execute` 1263-1285: stdout/stderr + dosyalardan nihai rapor metni.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    /// Maskeli nihai metin.
    pub text: String,
    pub jerr: String,
    pub recovered: bool,
}

/// Cevap metnini çıkarır ve ucli modlarında kurtarma zincirini (taslak, akış, partial, KISMI RAPOR) yürütür.
/// `live`: akış metni kaynağı (`streamed_report`/`streamed_text`/`learned`).
pub fn derive_text(
    mode: &str,
    path: &str,
    out: &str,
    timed_out: bool,
    timeout_secs: f64,
    live: &mut IoLog,
) -> Derived {
    let (mut text, jerr) = extract_text(mode, out);
    let mut recovered = false;
    if UCLI_MODES.contains(&mode) {
        let learned = live.learned();
        (text, recovered) = recover_draft(path, &text, &learned);
        let blank = |s: &str| py::strip(s).is_empty();
        if blank(&text) {
            text = live.streamed_report();
            recovered = !blank(&text);
        }
        if blank(&text) {
            let learned = live.learned();
            text = recover_partial(path, &learned);
            if text.is_empty() {
                text = partial_turn_text(out);
            }
            recovered = !blank(&text);
        }
        if timed_out && blank(&text) {
            let raw = live.streamed_text();
            if !blank(&raw) {
                text = format!(
                    "# KISMI RAPOR (zaman aşımı {} dk; ham akış, bulgu başlığı yok olabilir)\n\n{raw}",
                    (timeout_secs / 60.0).floor() as i64
                );
                recovered = true;
            }
        }
    }
    let text = redact_secrets(&text, &live.learned());
    Derived {
        text,
        jerr,
        recovered,
    }
}
