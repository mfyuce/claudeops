//! `watch.py` girdi yardımcıları: tuş dizisi ayrıştırma (`KeyParser`), `wants_quit/dismiss`, yazı satırı düzenleme.
//! Python ile birebir (tests/watch_keys_parity.rs).
use super::text::{char_width, display_width, py_space};
use regex::Regex;
use std::sync::OnceLock;

pub const PASTE_STALE_SECONDS: f64 = 3.0;
pub const PASTE_MAX_CHARS: usize = 1 << 20;
const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";

#[allow(clippy::expect_used)] // sabit, testle doğrulanmış desen
fn key_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?s)^(?:\x1b\[[0-?]*[ -/]*[@-~]|\x1bO.|\x1b.)").expect("sabit desen")
    })
}

/// `_KEY_SEQ_RE.sub("", chunk)`.
fn strip_keys(chunk: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < chunk.len() {
        if let Some(m) = key_re().find(&chunk[i..]) {
            i += m.end();
            continue;
        }
        let c = chunk[i..].chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

pub fn wants_quit(chunk: &str) -> bool {
    strip_keys(chunk).to_lowercase().contains('q')
}

pub fn wants_dismiss(chunk: &str) -> bool {
    strip_keys(chunk).to_lowercase().contains('x')
}

/// Ayrıştırılmış jeton: tek tuş/kaçış dizisi ya da yapıştırma bloğu (Python `Paste(str)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tok {
    Key(String),
    Paste(String),
}

#[derive(Default)]
pub struct KeyParser {
    paste: Option<Vec<String>>,
    paste_len: usize,
    paste_since: f64,
}

impl KeyParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, chunk: &str, now: f64) -> Vec<Tok> {
        if self.paste.is_some() && now - self.paste_since > PASTE_STALE_SECONDS {
            self.paste = None;
            self.paste_len = 0;
        }
        let mut out = vec![];
        let mut i = 0;
        while i < chunk.len() {
            let rest = &chunk[i..];
            if let Some(buf) = self.paste.as_mut() {
                let j = rest.find(PASTE_END);
                let part = &rest[..j.unwrap_or(rest.len())];
                self.paste_len += part.chars().count();
                if self.paste_len <= PASTE_MAX_CHARS {
                    buf.push(part.to_string());
                }
                let Some(j) = j else { break };
                if self.paste_len <= PASTE_MAX_CHARS {
                    out.push(Tok::Paste(buf.concat()));
                }
                self.paste = None;
                self.paste_len = 0;
                i += j + PASTE_END.len();
                continue;
            }
            if rest.starts_with(PASTE_START) {
                self.paste = Some(vec![]);
                self.paste_len = 0;
                self.paste_since = now;
                i += PASTE_START.len();
                continue;
            }
            if rest.starts_with('\x1b') {
                if let Some(m) = key_re().find(rest) {
                    out.push(Tok::Key(m.as_str().to_string()));
                    i += m.end();
                } else {
                    out.push(Tok::Key("\x1b".into()));
                    i += 1;
                }
                continue;
            }
            let c = rest.chars().next().unwrap_or(' ');
            out.push(Tok::Key(c.to_string()));
            i += c.len_utf8();
        }
        out
    }
}

fn printable(c: char) -> bool {
    let o = c as u32;
    o >= 32 && o != 127 && !(0x80..0xA0).contains(&o)
}

pub fn one_line(text: &str) -> String {
    text.chars()
        .filter(|&c| matches!(c, '\r' | '\n' | '\t') || printable(c))
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\t') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

pub fn drop_last_char(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut i = cs.len();
    while i > 0 && char_width(cs[i - 1]) == 0 {
        i -= 1;
    }
    cs[..i.saturating_sub(1)].iter().collect()
}

pub fn drop_last_word(s: &str) -> String {
    let cs: Vec<char> = s.trim_end_matches(py_space).chars().collect();
    let mut i = cs.len();
    while i > 0 && !py_space(cs[i - 1]) {
        i -= 1;
    }
    cs[..i].iter().collect()
}

pub fn tail_fit(s: &str, width: i64) -> String {
    if width <= 0 {
        return String::new();
    }
    if display_width(s) <= width {
        return s.to_string();
    }
    let mut kept: Vec<char> = vec![];
    let mut used = 1;
    for ch in s.chars().rev() {
        let cw = char_width(ch);
        if used + cw > width {
            break;
        }
        kept.push(ch);
        used += cw;
    }
    kept.reverse();
    format!("…{}", kept.into_iter().collect::<String>())
}
