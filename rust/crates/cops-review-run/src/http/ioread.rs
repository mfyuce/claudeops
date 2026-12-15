//! IO günlüğü okuma (Python `read_io` 719, `_read_io_file` 683) ve sohbet iletisi dönüşümü (`io_to_messages` 747).
//! Yol kaçışı denetimi Python ile aynı (`realpath`, `..`, NUL). Büyük dosya SONDAN pencere okunur (29 Kas kuralı): en çok
//! [`LIVE_READ_BYTES`] bayt. Python'un farklı yorumlayacağı satırlar (`splitlines` ayırıcıları, NaN/Infinity, vekil kaçışı, derin
//! iç içelik, sonlu olmayan sayı) için `None` (istek Python'a).
use crate::text::{extract_text, io_path_for, IO_SUFFIX};
use cops_review_core::py;
use cops_state::json::{Json, Map};
use cops_state::paths::realpath;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// `LIVE_READ_BYTES`.
pub const LIVE_READ_BYTES: u64 = 512 * 1024;

/// Okuma sonucu.
pub struct IoRead {
    pub events: Vec<Json>,
    pub offset: i64,
    pub size: i64,
    pub reset: bool,
    /// `reviews/` köküne göreli yol.
    pub path: String,
}

pub enum ReadOut {
    /// Python'un sabit red yanıtı (`path required`, `not an io log`, `path outside reviews`, `not found`).
    Reply(Json),
    Ok(IoRead),
}

fn reply(msg: &str) -> Option<ReadOut> {
    Some(ReadOut::Reply(super::err(msg)))
}

/// Python `str.splitlines()`un `\n` dışında böldüğü karakterler.
fn odd_separator(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    })
}

fn unsafe_number(v: &Json) -> bool {
    match v {
        Json::Float(f) => !f.is_finite(),
        Json::BigInt(_) => true,
        Json::Array(a) => a.iter().any(unsafe_number),
        Json::Object(m) => m.values().any(unsafe_number),
        _ => false,
    }
}

fn raw_event(ln: &str) -> Json {
    let mut m = Map::new();
    m.insert("role".into(), "system".into());
    m.insert("kind".into(), "raw".into());
    m.insert("text".into(), ln.into());
    Json::Object(m)
}

/// `read_io(cfg, rel, offset)`: `reviews` = kimliğin `reviews/` dizini. `None` = Python'a.
pub fn read_io(reviews: &Path, rel: &str, offset: i64) -> Option<ReadOut> {
    if rel.is_empty() || rel.contains('\0') {
        return reply("path required");
    }
    let mut rel = rel.to_string();
    if rel.ends_with(".md") {
        rel = io_path_for(&rel);
    }
    if !rel.ends_with(IO_SUFFIX) {
        return reply("not an io log");
    }
    let root = realpath(reviews);
    let cand: PathBuf = if rel.starts_with('/') {
        PathBuf::from(&rel)
    } else {
        reviews.join(&rel)
    };
    if rel.replace('\\', "/").split('/').any(|c| c == "..") {
        return reply("path outside reviews");
    }
    let full = realpath(&cand);
    // `startswith(root + os.sep)`: yol bileşeni sınırı
    if !(full.starts_with(&root) && full != root) {
        return reply("path outside reviews");
    }
    if !std::fs::metadata(&full).is_ok_and(|m| m.is_file()) {
        return reply("not found");
    }
    let rel_out = full.strip_prefix(&root).ok()?.to_str()?.to_string();
    let size = std::fs::metadata(&full).ok()?.len();
    let mut off = offset;
    let mut reset = false;
    if off < 0 || off as u64 > size {
        off = 0;
        reset = true;
    }
    let mut off = off as u64;
    if size - off > LIVE_READ_BYTES {
        off = size - LIVE_READ_BYTES;
        reset = true;
    }
    let mut f = std::fs::File::open(&full).ok()?;
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut buf = Vec::new();
    f.take(size - off).read_to_end(&mut buf).ok()?;
    let mut data: &[u8] = &buf;
    if reset && off > 0 {
        data = match data.iter().position(|&b| b == b'\n') {
            Some(nl) => &data[nl + 1..],
            None => &[],
        };
        off = size - data.len() as u64;
    }
    data = match data.iter().rposition(|&b| b == b'\n') {
        Some(end) => &data[..=end],
        None => &[],
    };
    let text = String::from_utf8_lossy(data);
    if odd_separator(&text) {
        return None;
    }
    let mut events = Vec::new();
    for ln in text.split('\n') {
        if py::strip(ln).is_empty() {
            continue;
        }
        let ev = match Json::parse(ln) {
            Ok(v @ Json::Object(_)) => v,
            Ok(_) => raw_event(ln),
            // Python'un kabul ettiği biçimler (NaN/Infinity, eşlenmemiş vekil kaçışı) ve `RecursionError` Python'a
            Err(e) => {
                let l = ln.to_ascii_lowercase();
                if e.msg == "çok derin"
                    || ln.contains("NaN")
                    || ln.contains("Infinity")
                    || l.contains("\\ud")
                    || ln.bytes().filter(|b| matches!(b, b'[' | b'{')).count() > 100
                {
                    return None;
                }
                raw_event(ln)
            }
        };
        if unsafe_number(&ev) {
            return None;
        }
        events.push(ev);
    }
    Some(ReadOut::Ok(IoRead {
        events,
        offset: (off + data.len() as u64) as i64,
        size: size as i64,
        reset: reset || off == 0,
        path: rel_out,
    }))
}

fn msg(role: &str, text: &str, kind: &str) -> Json {
    let mut m = Map::new();
    m.insert("role".into(), role.into());
    m.insert("text".into(), text.into());
    m.insert("kind".into(), kind.into());
    Json::Object(m)
}

/// `io_to_messages(events)`: IO olayları -> sohbet iletileri.
pub fn io_to_messages(events: &[Json]) -> Vec<Json> {
    let mut msgs: Vec<Json> = Vec::new();
    let mut streamed = false;
    for ev in events {
        let Some(ev) = ev.as_object() else { continue };
        let role = if ev.get("role").is_some_and(Json::truthy) {
            py::str_or_empty(ev.get("role"))
        } else {
            "system".to_string()
        };
        let kind = py::str_or_empty(ev.get("kind"));
        let text = py::str_or_empty(ev.get("text"));
        if text.is_empty() {
            continue;
        }
        let last_delta = |m: &[Json]| {
            m.last().and_then(Json::as_object).is_some_and(|l| {
                l.get("role").and_then(Json::as_str) == Some("assistant")
                    && l.get("kind").and_then(Json::as_str) == Some("delta")
            })
        };
        match (role.as_str(), kind.as_str()) {
            ("assistant", "delta") => {
                streamed = true;
                if last_delta(&msgs) {
                    if let Some(Json::Object(l)) = msgs.last_mut() {
                        let cur = l.get("text").and_then(Json::as_str).unwrap_or("");
                        let joined = format!("{cur}{text}");
                        l.insert("text".into(), joined.into());
                    }
                } else {
                    msgs.push(msg("assistant", &text, "delta"));
                }
            }
            ("assistant", "result") => {
                if streamed {
                    continue;
                }
                let (ans, _e) = extract_text("evren", &text);
                let shown = if ans.is_empty() {
                    text.as_str()
                } else {
                    ans.as_str()
                };
                msgs.push(msg("assistant", shown, "result"));
            }
            ("assistant", "reasoning") => msgs.push(msg("system", &text, "reasoning")),
            ("user" | "assistant" | "tool" | "system", _) => msgs.push(msg(&role, &text, &kind)),
            _ => msgs.push(msg("system", &text, &kind)),
        }
    }
    msgs
}
