//! `GET /api/steward/review/file` ve `review/io` (web_review.py `read_review_file` / `read_io`): kimliğin `reviews/` ağacı
//! altındaki dosyaları okur. Yol kaçışı denetimi Python ile aynı (`realpath`, `..`, NUL, sembolik bağ). Python'a bırakma:
//! okunamayan/çok büyük dosya, Python'un satırlarını farklı bölebileceği ya da Rust'ın ayrıştıramadığı io satırı.
use crate::{review, store};
use cops_state::paths::realpath;
use cops_state::{pycompat, Json, StateDocs};
use std::path::{Path, PathBuf};

/// `FILE_MAX_CHARS` (web_review.py).
const FILE_MAX_CHARS: usize = 200_000;
/// `LIVE_READ_BYTES`.
const LIVE_READ_BYTES: u64 = 512 * 1024;
/// Bundan büyük dosya Python'a.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const IO_SUFFIX: &str = ".io.jsonl";

enum Checked {
    Done(Json),
    Ok { full: PathBuf, rel: String },
}

/// Ortak yol denetimi. `allow_root`: `full == root` kabul (yalnız `read_review_file`).
fn check(root: &Path, reviews: &Path, rel: &str, allow_root: bool) -> Option<Checked> {
    let root_real = realpath(reviews);
    let cand = if rel.starts_with('/') {
        PathBuf::from(rel)
    } else {
        reviews.join(rel)
    };
    if rel.replace('\\', "/").split('/').any(|c| c == "..") {
        return Some(Checked::Done(store::error("path outside reviews")));
    }
    let full = realpath(&cand);
    let inside =
        (full.starts_with(&root_real) && full != root_real) || (allow_root && full == root_real);
    // `startswith(root + os.sep)`: yol bileşeni sınırı (Path::starts_with bileşen bazlıdır)
    if !inside {
        return Some(Checked::Done(store::error("path outside reviews")));
    }
    if !std::fs::metadata(&full).is_ok_and(|m| m.is_file()) {
        return Some(Checked::Done(store::error("not found")));
    }
    let rel_out = full.strip_prefix(&root_real).ok()?.to_str()?.to_string();
    let _ = root;
    Some(Checked::Ok { full, rel: rel_out })
}

fn rel_arg(raw_query: &str) -> Option<Result<String, Json>> {
    let rel = store::param(raw_query, "path").unwrap_or_default();
    if rel.is_empty() || rel.contains('\0') {
        return Some(Err(store::error("path required")));
    }
    Some(Ok(rel))
}

pub fn file(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let (_, root) = match review::reviewer(docs, raw_query)? {
        Ok(x) => x,
        Err(e) => return Some(e),
    };
    let rel = match rel_arg(raw_query)? {
        Ok(r) => r,
        Err(e) => return Some(e),
    };
    let (full, rel_out) = match check(&root, &root.join("reviews"), &rel, true)? {
        Checked::Done(j) => return Some(j),
        Checked::Ok { full, rel } => (full, rel),
    };
    if std::fs::metadata(&full).ok()?.len() > MAX_BYTES {
        return None;
    }
    let bytes = std::fs::read(&full).ok()?; // OSError -> Python (`{"ok": false, "error": str(e)}`)
                                            // metin kipi: evrensel satır sonu (`\r\n`, `\r` -> `\n`), `errors="replace"`
    let text = String::from_utf8_lossy(&bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(FILE_MAX_CHARS).collect();
    let truncated = chars.next().is_some();
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("path", Json::from(rel_out.as_str())),
        ("text", Json::from(head.as_str())),
        ("truncated", Json::Bool(truncated)),
    ]))
}

/// Python `str.splitlines()`un `\n` dışında böldüğü karakterler: bunlar varsa satır bölme Python'a.
fn odd_separator(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    })
}

pub fn io(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let (_, root) = match review::reviewer(docs, raw_query)? {
        Ok(x) => x,
        Err(e) => return Some(e),
    };
    let mut rel = match rel_arg(raw_query)? {
        Ok(r) => r,
        Err(e) => return Some(e),
    };
    if let Some(stem) = rel.strip_suffix(".md") {
        rel = format!("{stem}{IO_SUFFIX}");
    }
    if !rel.ends_with(IO_SUFFIX) {
        return Some(store::error("not an io log"));
    }
    let (full, rel_out) = match check(&root, &root.join("reviews"), &rel, false)? {
        Checked::Done(j) => return Some(j),
        Checked::Ok { full, rel } => (full, rel),
    };
    let size = std::fs::metadata(&full).ok()?.len();
    if size > MAX_BYTES {
        return None;
    }
    let off_arg = store::param(raw_query, "offset").unwrap_or_else(|| "0".into());
    let mut off = pycompat::parse_int(&off_arg).map_or(0, |n| n.saturating_i64());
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
    let all = std::fs::read(&full).ok()?;
    if all.len() as u64 != size {
        return None; // okurken değişti
    }
    let mut data: &[u8] = &all[off as usize..];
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
        if pycompat::strip(ln).is_empty() {
            continue;
        }
        let ev = match Json::parse(ln) {
            Ok(v @ Json::Object(_)) => v,
            Ok(_) => store::object([
                ("role", Json::from("system")),
                ("kind", Json::from("raw")),
                ("text", Json::from(ln)),
            ]),
            // Python `json.loads` reddedince ham olay yazar (`ValueError`): Rust'ın reddi Python'un da reddi sayılır, ama Python'un
            // kabul ettiği biçimler (NaN/Infinity, eşlenmemiş vekil kaçışı) ve `RecursionError` (derin iç içelik) Python'a
            Err(e) => {
                let ln_l = ln.to_ascii_lowercase();
                if e.msg == "çok derin"
                    || ln.contains("NaN")
                    || ln.contains("Infinity")
                    || ln_l.contains("\\ud")
                    || ln.bytes().filter(|b| matches!(b, b'[' | b'{')).count() > 100
                {
                    return None;
                }
                store::object([
                    ("role", Json::from("system")),
                    ("kind", Json::from("raw")),
                    ("text", Json::from(ln)),
                ])
            }
        };
        if store::unsafe_number(&ev) {
            return None;
        }
        events.push(ev);
    }
    Some(store::object([
        ("events", Json::Array(events)),
        ("offset", Json::Int((off + data.len() as u64) as i64)),
        ("size", Json::Int(size as i64)),
        ("reset", Json::Bool(reset || off == 0)),
        ("ok", Json::Bool(true)),
        ("path", Json::from(rel_out.as_str())),
    ]))
}
