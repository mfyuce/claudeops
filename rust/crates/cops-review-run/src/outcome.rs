//! Koşu sonuç kararı (Python `_execute` 1264-1366): süreç bitti, metin çıkarıldı; durum, hata metni, kota bloğu, kapasite geri
//! çekilmesi, ders ve agy etiket denetimi SAF olarak karar verilir. Dosya/depo yazımı çağırana (D4) bırakılır; karar nesnesi
//! Python'un yaptığı `update_pair`/`set_block`/`_write_lesson`/`add_findings` çağrılarının tam karşılığıdır (docs/rs-c9.md D3).
use crate::text::{
    claude_usage_event, codex_usage_event, error_text, provider_failure, report_head, tail,
    ucli_capacity_notices, PyException,
};
use cops_review_core::agy::agy_label_ok;
use cops_review_core::limits::{
    block_until_for_limit, is_daily_limit, is_quota_exhausted, is_short_banner, is_usage_limit,
    limit_scan_texts, next_utc_midnight, quota_block_until,
};
use cops_review_core::parse::{parse_findings, Finding};
use cops_review_core::py;
use cops_review_core::report::{report_bodyless, report_incomplete};
use cops_review_core::targets::{
    capacity_retry_seconds, is_capacity_error, CAPACITY_ERROR_PREFIX, UCLI_MODES,
};
use cops_state::json::{Json, Map};

/// Yerel saatle `%Y-%m-%d %H:%M` (Python `time.strftime(..., time.localtime(ts))`). Üretimde `local_minute`.
pub type LocalFmt<'a> = &'a (dyn Fn(f64) -> String + Sync);

/// `time.strftime('%Y-%m-%d %H:%M', time.localtime(ts))`: süreç saat dilimi (`TZ`/`/etc/localtime`).
pub fn local_minute(ts: f64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(ts.floor() as i64, 0)
        .single()
        .map_or_else(String::new, |t| t.format("%Y-%m-%d %H:%M").to_string())
}

/// Karar girdisi: `_execute`in süreç bittikten sonra elindeki her şey. `text` MASKELİ nihai metindir (`text::derive_text`).
pub struct OutcomeIn<'a> {
    pub mode: &'a str,
    pub model: &'a str,
    /// `ReviewTarget.key` (`mod/slug`).
    pub target_key: &'a str,
    /// Rapor `.md` yolu.
    pub path: &'a str,
    pub text: &'a str,
    /// Metin taslak/akış/partial'dan kurtarıldı.
    pub recovered: bool,
    pub out: &'a str,
    pub err: &'a str,
    pub jerr: &'a str,
    /// `proc.returncode` (`None` = bilinmiyor).
    pub rc: Option<i64>,
    pub cancelled: bool,
    pub timed_out: bool,
    /// `max(1.0, review_timeout_minutes * 60)`.
    pub timeout_secs: f64,
    /// `live.learned()`.
    pub learned: &'a [String],
    pub now: f64,
    /// copilot: `copilot_quota_info(now)`in gerçek reset zamanı (yoksa/hata `None`).
    pub copilot_reset: Option<f64>,
    /// agy: koşuyla başlayan ilk yeni `cli-*.log` içeriği (yoksa "").
    pub agy_log: &'a str,
    pub local_fmt: LocalFmt<'a>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Mod (`evren`: tüm mod) ya da `mod/slug`.
    pub key: String,
    pub until: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lesson {
    None,
    /// `_write_lesson(...)`.
    Write,
    /// `sw.log_event("review_lesson_skipped_provider", ...)`: ders YAZILMAZ.
    SkippedProvider,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: String,
    pub error: String,
    pub finished_at: f64,
    /// `Some(path)`: metin boş değil; `_write_report(path, text)` + `fields["file"]`.
    pub file: Option<String>,
    pub retry_at: Option<f64>,
    pub label_seen: Option<String>,
    /// `status != "done"`: `_write_error_log(...)`; dönen yol `error_file` alanına girer.
    pub write_error_log: bool,
    pub block: Option<Block>,
    /// evren: `evren_scale.note_if_capacity(<metin>)` argümanı.
    pub capacity_note: Option<String>,
    pub lesson: Lesson,
    /// `done`/`partial` + dosya var: `add_findings(parse_findings(text))`.
    pub add_findings: Option<Vec<Finding>>,
    /// claude/codex + `.md` yolu: (`<ts>.usage.jsonl` yolu, olay).
    pub usage: Option<(String, Json)>,
}

impl Outcome {
    /// `update_pair`e giden alanlar, Python sözlük sırasıyla. `error_file`: `write_error_log`un döndürdüğü yol ("" = yok).
    pub fn fields(&self, error_file: &str) -> Map {
        let mut f = Map::new();
        f.insert("finished_at".into(), Json::Float(self.finished_at));
        f.insert("pid".into(), Json::Null);
        if let Some(p) = &self.file {
            f.insert("file".into(), p.as_str().into());
        }
        if let Some(r) = self.retry_at {
            f.insert("retry_at".into(), Json::Float(r));
        }
        if let Some(l) = &self.label_seen {
            f.insert("label_seen".into(), l.as_str().into());
        }
        if !error_file.is_empty() {
            f.insert("error_file".into(), error_file.into());
        }
        f.insert("status".into(), self.status.as_str().into());
        f.insert("error".into(), self.error.as_str().into());
        f
    }
}

/// `timeout = max(1.0, review_timeout_minutes * 60)`.
pub fn timeout_secs(minutes: f64) -> f64 {
    (minutes * 60.0).max(1.0)
}

fn first_chars(s: &str, n: usize) -> String {
    py::head(s, n).to_string()
}

/// Sonuç kararı. `Err`: Python'da yakalanmadan yükselen istisna (`_execute`in dış `except`i: `status=error`).
pub fn outcome(i: &OutcomeIn<'_>) -> Result<Outcome, PyException> {
    let ucli = UCLI_MODES.contains(&i.mode);
    let nonblank = !py::strip(i.text).is_empty();
    let usage = match i.mode {
        "claude" => claude_usage_event(i.out)?,
        "codex" => codex_usage_event(i.err),
        _ => None,
    }
    .filter(|_| i.path.ends_with(".md"))
    .map(|ev| (format!("{}.usage.jsonl", &i.path[..i.path.len() - 3]), ev));
    let mut o = Outcome {
        status: String::new(),
        error: String::new(),
        finished_at: i.now,
        file: nonblank.then(|| i.path.to_string()),
        retry_at: None,
        label_seen: None,
        write_error_log: false,
        block: None,
        capacity_note: None,
        lesson: Lesson::None,
        add_findings: None,
        usage,
    };
    let rc_s = i.rc.map_or_else(|| "None".to_string(), |n| n.to_string());
    let t = |s: &str| tail(s, i.learned);
    let bodyless = ucli && !i.cancelled && report_bodyless(i.text);
    let mins = (i.timeout_secs / 60.0).floor() as i64;
    let (mut status, mut error): (String, String);
    if i.cancelled {
        status = if nonblank { "partial" } else { "error" }.into();
        error = "cancelled".into();
    } else if bodyless {
        status = "error".into();
        let j = if i.jerr.is_empty() { i.err } else { i.jerr };
        error = py::strip(&format!(
            "gövdesiz rapor (bulgu başlığı var, içerik yok) exit={rc_s} {}",
            t(j)
        ))
        .to_string();
    } else if i.timed_out {
        status = if nonblank { "partial" } else { "error" }.into();
        error = format!("timeout {mins} dk");
    } else if !i.jerr.is_empty() {
        status = if nonblank { "partial" } else { "error" }.into();
        error = t(i.jerr);
    } else if i.rc == Some(0) && nonblank && !i.recovered && report_incomplete(i.text) {
        status = "partial".into();
        error = "incomplete: tool budget exhausted (no findings, scope disclaimer)".into();
    } else if i.rc == Some(0) && nonblank && !i.recovered {
        status = "done".into();
        error = String::new();
    } else if nonblank {
        status = "partial".into();
        error = py::strip(&format!("exit={rc_s} {}", t(i.err))).to_string();
    } else {
        status = "error".into();
        error = py::strip(&format!("exit={rc_s} {}", t(i.err))).to_string();
    }
    let etext = error_text(i.jerr, i.err);
    if i.mode == "evren" {
        o.capacity_note = Some(if status != "done" {
            let mut parts = vec![etext.clone()];
            parts.extend(ucli_capacity_notices(i.err));
            parts.join("\n")
        } else {
            String::new()
        });
    }
    let chk: Vec<String> = if status != "done" || is_short_banner(i.text) {
        limit_scan_texts(i.out, i.err, i.jerr, ucli)
    } else {
        Vec::new()
    };
    let chk_refs: Vec<&str> = chk.iter().map(String::as_str).collect();
    if !chk.is_empty() && is_daily_limit(&chk_refs) {
        let mut until = block_until_for_limit(i.now, &chk_refs);
        if i.mode == "copilot" {
            if let Some(r) = i.copilot_reset.filter(|r| *r > i.now) {
                until = r;
            }
        }
        status = "limit".into();
        error = if until != next_utc_midnight(i.now) {
            "aylık kota doldu; yenilenmeye (gerçek reset ya da ay başı) dek durdu".into()
        } else {
            "günlük kota doldu (daily_token_limit_exceeded); mod UTC gece yarısına dek durdu".into()
        };
        o.block = Some(Block {
            key: i.mode.into(),
            until,
            reason: error.clone(),
        });
    } else if !chk.is_empty() && is_quota_exhausted(&chk_refs) {
        let until = quota_block_until(i.now, &chk_refs);
        status = "limit".into();
        error = format!(
            "model kotası doldu ({}); {} dolayına dek planlayıcıdan çıktı",
            i.target_key,
            (i.local_fmt)(until)
        );
        let key = if is_usage_limit(&chk_refs) {
            i.mode
        } else {
            i.target_key
        };
        o.block = Some(Block {
            key: key.into(),
            until,
            reason: error.clone(),
        });
    } else if i.mode == "evren"
        && status == "error"
        && !nonblank
        && !i.timed_out
        && is_capacity_error(&[etext.as_str()])
    {
        let wait = capacity_retry_seconds(&[etext.as_str()]);
        error = first_chars(
            &format!("{CAPACITY_ERROR_PREFIX} sağlayıcı sıkışık (429/503); {} sn sonra yeniden denenecek. {error}", wait as i64),
            300,
        );
        o.retry_at = Some(i.now + wait);
    } else if ucli
        && (status == "error" || status == "partial")
        && (bodyless || !nonblank || (i.timed_out && !report_head(i.text)))
    {
        o.lesson = if !i.timed_out && !bodyless && provider_failure(i.jerr, i.err) {
            Lesson::SkippedProvider
        } else {
            Lesson::Write
        };
    }
    if i.mode == "agy" && (status == "done" || status == "partial") {
        let (ok, seen) = agy_label_ok(i.agy_log, i.model);
        o.label_seen = Some(seen.clone());
        if !ok {
            status = "model_fallback".into();
            error = format!(
                "agy etiket uyuşmadı: istenen={} görülen={}",
                i.model,
                if seen.is_empty() {
                    "(yok)"
                } else {
                    seen.as_str()
                }
            );
        }
    }
    o.write_error_log = status != "done";
    if (status == "done" || status == "partial") && o.file.is_some() {
        o.add_findings = Some(parse_findings(i.text));
    }
    o.status = status;
    o.error = error;
    Ok(o)
}
