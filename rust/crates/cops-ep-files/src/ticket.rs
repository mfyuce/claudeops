//! `read_ticket.py`: bilet = base64url(json{n,p,h,e}) + "." + HMAC-SHA256(token, "claudeops-read-ticket:" + gövde).
use cops_auth::{ct_eq, Token};
use std::path::Path;

pub const TTL_SECONDS: u64 = 1800;
pub const MAX_TICKET: usize = 8192; // PATH_MAX yolun base64 hali + ad + kimlik (py read_ticket ile ayni, F10-7)
const ALPHA: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// `base64.urlsafe_b64encode(..).rstrip("=")`.
pub fn b64(b: &[u8]) -> String {
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            o.push(ALPHA[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    o
}

/// Katı çözüm (imza önce doğrulandığından gövde her zaman bizim yazdığımız alfabedir).
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut o = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for ch in s.bytes() {
        let v = ALPHA.iter().position(|&a| a == ch)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            o.push((acc >> bits & 0xff) as u8);
        }
    }
    Some(o)
}

fn sig(token: &Token, body: &str) -> Option<String> {
    let mut m = b"claudeops-read-ticket:".to_vec();
    m.extend_from_slice(body.as_bytes());
    token.hmac(&m).map(|d| b64(&d))
}

pub fn issue(token: &Token, name: &str, path: &str, host: &str, now: u64) -> Option<String> {
    let q = |v: &str| serde_json::Value::from(v).to_string();
    // Python `json.dumps(..., separators=(",", ":"), ensure_ascii=False)` anahtar sırası: n, p, h, e.
    let j = format!(
        "{{\"n\":{},\"p\":{},\"h\":{},\"e\":{}}}",
        q(name),
        q(path),
        q(host),
        now + TTL_SECONDS
    );
    let body = b64(j.as_bytes());
    let s = sig(token, &body)?;
    Some(format!("{body}.{s}"))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Verified {
    pub name: String,
    pub path: String,
    pub host: String,
}

pub fn verify(token: &Token, ticket: &str, now: u64) -> Option<Verified> {
    if ticket.is_empty() || ticket.len() > MAX_TICKET {
        return None;
    }
    let (body, s) = ticket.split_once('.')?;
    if !ct_eq(s.as_bytes(), sig(token, body)?.as_bytes()) {
        return None;
    }
    let d: serde_json::Value = serde_json::from_slice(&unb64(body)?).ok()?;
    if d.get("e")?.as_i64()? < now as i64 {
        return None;
    }
    let get = |k: &str| d.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let (name, path, host) = (get("n")?, get("p")?, get("h")?);
    (!name.is_empty() && !path.is_empty()).then_some(Verified { name, path, host })
}

const IMAGE_EXTS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif"];

/// Python `urllib.parse.unquote` (UTF-8, `errors=replace`).
fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                o.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// `read_ticket.resolve_url_path`.
pub fn resolve_url_path(doc_path: &str, url_rest: &str) -> Option<String> {
    let rel = unquote(url_rest);
    let base = Path::new(doc_path)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    if rel == base {
        return Some(doc_path.to_string());
    }
    if rel.is_empty() || rel.contains('\0') || rel.contains('\\') || rel.starts_with('/') {
        return None;
    }
    let segs: Vec<&str> = rel.split('/').collect();
    if segs.iter().any(|s| matches!(*s, "" | "." | "..")) {
        return None;
    }
    let last = segs[segs.len() - 1];
    let ext = last
        .rsplit_once('.')
        .filter(|(h, _)| !h.is_empty())
        .map(|(_, e)| e.to_lowercase())?;
    if !IMAGE_EXTS.contains(&ext.as_str()) {
        return None;
    }
    let dir = Path::new(doc_path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(
        Path::new(&dir)
            .join(segs.join("/"))
            .to_string_lossy()
            .into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tamper() {
        let t = Token::new("tok");
        let tk = issue(&t, "ad", "/x/ç.md", "local", 1000).unwrap();
        let v = verify(&t, &tk, 1000).unwrap();
        assert_eq!(
            (v.name.as_str(), v.path.as_str(), v.host.as_str()),
            ("ad", "/x/ç.md", "local")
        );
        assert!(
            verify(&t, &tk, 1000 + TTL_SECONDS + 1).is_none(),
            "süre doldu"
        );
        assert!(verify(&Token::new("baska"), &tk, 1000).is_none());
        let mut bad = tk.clone();
        bad.insert(3, 'A');
        assert!(verify(&t, &bad, 1000).is_none());
        assert!(verify(&Token::new(""), &tk, 1000).is_none());
    }

    /// Python `read_ticket.issue("tok","ad","/x/ç \"q\".md","local",now=4e9)` çıktısı (bayt bayt).
    #[test]
    fn issue_matches_python_bytes() {
        let t = Token::new("tok");
        assert_eq!(
            issue(&t, "ad", "/x/ç \"q\".md", "local", 4_000_000_000).unwrap(),
            "eyJuIjoiYWQiLCJwIjoiL3gvw6cgXCJxXCIubWQiLCJoIjoibG9jYWwiLCJlIjo0MDAwMDAxODAwfQ.DJnbTTyydzHx0AqU90l7vlxnM0zzWUBCbel-MncvNFs"
        );
    }

    #[test]
    fn url_path_rules() {
        let d = "/p/doc/a.tex";
        assert_eq!(resolve_url_path(d, "a.tex").as_deref(), Some(d));
        assert_eq!(
            resolve_url_path(d, "figs/F%201.PNG").as_deref(),
            Some("/p/doc/figs/F 1.PNG")
        );
        for bad in [
            "",
            "../x.png",
            "/x.png",
            "figs//x.png",
            "a\\b.png",
            "x.txt",
            "./x.png",
            "x.png%00",
        ] {
            assert_eq!(resolve_url_path(d, bad), None, "{bad}");
        }
    }
}
