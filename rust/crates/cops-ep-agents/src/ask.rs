//! `ucli_ask.pending(name)`: ucli oturumunun bekleyen sahip sorusu (`<ask kökü>/<oturum>/question.json`).
//!
//! Python `ucli_ask.pending` ile aynı kurallar: ad `^[A-Za-z0-9][A-Za-z0-9_.-]{0,99}$` tam eşleşmeli (aksi `None`);
//! dosya yok/okunamaz/UTF-8 değil/JSON değil/nesne değil ya da `id` tam sayı (bool dahil: Python'da `bool` bir `int`tir)
//! değilse `None`. Sınır: dosya en çok [`QUESTION_MAX_BYTES`] (Python sınırsız; aşan dosya okunamaz sayılır) ve yalnız
//! NORMAL dosya okunur (FIFO açılışta bloklamaz).

use cops_providers::pyjson::Py;
use cops_providers::real::fsio;

/// `question.json` okuma sınırı.
pub const QUESTION_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Bekleyen soru (durum yanıtı yalnız `header` ve `question`ı kullanır; `options` Python'da da burada okunmaz).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// `str(q.get("header") or "")`.
    pub header: String,
    /// `str(q.get("question") or "")`.
    pub question: String,
}

/// `ucli_ask._SAFE.fullmatch(name)`.
pub fn safe_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    name.chars().count() <= 100
        && first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// `ucli_ask.pending(name)` (`root` = [`cops_providers::Paths::ucli_ask_root`]).
pub fn pending(root: &str, name: &str) -> Option<Question> {
    if !safe_name(name) {
        return None;
    }
    let bytes = fsio::read_bytes(&format!("{root}/{name}/question.json"), QUESTION_MAX_BYTES)?;
    let q = Py::parse(std::str::from_utf8(&bytes).ok()?)?;
    if !q.is_object() || !matches!(q.get("id"), Some(Py::Int(_) | Py::BigInt(_) | Py::Bool(_))) {
        return None;
    }
    let text = |key: &str| {
        q.get(key)
            .filter(|v| v.truthy())
            .map(Py::py_str)
            .unwrap_or_default()
    };
    Some(Question {
        header: text("header"),
        question: text("question"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(safe_name("a"));
        assert!(safe_name("ucli_aj1"));
        assert!(!safe_name(""));
        assert!(!safe_name("_a"));
        assert!(!safe_name("../x"));
        assert!(!safe_name("a\n"));
        assert!(safe_name(&"a".repeat(100)));
        assert!(!safe_name(&"a".repeat(101)));
        assert!(!safe_name("é"));
    }
}
