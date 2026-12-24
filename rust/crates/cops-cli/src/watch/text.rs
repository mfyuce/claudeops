//! `watch.py` saf metin/çerçeve yardımcıları (Python ile birebir; bkz. tests/watch_text_parity.rs).
//! Genişlik tabloları Python `unicodedata`dan üretilir (`unitab.rs`), böylece `char_width` Python ile tüm kod noktalarında aynıdır.
use super::unitab::{WIDE, ZERO};
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

pub const STYLE_LIVE: &str = "\x1b[0;48;5;22;38;5;252m";
pub const STYLE_WAITING: &str = "\x1b[0;48;5;24;38;5;255m";
pub const STYLE_RECONNECTING: &str = "\x1b[0;48;5;130;38;5;255m";
pub const STYLE_SEVERE: &str = "\x1b[0;48;5;88;38;5;255m";
pub const STYLE_BADGE: &str = "\x1b[1;48;5;226;38;5;16m";
pub const POPUP_MAX_COLS: i64 = 64;
pub const POPUP_MIN_COLS: i64 = 30;

/// Python `str.isspace` (Rust `is_whitespace` + FS/GS/RS/US).
pub fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(py_space)
}

/// Python `repr(str)` (yeterli alt küme: ASCII denetim, \x7f, C1, NBSP/SHY kaçışı).
pub fn py_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut o = String::new();
    o.push(q);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c == q => {
                o.push('\\');
                o.push(c)
            }
            c if (c as u32) < 0x20 || (0x7f..=0xa0).contains(&(c as u32)) || c as u32 == 0xad => {
                o.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

/// `parse_target`: (host, ad) ya da hata iletisi (Python `ValueError`).
pub fn parse_target(spec: &str) -> Result<(String, String), String> {
    let spec = py_strip(spec);
    let (mut host, mut name) = match spec.split_once(':') {
        Some((h, n)) => (h.to_string(), n.to_string()),
        None => ("local".to_string(), spec.to_string()),
    };
    host = py_strip(&host).to_string();
    name = py_strip(&name).to_string();
    if host.is_empty() || name.is_empty() {
        return Err(format!(
            "geçersiz hedef {}: beklenen biçim host:ad (yerel session için yalnız ad)",
            py_repr(spec)
        ));
    }
    for part in [&host, &name] {
        if part
            .chars()
            .any(|c| py_space(c) || (c as u32) < 32 || c as u32 == 127)
        {
            return Err(format!(
                "geçersiz hedef {}: boşluk/denetim karakteri var",
                py_repr(spec)
            ));
        }
    }
    Ok((host, name))
}

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `classify_frame`. `error` dize değilse Python `str()` yerine JSON metni (bilinçli sınır).
pub fn classify_frame(frame: &Value) -> (&'static str, String) {
    let Some(o) = frame.as_object() else {
        return ("reconnecting", "beklenmeyen kare".into());
    };
    if o.get("ok").is_some_and(truthy) {
        if o.get("text").is_some_and(Value::is_string) {
            return ("live", String::new());
        }
        return ("reconnecting", "metinsiz kare".into());
    }
    let err = match o.get("error").filter(|e| truthy(e)) {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => "bilinmeyen hata".into(),
    };
    match o.get("code").and_then(Value::as_str) {
        Some("host_unreachable" | "relay_connecting") => return ("reconnecting", err),
        Some("not_running" | "unknown_host") => return ("waiting", err),
        _ => {}
    }
    let low = err.to_lowercase();
    if low.contains("unreachable") || low.starts_with("relay:") {
        return ("reconnecting", err);
    }
    ("waiting", err)
}

#[allow(clippy::expect_used)] // sabit, testle doğrulanmış desen
fn seq_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"^(?:\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)?|\x1b[()][0-9A-Za-z]|\x1b[@-Z\\-_78=>])",
        )
        .expect("sabit desen")
    })
}

fn in_table(t: &[(u32, u32)], o: u32) -> bool {
    t.binary_search_by(|&(a, b)| {
        if o < a {
            std::cmp::Ordering::Greater
        } else if o > b {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    })
    .is_ok()
}

pub fn char_width(c: char) -> i64 {
    let o = c as u32;
    if o < 32 || o == 127 || in_table(&ZERO, o) {
        0
    } else if in_table(&WIDE, o) {
        2
    } else {
        1
    }
}

/// `_SEQ_RE.sub("", s)`.
fn strip_seq(s: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        if let Some(m) = seq_re().find(&s[i..]) {
            if !m.is_empty() {
                i += m.end();
                continue;
            }
        }
        let c = s[i..].chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

pub fn display_width(s: &str) -> i64 {
    strip_seq(s).chars().map(char_width).sum()
}

pub fn truncate_ansi(s: &str, width: i64) -> String {
    if width <= 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    let mut i = 0;
    while i < s.len() {
        if let Some(m) = seq_re().find(&s[i..]) {
            // Yalnız renk/stil (SGR) geçer: uzak kare metnindeki OSC (pencere başlığı), DCS, `CSI ... t` gibi diğer
            // diziler yerel terminali yönetirdi.
            let seq = m.as_str();
            if seq.starts_with("\x1b[") && seq.ends_with('m') {
                out.push_str(seq);
            }
            i += m.end();
            continue;
        }
        let Some(c) = s[i..].chars().next() else {
            break;
        };
        // Ham C0/DEL/C1 baytı (ESC dizisi dışı) terminale yazılmaz.
        if c.is_control() {
            i += c.len_utf8();
            continue;
        }
        let cw = char_width(c);
        if used + cw > width {
            break;
        }
        out.push(c);
        used += cw;
        i += c.len_utf8();
    }
    out
}

pub fn frame_rows(text: &str, lite: bool) -> Vec<String> {
    let t = if !lite && text.ends_with('\n') {
        &text[..text.len() - 1]
    } else {
        text
    };
    t.split('\n').map(String::from).collect()
}

pub fn fit_lines(text: &str, width: i64, height: i64, lite: bool) -> Vec<String> {
    if height <= 0 {
        return vec![];
    }
    let rows = frame_rows(text, lite);
    let start = rows.len().saturating_sub(height as usize);
    rows[start..]
        .iter()
        .map(|l| truncate_ansi(l, width))
        .collect()
}

pub fn fmt_age(seconds: f64) -> String {
    let s = seconds.max(0.0) as i64;
    if s < 60 {
        format!("{s} sn")
    } else if s < 3600 {
        format!("{} dk", s / 60)
    } else {
        format!("{} sa", s / 3600)
    }
}

pub fn build_body(lines: &[String], body_rows: i64) -> String {
    let mut o = String::new();
    for i in 0..body_rows.max(0) as usize {
        let line = lines.get(i).map(String::as_str).unwrap_or("");
        o.push_str(&format!("\x1b[{};1H{line}\x1b[0m\x1b[K", i + 1));
    }
    o
}

pub fn build_status(text: &str, style: &str, cols: i64, row: i64) -> String {
    let text = truncate_ansi(text, cols);
    let pad = (cols - display_width(&text)).max(0) as usize;
    format!("\x1b[{row};1H{style}{text}{}\x1b[0m", " ".repeat(pad))
}

pub fn clean_text(s: &str) -> String {
    let mut o = String::new();
    let mut in_ctl = false;
    for c in s.chars() {
        let ctl = (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32));
        if ctl {
            if !in_ctl {
                o.push(' ');
            }
        } else {
            o.push(c);
        }
        in_ctl = ctl;
    }
    py_strip(&o).to_string()
}

pub fn wrap_text(text: &str, width: i64, max_lines: i64) -> Vec<String> {
    if width <= 1 || max_lines <= 0 {
        return vec![];
    }
    let mut lines: Vec<String> = vec![];
    let mut cur = String::new();
    for w in text.split(py_space).filter(|w| !w.is_empty()) {
        let mut word = w.to_string();
        while display_width(&word) > width {
            let mut head = truncate_ansi(&word, width);
            if head.is_empty() {
                head = word.chars().take(1).collect();
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            let n = head.chars().count();
            lines.push(head);
            word = word.chars().skip(n).collect();
        }
        if word.is_empty() {
            continue;
        }
        if cur.is_empty() {
            cur = word;
        } else if display_width(&cur) + 1 + display_width(&word) <= width {
            cur.push(' ');
            cur.push_str(&word);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = word;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.len() as i64 > max_lines {
        lines.truncate(max_lines as usize);
        if let Some(l) = lines.last_mut() {
            *l = format!("{}…", truncate_ansi(l, width - 1));
        }
    }
    lines
}

const RECONNECT_TITLES: [(&[&str], &str); 5] = [
    (&["unreachable"], "Host'a ulaşılamıyor"),
    (&["relay:"], "Uzak host bağlantısı koptu"),
    (
        &["keepalive", "no close frame", "connectionclosed"],
        "Panelle bağlantı koptu",
    ),
    (&["sunucudan"], "Panelden haber gelmiyor"),
    (
        &[
            "refused",
            "errno 111",
            "connection reset",
            "connectionreset",
            "remote end closed",
            "timed out",
        ],
        "Panele ulaşılamıyor",
    ),
];

pub fn describe_problem(state: &str, detail: &str, severe: bool) -> (String, String) {
    let low = detail.to_lowercase();
    if state == "waiting" {
        if low.contains("unknown host") {
            return (
                "Host tanımsız".into(),
                "Bu host panelde kayıtlı değil".into(),
            );
        }
        return (
            "Session çalışmıyor".into(),
            "Aynı isimle başlarsa otomatik bağlanır".into(),
        );
    }
    if severe {
        return (
            "Yetki hatası".into(),
            "web.token bu panelle eşleşmiyor olabilir".into(),
        );
    }
    for (needles, title) in RECONNECT_TITLES {
        if needles.iter().any(|n| low.contains(n)) {
            let hint = if title == "Panele ulaşılamıyor" {
                "Panel kapalı ya da yeniden başlıyor olabilir"
            } else {
                "Otomatik yeniden denenir"
            };
            return (title.into(), hint.into());
        }
    }
    ("Bağlantı sorunu".into(), "Otomatik yeniden denenir".into())
}

pub type Popup = (i64, i64, Vec<String>);

pub fn popup_layout(
    title: &str,
    detail: &str,
    hint: &str,
    style: &str,
    cols: i64,
    body_rows: i64,
) -> Option<Popup> {
    let box_w = cols.min(POPUP_MAX_COLS);
    if box_w < POPUP_MIN_COLS {
        return None;
    }
    let tw = box_w - 8;
    let shown_title = truncate_ansi(title, tw);
    let detail_lines = wrap_text(detail, tw, 2);
    let key_hint = " · x: gizle";
    let shown_hint = format!(
        "{}{key_hint}",
        truncate_ansi(hint, tw - key_hint.chars().count() as i64)
    );
    let pad = |t: &str| " ".repeat((tw - display_width(t)).max(0) as usize);
    let reset = "\x1b[0m";
    let bar = "─".repeat((box_w - 2) as usize);
    let mut rows = vec![
        format!("{style}┌{bar}┐{reset}"),
        format!(
            "{style}│ {STYLE_BADGE} ! {style} \x1b[1m{shown_title}\x1b[22m{} │{reset}",
            pad(&shown_title)
        ),
    ];
    for ln in &detail_lines {
        rows.push(format!("{style}│     {ln}{} │{reset}", pad(ln)));
    }
    rows.push(format!(
        "{style}│     \x1b[2m{shown_hint}\x1b[22m{} │{reset}",
        pad(&shown_hint)
    ));
    rows.push(format!("{style}└{bar}┘{reset}"));
    if body_rows < rows.len() as i64 {
        return None;
    }
    let top = if body_rows >= rows.len() as i64 + 2 {
        2
    } else {
        1
    };
    Some((top, (cols - box_w) / 2 + 1, rows))
}

pub fn build_popup(p: &Popup) -> String {
    p.2.iter()
        .enumerate()
        .map(|(i, r)| format!("\x1b[{};{}H{r}", p.0 + i as i64, p.1))
        .collect()
}

/// `Backoff`: 1→2→4→8→15→15…, jitter yalnız aşağı yönlü.
pub struct Backoff<'a> {
    base: f64,
    cap: f64,
    rand: &'a dyn Fn() -> f64,
    n: i32,
}

impl<'a> Backoff<'a> {
    pub fn new(base: f64, cap: f64, rand: &'a dyn Fn() -> f64) -> Self {
        Self {
            base,
            cap,
            rand,
            n: 0,
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> f64 {
        let delay = self.cap.min(self.base * 2f64.powi(self.n));
        self.n += 1;
        delay * (0.8 + 0.2 * (self.rand)())
    }
    pub fn reset(&mut self) {
        self.n = 0;
    }
}
