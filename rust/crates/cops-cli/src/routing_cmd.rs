//! `cops routing show` (CLI-1): işe göre model/effort yönergesini gösterir (Python `commands/routing.py` + `routing.py`).
//! Yalnız okur; `routing sync` Python'da kalır.
//!
//! Python'a devir (hiçbir şey yazılmaz): okunamayan/bozuk/JSON nesnesi olmayan `settings.json` (Python varsayılana düşer,
//! Rust bu dalı taklit etmez), 4000+ basamaklı sayı, metin olmayan `routing_guidance`/`routing_guidance_text` değeri,
//! UTF-8 olmayan paketlenmiş dosya, UTF-8 olmayan yol.

use serde_json::Value;
use std::path::Path;

const OFF_WORDS: [&str; 11] = [
    "off", "0", "false", "no", "n", "hayir", "hayır", "kapali", "kapalı", "disabled", "none",
];

/// Python `str.isspace` (Rust `White_Space`ten farkı: U+001C..U+001F de boşluktur).
fn py_space(c: char) -> bool {
    matches!(c, '\u{1c}'..='\u{1f}') || c.is_whitespace()
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(py_space)
}

/// `str(v or "")` yalnız metin/yok/yanlış-benzeri değerler için; başkası `None` (Python'a).
fn text_or_empty(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Some(String::new()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Some(String::new()),
        Some(Value::Array(a)) if a.is_empty() => Some(String::new()),
        Some(Value::Object(o)) if o.is_empty() => Some(String::new()),
        _ => None,
    }
}

fn long_digit_run(s: &str) -> bool {
    let mut run = 0usize;
    for b in s.bytes() {
        if b.is_ascii_digit() {
            run += 1;
            if run > 4000 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Python metin kipi okuması: `\r\n` ve tek `\r` -> `\n`.
fn universal_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// `Err` = Python'a devret. `bundled`: Python `routing.BUNDLED_PATH`.
pub fn run(settings: &Path, bundled: &Path) -> Result<String, &'static str> {
    let (mut guidance, mut text) = (None::<String>, String::new());
    match std::fs::read(settings) {
        Ok(raw) => {
            let s = std::str::from_utf8(&raw).map_err(|_| "settings.json UTF-8 değil")?;
            if long_digit_run(s) {
                return Err("çok uzun sayı");
            }
            let v: Value = serde_json::from_str(s).map_err(|_| "settings.json ayrıştırılamadı")?;
            let Value::Object(o) = v else {
                return Err("settings.json nesne değil");
            };
            text = text_or_empty(o.get("routing_guidance_text")).ok_or("metin olmayan değer")?;
            guidance = match o.get("routing_guidance") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err("metin olmayan routing_guidance"),
            };
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("settings.json okunamadı"),
    }
    let on = !OFF_WORDS.contains(
        &py_strip(guidance.as_deref().unwrap_or("on"))
            .to_lowercase()
            .as_str(),
    );
    let over = py_strip(&text);
    let (src, body) = if over.is_empty() {
        let p = bundled.to_str().ok_or("UTF-8 olmayan yol")?;
        let body = match std::fs::read(bundled) {
            Ok(raw) => universal_newlines(std::str::from_utf8(&raw).map_err(|_| "UTF-8 değil")?),
            Err(_) => String::new(),
        };
        (p.to_string(), body)
    } else {
        ("Ayarlar (override)".to_string(), format!("{over}\n"))
    };
    Ok(format!(
        "yönerge: {}  kaynak: {src}\n\n{body}\n",
        if on { "AÇIK" } else { "KAPALI" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_and_newlines() {
        assert_eq!(py_strip("\u{1c} a \u{a0}\u{2003}"), "a");
        assert_eq!(universal_newlines("a\r\nb\rc\n"), "a\nb\nc\n");
        assert!(long_digit_run(&"1".repeat(4001)));
        assert!(!long_digit_run(&"1".repeat(4000)));
    }

    #[test]
    fn values() {
        use serde_json::json;
        assert_eq!(text_or_empty(Some(&json!(0))), Some(String::new()));
        assert_eq!(text_or_empty(Some(&json!(1))), None);
        assert_eq!(text_or_empty(Some(&json!(true))), None);
        assert_eq!(text_or_empty(Some(&json!("x"))), Some("x".into()));
    }
}
