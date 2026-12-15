//! C8d dilim 38 (rsstew; ortak crate: `cops-steward-engine` `give_directive` ve rsproc `cops-cli` `steward answer` kullanır): `qa_log.append_qa` (soru-cevabın kalıcı kaydı: `<local_path>-prv/SORU-CEVAP.md` dosyasına TEK SATIR; dosya yoksa oluşturulmaz,
//! hata asla yükselmez, satır sonları boşluğa iner, `O_APPEND` tek `write`). Anahtar KAPALI: çağıran gerçek bağ (`give_directive`, `_answer_by`) sonraki iş.
use cops_review_core::py::{collapse_ws, strip};
use std::io::Write;
use std::path::PathBuf;

pub const FILENAME: &str = "SORU-CEVAP.md";
const MAX: usize = 600;

/// py `qa_path`.
pub fn qa_path(local_path: &str) -> Option<PathBuf> {
    let lp = strip(local_path).trim_end_matches('/');
    if lp.is_empty() {
        return None;
    }
    Some(PathBuf::from(format!("{lp}-prv")).join(FILENAME))
}

/// py `append_qa(local_path, kind, actor, text, ref=, now=)`: `true` = yazıldı. `now` epoch saniye (yerel saat).
pub fn append_qa(
    local_path: &str,
    kind: &str,
    actor: &str,
    text: &str,
    ref_: &str,
    now: f64,
) -> bool {
    use chrono::TimeZone;
    let Some(p) = qa_path(local_path).filter(|p| p.is_file()) else {
        return false;
    };
    let stamp = chrono::Local
        .timestamp_opt(now.floor() as i64, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default();
    let mut body = collapse_ws(text);
    if body.chars().count() > MAX {
        body = format!("{}…", body.chars().take(MAX - 1).collect::<String>());
    }
    let or_q = |s: String| if s.is_empty() { "?".to_string() } else { s };
    let mut line = format!(
        "- {stamp} [{}] {}",
        or_q(collapse_ws(kind)),
        or_q(collapse_ws(actor))
    );
    if !ref_.is_empty() {
        line.push_str(&format!(" ({})", collapse_ws(ref_)));
    }
    line.push_str(&format!(": {body}\n"));
    std::fs::OpenOptions::new()
        .append(true)
        .open(&p)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .is_ok()
}
