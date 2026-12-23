//! Python `str.casefold` / `str.splitlines`. `cops-steward-core::pyc` ile aynı davranış; o kütüphane BAĞLANMAZ (serde_json
//! `preserve_order` copsd ikilisine yayılır, docs/rs-b0.md R1). Tablo tek kaynaktan: üretilen `unicode_gen.rs` dahil edilir.

#[allow(dead_code)] // `DIGIT_ONLY` burada kullanılmıyor
#[path = "../../cops-steward-core/src/unicode_gen.rs"]
mod unicode_gen;

fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r'
            | '\u{0b}'
            | '\u{0c}'
            | '\u{1c}'
            | '\u{1d}'
            | '\u{1e}'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// `s.splitlines()`: `\r\n` tek sonlandırıcı; sondaki satır sonu boş parça üretmez.
pub(crate) fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if !is_line_break(c) {
            continue;
        }
        out.push(&s[start..i]);
        start = i + c.len_utf8();
        if c == '\r' {
            if let Some(&(j, '\n')) = it.peek() {
                it.next();
                start = j + 1;
            }
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

pub(crate) fn casefold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match unicode_gen::CASEFOLD.binary_search_by_key(&c, |&(k, _)| k) {
            Ok(i) => out.push_str(unicode_gen::CASEFOLD.get(i).map_or("", |&(_, v)| v)),
            Err(_) => out.extend(c.to_lowercase()),
        }
    }
    out
}
