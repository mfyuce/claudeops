//! `GET /api/steward/log?n=&steward=` (web_steward.py `http_log` + steward.py `tail_log`): yalnız `log.jsonl` dosyası (DB
//! kipinde de dosya).
use crate::store;
use cops_state::{pycompat, Json, StateDocs};

/// Bundan büyük günlük Python'a (normalde 5 MiB'de devrilir).
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Python metin kipinin satırları (evrensel satır sonu: yalnız `\n`, `\r\n`, `\r`).
fn lines(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < data.len() {
        if data[i] == b'\n' || data[i] == b'\r' {
            out.push(&data[start..i]);
            i += 1 + usize::from(data[i] == b'\r' && data.get(i + 1) == Some(&b'\n'));
            start = i;
        } else {
            i += 1;
        }
    }
    if start < data.len() {
        out.push(&data[start..]);
    }
    out
}

pub fn answer(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    // `int(g("n","50"))`; ValueError -> 50
    let n = store::param(raw_query, "n")
        .map_or(Some(50), |v| {
            pycompat::parse_int(&v).map(|n| n.saturating_i64())
        })
        .unwrap_or(50)
        .clamp(1, 500) as usize;
    let path = store::root(docs, &sid).join("log.jsonl");
    let data = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() > MAX_BYTES => return None,
        Ok(m) if m.is_file() => std::fs::read(&path).unwrap_or_default(),
        _ => Vec::new(),
    };
    let all = lines(&data);
    let mut entries = Vec::new();
    for line in &all[all.len().saturating_sub(n)..] {
        // geçersiz UTF-8 satır Python'da da atlanır
        let Ok(text) = std::str::from_utf8(line) else {
            continue;
        };
        if text.trim_matches([' ', '\t']).is_empty() {
            continue;
        }
        // Rust'ın reddettiği satırı Python kabul edebilir (eşlenmemiş vekil, derinlik): karar Python'un
        let v = Json::parse(text).ok()?;
        if store::has_big_int(&v) {
            return None;
        }
        if v.as_object().is_some() {
            entries.push(v);
        }
    }
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("entries", Json::Array(entries)),
    ]))
}
