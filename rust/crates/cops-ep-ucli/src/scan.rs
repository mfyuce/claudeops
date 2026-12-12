//! `ucli_compare._scan`: tek kullanım günlüğünün tek geçişte taranması (model, istek sayısı, ilk/son istek zamanı, token
//! toplamları, model bekleme süresi). Satır okuma/derinlik sınırları harcama taramasıyla aynıdır
//! (`cops_review_core::usage`).

use crate::Raised;
use cops_providers::cost::py_round;
use cops_providers::pyjson::Py;
use cops_review_core::{badrec, usage};
use std::io::BufReader;
use std::os::unix::fs::OpenOptionsExt;

pub(crate) struct Scan {
    pub model: String,
    pub tasks: i64,
    pub requests: i64,
    pub wait_s: f64,
    pub span_s: f64,
    pub tokens: [i128; 4],
}

/// `_num(v)`: sayı (bool değil) -> float, aksi 0.0.
fn num(v: Option<&Py>) -> f64 {
    match v {
        Some(Py::Int(i)) => *i as f64,
        Some(Py::Float(f)) => *f,
        Some(Py::BigInt(s)) => s.parse().unwrap_or(f64::INFINITY),
        _ => 0.0,
    }
}

/// `int(_num(a or b))`: NaN `ValueError`, sonsuz `OverflowError` (yakalanmaz).
fn tok(u: &Py, a: &str, b: &str) -> Result<i128, Raised> {
    let va = u.get(a).filter(|v| v.truthy());
    let f = num(va.or_else(|| u.get(b)));
    if f.is_nan() {
        return Err(Raised("ValueError".into()));
    }
    if f.is_infinite() {
        return Err(Raised("OverflowError".into()));
    }
    Ok(f.trunc() as i128)
}

pub(crate) fn scan_file(path: &str) -> Result<Scan, Raised> {
    let mut s = Scan {
        model: String::new(),
        tasks: 0,
        requests: 0,
        wait_s: 0.0,
        span_s: 0.0,
        tokens: [0; 4],
    };
    let mut wait = 0.0f64;
    let mut first: Option<f64> = None;
    let mut last: Option<f64> = None;
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc_nonblock())
        .open(path)
    else {
        return finish(s, wait, first, last);
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return finish(s, wait, first, last);
    }
    let mut reader = BufReader::new(file);
    let mut raw = Vec::new();
    loop {
        match usage::next_line(&mut reader, &mut raw) {
            Ok(usage::Raw::End) => break,
            Err(_) => break, // OSError: o ana dek toplananlar kalır
            Ok(usage::Raw::TooLong) => {
                badrec::log_bad("usage.length", path);
                continue;
            }
            Ok(usage::Raw::Line) => {}
        }
        let complete = raw.ends_with(b"\n");
        let text = String::from_utf8_lossy(&raw).into_owned();
        let text = text.strip_suffix('\n').unwrap_or(&text);
        let text = text.strip_suffix('\r').unwrap_or(text);
        for line in text.split('\r') {
            if usage::too_deep(line) {
                badrec::log_bad("usage.depth", path);
                continue;
            }
            let Some(rec) = Py::parse(line) else {
                continue;
            };
            if !rec.is_object() {
                continue;
            }
            match rec.get("event").and_then(Py::as_str) {
                Some("task_start") => {
                    s.tasks += 1;
                    if let Some(m) = rec.get("model").filter(|v| v.truthy()) {
                        s.model = m.py_str();
                    }
                }
                Some("request") => {
                    s.requests += 1;
                    wait += num(rec.get("seconds"));
                    let t = num(rec.get("t"));
                    if t != 0.0 {
                        // `t if first is None else min(first, t)`: `min(a, b)` b < a ise b
                        first = Some(match first {
                            Some(a) if t.partial_cmp(&a) != Some(std::cmp::Ordering::Less) => a,
                            _ => t,
                        });
                        last = Some(match last {
                            Some(a) if t.partial_cmp(&a) != Some(std::cmp::Ordering::Greater) => a,
                            _ => t,
                        });
                    }
                    if let Some(u) = rec.get("usage").filter(|u| u.is_object()) {
                        s.tokens[0] += tok(u, "prompt_tokens", "input_tokens")?;
                        s.tokens[1] += tok(u, "completion_tokens", "output_tokens")?;
                        s.tokens[2] += tok(u, "cache_read_input_tokens", "cached_tokens")?;
                        s.tokens[3] += tok(u, "cache_creation_input_tokens", "cache_write_tokens")?;
                    }
                }
                _ => {}
            }
        }
        if !complete {
            break; // satır sonusuz satır dosyanın o anki sonu
        }
    }
    finish(s, wait, first, last)
}

fn finish(mut s: Scan, wait: f64, first: Option<f64>, last: Option<f64>) -> Result<Scan, Raised> {
    let span = match (first, last) {
        (Some(f), Some(l)) => (l - f) / 1000.0,
        _ => 0.0,
    };
    s.wait_s = py_round(wait, 3);
    s.span_s = py_round(span, 3);
    Ok(s)
}

fn libc_nonblock() -> i32 {
    0o4000 // O_NONBLOCK (Linux)
}
