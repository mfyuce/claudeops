//! C7 dilim 9a: `chat_backup` SAF çekirdeği (Python `periodic.py` "chat_backup" bölümü: `redact`, `_local_sources` ve alt kaynak
//! üreticileri, `_walk_files`, `_safe_rel`, `_group_of`, `_group_repo`, `_dest_marks`, `plan_chat_backup`, `_day_of`, `_is_db` + `_write_changed`
//! içindeki bayt hazırlığı [`prepare`]). Git, ağ, push, uzak çekme, budama, INDEX ve hedef repoya YAZMA yok (dilim 9b). Dosya sistemi
//! yalnız OKUNUR (dizin tarama + stat); sır içeren dosya içeriği bu modülde yalnız çağıranın verdiği baytlardır.
//! Ortam enjekte edilir ([`Env`]): ev dizini, `CLAUDEOPS_DIR`, `REPO_DIR`, makine adı, değnekçi review kökleri; gerçek `~/.claude`a dokunulmaz.
//! Sır DEĞERİ hiçbir hata/iletiye girmez (hatalar [`Unsupported`], değer taşımaz). Python'un istisna fırlatacağı ya da biçimini
//! bilmediğimiz kenarlar (UTF-8 olmayan dosya adı, `~kullanıcı` yolu, dize olmayan repo yolu) [`Unsupported`] ile Python'a bırakılır.
//! Bu modül hiçbir işe/READY listesine bağlı DEĞİL (copsd bağı sonra).
use crate::memory_prv::realpath;
use crate::schedule::Unsupported;
use cops_state::json::Json;
use fancy_regex::{Regex, RegexBuilder};
use std::collections::{BTreeMap, HashMap};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::LazyLock;

type R<T> = Result<T, Unsupported>;

/// Python `_REDACT`.
pub const REDACT: &str = "[GİZLİ-MASKELENDİ]";
/// Python `MASK_VER` (`_PEM_VER` + PEM kalıpları + `SECRET_RES` kalıp metinlerinin sha256'sı, ilk 12 hane); test Python ile eşitliği doğrular.
pub const MASK_VER: &str = "1b4ed38c9f03";
/// Python `CHUNK_MB`.
pub const CHUNK_MB: u64 = 45;
const TEXT_EXT: [&str; 2] = [".jsonl", ".jsonl.zst"];
const BIN_EXT: [&str; 4] = [".db", ".sqlite", ".pb", ".json"];
const MEM_SKIP: [&str; 4] = ["-shm", ".tmp", ".lock", ".swp"];
/// Python `_DEST_PFX`.
pub const DEST_PFX: &str = "dest:";

// ------------------------------------------------------------------ sır maskesi

// Özel anahtar maskesi (Python `_mask_pem`; kural ayrıntısı Python yorumunda). Uzaklıklar Python gibi KARAKTER sayılır, konumlar bayt.
/// `_PEM_NEAR`.
const PEM_NEAR: usize = 32768;
/// `_PEM_MAX`.
const PEM_MAX: usize = 512 * 1024;
/// `_PEM_LINE`.
const PEM_LINE: usize = 80;

fn rx(p: &str) -> regex::Regex {
    regex::Regex::new(p).expect("pem kalibi")
}

// `BLOCK`: PGP
static PEM_BEGIN_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| rx(r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----"));
static PEM_END_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| rx(r"-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----"));
static PEM_RUN_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    rx(
        r"((?:[A-Za-z0-9+/]|\\{1,8}/|\\{1,8}u00(?:2[bBfF]))+(?:=|\\{1,8}u003[dD]){0,3})|\\{1,8}(?:u[0-9a-fA-F]{4}|[nrtbf])",
    )
});
static PEM_ESC_RE: LazyLock<regex::Regex> = LazyLock::new(|| rx(r"\\{1,8}(?:/|u00[0-9a-fA-F]{2})"));
static PEM_NL_RE: LazyLock<regex::Regex> = LazyLock::new(|| rx(r"\\{1,8}n|\n"));
static PEM_DIGITS_RE: LazyLock<regex::Regex> = LazyLock::new(|| rx(r"\d+"));
static PEM_BLANKS_RE: LazyLock<regex::Regex> = LazyLock::new(|| rx(r"[ \t]+"));

/// `_PEM_BODY_RE` (`match`: `^`; `$` = `\z`, `\n` zaten ileri bakış sınıfında). Her döngü adımı atomik: döngüden sonraki her şey
/// isteğe bağlı olduğundan geri izlenmez, atomik grup aynı eşleşmeyi verir ve VM yığınını (`fancy-regex` `MAX_STACK`) doldurmaz.
static PEM_BODY_RE: LazyLock<Regex> = LazyLock::new(|| {
    // Python `\s` `\x1c-\x1f`i de kapsar.
    const SEP: &str = r#"(?:\\[nrt]|\\u2192|(?:\\u001b|\x1b)\[[0-9;]{0,12}m|\\(?![nrt])|[\s\x1c-\x1f"'`+>|│→:#\-]|,(?=[ \t\\"']*(?:\\[nr]|[\r\n]))|\d{1,6}(?=\\{1,8}(?:t|u2192)|[\s\x1c-\x1f:→|\-]))"#;
    const B64: &str = r"(?:[A-Za-z0-9+/=]|\\{1,8}/|\\{1,8}u00(?:2[bBfF]|3[dD]))";
    let p = [
        r"^(?:(?>",
        SEP,
        r"{0,200}(?:(?:Proc-Type|DEK-Info): ?[A-Za-z0-9,\-]+|(?:Version|Comment|Charset|MessageID): ?",
        r#"[^\r\n\\"]{0,200})))*(?:(?:(?>"#,
        SEP,
        r"{0,200}",
        B64,
        r"{16,}))+(?:(?:\\{1,8}r)?(?:\\{1,8}n|\r?\n)",
        B64,
        r#"{1,63}(?=[ \t]*(?:["'\\\r\n]|\z)))?)?"#,
    ]
    .concat();
    RegexBuilder::new(&p)
        .backtrack_limit(usize::MAX)
        .build()
        .expect("pem govde kalibi")
});

/// `p`den `n` karakter ileri (metin sonunda durur).
fn chars_fwd(t: &str, p: usize, n: usize) -> usize {
    t[p..].char_indices().nth(n).map_or(t.len(), |(i, _)| p + i)
}

/// `p`den `n` karakter geri (metin başında durur).
fn chars_back(t: &str, p: usize, n: usize) -> usize {
    match n.checked_sub(1) {
        None => p,
        Some(k) => t[..p].char_indices().rev().nth(k).map_or(0, |(i, _)| i),
    }
}

/// `b - a <= n` (karakter).
fn chars_within(t: &str, a: usize, b: usize, n: usize) -> bool {
    b - a <= n || (b - a <= n * 4 && t[a..b].chars().count() <= n)
}

/// `_pem_bodylike` (`run` koşu kalıbından geldiği için kaçışlar `/` olunca ASCII).
fn pem_bodylike(run: &str, bounded: bool) -> bool {
    if run.len() < 16 {
        return false;
    }
    let t = PEM_ESC_RE.replace_all(run, "/");
    let lower = t.chars().any(|c| c.is_lowercase());
    let upper = t.chars().any(|c| c.is_uppercase());
    if !(lower && upper) {
        return false;
    }
    let n = t.chars().count();
    n >= 40 || (bounded && n >= 16 && !t.chars().all(char::is_alphabetic))
}

/// `_PEM_PIECE_GAP`: parça önceki maskeden (ya da BEGIN'den) en çok bu kadar uzakta.
const PEM_PIECE_GAP: usize = 1024;

/// `_pem_piece`: `text[s..e]` tek başına satır olan anahtar parçası mı: 16+, büyük+küçük harf ve rakam/`+`/`=`; `toolu_...` gibi
/// ekli kimlik değil (`_PEM_PIECE_BEFORE_RE`: koşudan önce ayraç).
fn pem_piece(text: &str, s: usize, e: usize) -> bool {
    let t = PEM_ESC_RE.replace_all(&text[s..e], "/");
    if t.chars().count() < 16
        || !t.chars().any(char::is_uppercase)
        || !t.chars().any(char::is_lowercase)
        || !t
            .chars()
            .any(|c| c.is_ascii_digit() || c == '+' || c == '=')
    {
        return false;
    }
    let closes = matches!(
        text[e..].chars().next(),
        None | Some('"' | '\'' | '\\' | '\r' | '\n' | '<')
    );
    let mut before = text[..s].chars().rev();
    closes
        && match before.next() {
            Some('"' | '\'' | '>' | '|' | '→' | ':' | '\u{1c}'..='\u{1f}') => true,
            Some(c) if c.is_whitespace() => true,
            Some('n' | 'r' | 't') => before.next() == Some('\\'),
            _ => false,
        }
}

/// `_pem_prefix`.
fn pem_prefix(text: &str, lo: usize, at: usize) -> String {
    let start = chars_back(text, at, 400);
    let from = lo.max(start);
    let seg = if from < at { &text[from..at] } else { "" };
    // Python: `at - len(seg) + m.end()` (seg = text[max(lo, at-400):at]) = son satır sonunun mutlak bitişi
    let lo = PEM_NL_RE
        .find_iter(seg)
        .last()
        .map_or(lo, |m| lo.max(from + m.end()));
    let from = lo.max(start);
    let seg = if from < at { &text[from..at] } else { "" };
    let s = PEM_DIGITS_RE.replace_all(seg, "0");
    let s = PEM_BLANKS_RE.replace_all(&s, " ");
    let skip = s.chars().count().saturating_sub(12);
    s.chars().skip(skip).collect()
}

/// `_pem_scan`: BEGIN'den (`pos`) sonra maskelenecek gövde koşuları.
fn pem_scan(
    text: &str,
    pos: usize,
    body_end: usize,
    stop: usize,
    bounded: bool,
    out: &mut Vec<(usize, usize)>,
) {
    let mut limit = stop.min(chars_fwd(text, body_end, PEM_NEAR));
    let max_end = chars_fwd(text, pos, PEM_MAX);
    // son gövde satırının öneki; artık satır maskelenince None
    let mut prefix: Option<String> = None;
    let (mut last_end, mut at) = (pos, pos);
    // (e, e + PEM_NEAR): `e` hep ilerlediği için bir sonraki değer buradan artımlı bulunur
    let mut near_at: Option<(usize, usize)> = None;
    while at <= limit {
        let Some(mut caps) = PEM_RUN_RE.captures_at(&text[..limit], at) else {
            return;
        };
        let (start, end) = caps.get(0).map_or((at, at), |m| (m.start(), m.end()));
        if end == limit && limit < stop {
            // koşu pencere sınırında bölünmesin
            if let Some(c) = PEM_RUN_RE.captures_at(&text[..stop], start) {
                if c.get(0).is_some_and(|m| m.start() == start) {
                    caps = c;
                }
            }
        }
        at = caps.get(0).map_or(end, |m| m.end());
        let Some(g) = caps.get(1) else {
            continue;
        };
        let (run, s, e) = (g.as_str(), g.start(), g.end());
        let inside = s < body_end;
        if pem_bodylike(run, bounded || inside)
            || (!inside && chars_within(text, last_end, s, PEM_PIECE_GAP) && pem_piece(text, s, e))
        {
            if !inside {
                out.push((s, e));
            }
            prefix = Some(pem_prefix(text, last_end, s));
            last_end = e;
            if PEM_ESC_RE.replace_all(run, "/").chars().count() <= PEM_LINE {
                let near = match near_at {
                    Some((pe, pf)) => chars_fwd(text, pf, text[pe..e].chars().count()),
                    None => chars_fwd(text, e, PEM_NEAR),
                };
                near_at = Some((e, near));
                limit = stop.min(max_end).min(limit.max(near));
            }
        } else if let Some(p) = prefix.as_deref().filter(|_| !inside) {
            let plen = p.chars().count();
            let near =
                chars_within(text, last_end, s, plen + 8) && PEM_NL_RE.is_match(&text[last_end..s]);
            let closes = matches!(
                text[e..].chars().next(),
                None | Some('"' | '\'' | '\\' | '\r' | '\n' | '<')
            );
            if (near || plen >= 4) && closes && pem_prefix(text, last_end, s) == p {
                out.push((s, e));
                prefix = None;
            }
        }
    }
}

/// `_mask_pem`: `(yeni metin, kesilen parça sayısı)`.
fn mask_pem(text: &str) -> R<(String, usize)> {
    let begins: Vec<(usize, usize)> = PEM_BEGIN_RE
        .find_iter(text)
        .map(|m| (m.start(), m.end()))
        .collect();
    if begins.is_empty() {
        return Ok((text.to_string(), 0));
    }
    let ends: Vec<(usize, usize)> = PEM_END_RE
        .find_iter(text)
        .map(|m| (m.start(), m.end()))
        .collect();
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    let (mut done, mut j) = (0usize, 0usize);
    for (i, &(b0, b1)) in begins.iter().enumerate() {
        if b0 < done {
            continue;
        }
        while j < ends.len() && ends[j].0 < b1 {
            j += 1;
        }
        let end = ends.get(j).copied();
        let near = end.is_some_and(|(e0, _)| chars_within(text, b1, e0, PEM_NEAR));
        if let Some((e0, e1)) = end {
            if near && !text[b1..e0].contains("\n{") {
                cuts.push((b0, e1));
                done = e1;
                continue;
            }
        }
        let next = begins.get(i + 1).map_or(text.len(), |b| b.0);
        let stop = next.min(end.map_or(text.len(), |(e0, _)| e0));
        let body_end = PEM_BODY_RE
            .find(&text[b1..stop])
            .map_err(|_| Unsupported)?
            .map_or(b1, |m| b1 + m.end());
        cuts.push((b0, body_end));
        let bounded = near && end.is_some_and(|(e0, _)| e0 == stop);
        pem_scan(text, b1, body_end, stop, bounded, &mut cuts);
        done = cuts.last().map_or(done, |c| c.1);
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0usize;
    for &(s, e) in &cuts {
        out.push_str(&text[at..s]);
        out.push_str(REDACT);
        at = e;
    }
    out.push_str(&text[at..]);
    Ok((out, cuts.len()))
}

/// Python `SECRET_RES` (sıra aynı); `bool` = kalıpta grup var (ön ek korunur). Python `\s` `\x1c-\x1f`i de kapsar: açıkça eklendi.
static SECRETS: LazyLock<Vec<(Regex, bool)>> = LazyLock::new(|| {
    let ws = r"[\s\x1c-\x1f]";
    let nws = r"\s\x1c-\x1f";
    let defs: Vec<(String, bool)> = vec![
        (r"sk-ant-[A-Za-z0-9_\-]{8,}".into(), false),
        (r"sk-or-[A-Za-z0-9_\-]{12,}".into(), false),
        (r"evren_llm_[A-Za-z0-9_\-]{8,}".into(), false),
        (r"gsk_[A-Za-z0-9]{8,}".into(), false),
        (r"xai-[A-Za-z0-9]{20,}".into(), false),
        (r"gh[pousr]_[A-Za-z0-9]{20,}".into(), false),
        (r"github_pat_[A-Za-z0-9_]{20,}".into(), false),
        (
            r"sk-(?:proj|svcacct|admin)-[A-Za-z0-9_\-]{20,}".into(),
            false,
        ),
        (r"AIza[0-9A-Za-z_\-]{35}".into(), false),
        (r"xox[abprs]-[A-Za-z0-9\-]{10,}".into(), false),
        (r"hf_[A-Za-z0-9]{30,}".into(), false),
        (r"npm_[A-Za-z0-9]{36}".into(), false),
        (r"ya29\.[A-Za-z0-9_\-]{20,}".into(), false),
        (r"glpat-[A-Za-z0-9_\-]{10,}".into(), false),
        (r"AKIA[0-9A-Z]{16}".into(), false),
        (format!(r"(?i)(bearer{ws}+)[A-Za-z0-9._\-]{{24,}}"), true),
        (
            format!(
                r#"(?i)((?:password|passwd|pwd|parola|şifre)\\*['"]?{ws}*[=:]{ws}*\\*['"])[^'"\n]{{4,}}?(?=\\*['"])"#
            ),
            true,
        ),
        (
            format!(
                r#"(?i)((?:password|passwd|pwd|parola|şifre)\\*['"]?{ws}*[=:]{ws}*\\*['"]?)(?!\[GİZLİ-MASKELENDİ\])[^{nws}'"<>$*,}}\\]{{4,}}"#
            ),
            true,
        ),
    ];
    defs.into_iter()
        .map(|(p, g)| {
            (
                RegexBuilder::new(&p)
                    .backtrack_limit(usize::MAX)
                    .build()
                    .expect("sir kalibi"),
                g,
            )
        })
        .collect()
});

/// Python `redact`: `(yeni metin, değişen yer sayısı)`; gruplu kalıplarda ön ek korunur. Hata yalnız motor sınırında (sır değeri taşımaz).
pub fn redact(text: &str) -> R<(String, usize)> {
    let (mut cur, mut n) = mask_pem(text)?;
    for (rx, grouped) in SECRETS.iter() {
        let mut out = String::with_capacity(cur.len());
        let mut last = 0usize;
        for caps in rx.captures_iter(&cur) {
            let caps = caps.map_err(|_| Unsupported)?;
            let m = caps.get(0).ok_or(Unsupported)?;
            out.push_str(&cur[last..m.start()]);
            if *grouped {
                out.push_str(caps.get(1).map(|g| g.as_str()).unwrap_or(""));
            }
            out.push_str(REDACT);
            last = m.end();
            n += 1;
        }
        out.push_str(&cur[last..]);
        cur = out;
    }
    Ok((cur, n))
}

// ------------------------------------------------------------------ yol yardımcıları

/// Python `os.path.join(a, b)` (b göreli ise `a/b`).
pub(crate) fn pj(a: &str, b: &str) -> String {
    if b.starts_with('/') || a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// `re.sub(r"[^A-Za-z0-9._-]+", "-", s)`.
fn sanitize_host(s: &str) -> String {
    let mut out = String::new();
    let mut in_bad = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
            out.push(c);
            in_bad = false;
        } else if !in_bad {
            out.push('-');
            in_bad = true;
        }
    }
    out
}

/// Python `_safe_rel`: `.git`/`.gitmodules` bileşeni `_` ile başlar (geçerli UTF-8 yolda `backslashreplace` etkisizdir).
pub fn safe_rel(rel: &str) -> String {
    rel.split('/')
        .map(|p| {
            let l = p.to_lowercase();
            if l == ".git" || l == ".gitmodules" {
                format!("_{p}")
            } else {
                p.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Python `_group_of`.
pub fn group_of(prefix: &str) -> String {
    let norm = prefix.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').collect();
    if parts[0] == "memory" && parts.len() > 2 {
        return if parts[2] == "copilot" {
            "claude".into()
        } else {
            parts[2].into()
        };
    }
    let base = if parts.len() > 1 { parts[1] } else { parts[0] };
    let g = base.split('-').next().unwrap_or("");
    if g == "copilot" {
        "claude".into()
    } else {
        g.into()
    }
}

// ------------------------------------------------------------------ yapılandırma

/// Python `cfg` içinden yalnız `_group_repo`nun okuduğu alanlar (`repo_dir`, `repos`).
#[derive(Debug, Clone, Default)]
pub struct Cfg {
    pub repo_dir: Json,
    pub repos: Json,
    /// `max_file_mb` (yoksa/0/boşsa 50).
    pub max_file_mb: Json,
}

impl Cfg {
    pub fn from_json(j: &Json) -> Cfg {
        Cfg {
            repo_dir: j.get("repo_dir").cloned().unwrap_or(Json::Null),
            repos: j.get("repos").cloned().unwrap_or(Json::Null),
            max_file_mb: j.get("max_file_mb").cloned().unwrap_or(Json::Null),
        }
    }

    /// Python `_group_repo`: `repos[group]` ya da (claude için) `repo_dir`; `expanduser`. Dize olmayan doğru değer / `~kullanıcı` = `Unsupported`.
    pub fn group_repo(&self, group: &str, home: &str) -> R<String> {
        let from_repos = match &self.repos {
            Json::Object(m) => m.get(group).cloned().unwrap_or(Json::Null),
            _ => Json::Null,
        };
        let r = if from_repos.truthy() {
            from_repos
        } else if group == "claude" {
            self.repo_dir.clone()
        } else {
            Json::Null
        };
        if !r.truthy() {
            return Ok(String::new());
        }
        let Json::Str(s) = r else {
            return Err(Unsupported);
        };
        expanduser(&s, home)
    }

    /// Python `int(min(float(cfg.get("max_file_mb") or 50), 95.0) * 1024 * 1024)`.
    pub fn limit_bytes(&self) -> R<usize> {
        let mb = if self.max_file_mb.truthy() {
            match &self.max_file_mb {
                Json::Int(i) => *i as f64,
                Json::Float(f) => *f,
                Json::Bool(_) => 1.0,
                _ => return Err(Unsupported),
            }
        } else {
            50.0
        };
        let mb = if mb < 95.0 { mb } else { 95.0 };
        let v = mb * 1024.0 * 1024.0;
        if v.is_nan() || v < 0.0 {
            return Err(Unsupported);
        }
        Ok(v as usize)
    }
}

fn expanduser(p: &str, home: &str) -> R<String> {
    if p == "~" {
        Ok(home.to_string())
    } else if let Some(r) = p.strip_prefix("~/") {
        Ok(pj(home, r))
    } else if p.starts_with('~') {
        Err(Unsupported)
    } else {
        Ok(p.to_string())
    }
}

/// Dışarıdan verilen ortam (Python modül sabitleri + süreç durumu).
#[derive(Debug, Clone)]
pub struct Env {
    /// `os.path.expanduser("~")`.
    pub home: String,
    /// `paths.CLAUDEOPS_DIR`.
    pub claudeops_dir: String,
    /// `paths.REPO_DIR`.
    pub repo_dir: String,
    /// `socket.gethostname()`.
    pub hostname: String,
    /// `_steward_review_sources` çıktısındaki review kökleri (sırayla `reviewer`, `default`; çözülemezse boş).
    pub steward_reviews: Vec<String>,
}

/// Python `_local_sources` demeti.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub src: String,
    pub prefix: String,
    /// `text` | `bin` | `raw` | `mem`.
    pub kind: String,
}

fn src(s: String, p: &str, k: &str) -> Source {
    Source {
        src: s,
        prefix: p.to_string(),
        kind: k.to_string(),
    }
}

/// Python `glob.glob(join(dir, "*", leaf))`: nokta ile başlayan ad `*`e uymaz; `leaf` var olmalı (`lexists`); sıralı tam yollar.
fn glob_star(dir: &str, leaf: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(n) = name.to_str() else { continue };
        if n.starts_with('.') {
            continue;
        }
        let p = pj(&pj(dir, n), leaf);
        if std::fs::symlink_metadata(&p).is_ok() {
            out.push(p);
        }
    }
    out.sort();
    out
}

fn host_of(extract_dir: &str) -> String {
    // basename(dirname(hdir))
    let parent = Path::new(extract_dir)
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("");
    sanitize_host(parent)
}

/// Python `_ucli_chat_roots`: `<home>/work` altında (en çok 5 bileşen derinlik) `.ucli/chat` (sembolik bağ değil); `(yol, ad)` sıralı.
pub fn ucli_chat_roots(home: &str) -> Vec<(String, String)> {
    let top = pj(home, "work");
    let mut out: Vec<(String, String)> = Vec::new();
    fn walk(root: &str, top: &str, home: &str, out: &mut Vec<(String, String)>) {
        let Ok(rd) = std::fs::read_dir(root) else {
            return;
        };
        let mut dirs: Vec<String> = Vec::new();
        for e in rd.flatten() {
            let Some(name) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let p = pj(root, &name);
            if std::fs::metadata(&p).map(|m| m.is_dir()).unwrap_or(false) {
                dirs.push(name);
            }
        }
        let base = Path::new(root)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let chat = pj(root, "chat");
        let chat_is_link = std::fs::symlink_metadata(&chat)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if base == ".ucli" && dirs.iter().any(|d| d == "chat") && !chat_is_link {
            let parent = Path::new(root)
                .parent()
                .and_then(|p| p.to_str())
                .unwrap_or("");
            let rel = parent
                .strip_prefix(home)
                .unwrap_or(parent)
                .trim_start_matches('/')
                .replace('/', "__");
            out.push((chat, rel));
        }
        if root != top {
            let rel = root
                .strip_prefix(top)
                .unwrap_or(root)
                .trim_start_matches('/');
            if rel.matches('/').count() >= 4 {
                return;
            }
        }
        for d in dirs {
            let p = pj(root, &d);
            let is_link = std::fs::symlink_metadata(&p)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(true);
            if !is_link {
                walk(&p, top, home, out);
            }
        }
    }
    walk(&top, &top, home, &mut out);
    out.sort();
    out
}

/// Python `_instance_sources`.
fn instance_sources(env: &Env, mir: &str) -> Vec<Source> {
    let shared = pj(&pj(&env.home, ".claude"), "claudeops");
    let mut roots: Vec<(String, String)> = vec![
        (pj(mir, "ucli-state"), String::new()),
        (pj(&shared, "ucli-state"), String::new()),
    ];
    let mut out = Vec::new();
    let real = |p: &str| realpath(Path::new(p)).to_string_lossy().into_owned();
    if real(&env.claudeops_dir) != real(&shared) {
        let tag = &sha1_hex(real(&env.claudeops_dir).as_bytes())[..8];
        out.push(src(
            pj(&env.claudeops_dir, "ucli_usage"),
            &format!("local/claude-ucli-usage-{tag}"),
            "text",
        ));
        roots.push((pj(&env.claudeops_dir, "ucli-state"), format!("@{tag}")));
    }
    for (root, suffix) in roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .collect();
        names.sort();
        for n in names {
            let d = pj(&root, &n);
            if std::fs::metadata(&d).map(|m| m.is_dir()).unwrap_or(false)
                && !std::fs::symlink_metadata(&d)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
            {
                out.push(src(d, &format!("local/claude-ucli/{n}{suffix}"), "text"));
            }
        }
    }
    out
}

/// Python `_memory_sources`.
fn memory_sources(env: &Env, mir: &str) -> Vec<Source> {
    let home = env.home.as_str();
    let host = {
        let h = sanitize_host(&env.hostname);
        if h.is_empty() {
            "host".to_string()
        } else {
            h
        }
    };
    let mut out = Vec::new();
    for base in [
        pj(&pj(home, ".claude"), "projects"),
        pj(mir, "claude-projects"),
    ] {
        for d in glob_star(&base, "memory") {
            let proj = Path::new(&d)
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            out.push(src(d, &format!("memory/{host}/claude/{proj}"), "mem"));
        }
    }
    for base in [home.to_string(), pj(mir, "codex")] {
        let root = if base == home {
            pj(&base, ".codex")
        } else {
            base.clone()
        };
        out.push(src(
            pj(&root, "memories"),
            &format!("memory/{host}/codex/memories"),
            "mem",
        ));
        out.push(src(
            pj(&root, "memories_1.sqlite"),
            &format!("memory/{host}/codex/memories"),
            "mem",
        ));
    }
    let subs = [
        "antigravity",
        "antigravity-cli",
        "antigravity-ide",
        "antigravity-backup",
    ];
    for base in [pj(home, ".gemini"), pj(mir, "gemini")] {
        for sub in subs {
            out.push(src(
                pj(&pj(&base, sub), "knowledge"),
                &format!("memory/{host}/gemini/{sub}-knowledge"),
                "mem",
            ));
        }
        out.push(src(
            pj(&base, "GEMINI.md"),
            &format!("memory/{host}/gemini/GEMINI"),
            "mem",
        ));
    }
    for hdir in glob_star(mir, "extract") {
        let rh = host_of(&hdir);
        for pr in [pj(&pj(&hdir, ".claude"), "projects"), pj(&hdir, "projects")] {
            for d in glob_star(&pr, "memory") {
                let proj = Path::new(&d)
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                out.push(src(d, &format!("memory/{rh}/claude/{proj}"), "mem"));
            }
        }
        out.push(src(
            pj(&pj(&hdir, ".codex"), "memories"),
            &format!("memory/{rh}/codex/memories"),
            "mem",
        ));
        for sub in subs {
            out.push(src(
                pj(&pj(&pj(&hdir, ".gemini"), sub), "knowledge"),
                &format!("memory/{rh}/gemini/{sub}-knowledge"),
                "mem",
            ));
        }
        out.push(src(
            pj(&pj(&hdir, ".gemini"), "GEMINI.md"),
            &format!("memory/{rh}/gemini/GEMINI"),
            "mem",
        ));
    }
    for cop in [pj(home, ".copilot"), pj(mir, "copilot")] {
        out.push(src(
            pj(&cop, "data.db"),
            &format!("memory/{host}/copilot/data"),
            "mem",
        ));
        out.push(src(
            pj(&cop, "command-history-state.json"),
            &format!("memory/{host}/copilot/data"),
            "mem",
        ));
    }
    out
}

/// Python `_brain_sources`.
fn brain_sources(env: &Env, mir: &str) -> Vec<Source> {
    let subs = [
        "antigravity",
        "antigravity-cli",
        "antigravity-ide",
        "antigravity-backup",
    ];
    let mut out = Vec::new();
    for base in [pj(&env.home, ".gemini"), pj(mir, "gemini")] {
        for s in subs {
            out.push(src(
                pj(&pj(&base, s), "brain"),
                &format!("local/gemini-brain/{s}"),
                "raw",
            ));
        }
    }
    for hdir in glob_star(mir, "extract") {
        let rh = host_of(&hdir);
        for s in subs {
            out.push(src(
                pj(&pj(&pj(&hdir, ".gemini"), s), "brain"),
                &format!("local/gemini-brain-hosts/{rh}/{s}"),
                "raw",
            ));
        }
    }
    out
}

/// Python `_local_sources` (aynı sıra: aynı hedefte mtime'ı yeni olan kazanır, eşitlikte ilk).
pub fn local_sources(env: &Env) -> Vec<Source> {
    let home = env.home.as_str();
    let mir = pj(&pj(&pj(&env.claudeops_dir, "backups"), "chat-mirror"), "");
    let mir = mir.trim_end_matches('/').to_string();
    let stage = pj(&pj(&pj(&env.claudeops_dir, "backups"), "chat-dump"), "");
    let stage = stage.trim_end_matches('/').to_string();
    let dot_claude = pj(home, ".claude");
    let t = "text";
    let mut out: Vec<Source> = vec![
        src(pj(&mir, "claude-projects"), "local/claude-projects", t),
        src(pj(&dot_claude, "projects"), "local/claude-projects", t),
        src(pj(&dot_claude, "history.jsonl"), "local/claude-history", t),
        src(
            pj(&pj(&mir, "codex"), "sessions"),
            "local/codex-sessions",
            t,
        ),
        src(
            pj(&pj(home, ".codex"), "sessions"),
            "local/codex-sessions",
            t,
        ),
        src(pj(&stage, "codex"), "local/codex-dump", t),
        src(pj(&stage, "gemini"), "local/gemini-dump", t),
        src(pj(&mir, "ucli"), "local/claude-ucli", t),
        src(pj(&env.repo_dir, "reviews"), "local/claude-reviews", t),
    ];
    for r in &env.steward_reviews {
        out.push(src(r.clone(), "local/claude-reviews", t));
    }
    out.extend([
        src(
            pj(&pj(&mir, "reviewer"), "claude_cfg-projects"),
            "local/claude-reviewer-projects",
            t,
        ),
        src(
            pj(
                &pj(
                    &pj(
                        &pj(&pj(&env.claudeops_dir, "steward"), "stewards"),
                        "reviewer",
                    ),
                    "claude_cfg",
                ),
                "projects",
            ),
            "local/claude-reviewer-projects",
            t,
        ),
        src(
            pj(&pj(&mir, "reviewer"), "reviews"),
            "local/claude-reviews",
            t,
        ),
        src(
            pj(&pj(&mir, "copilot"), "session-state"),
            "local/copilot-sessions",
            t,
        ),
        src(
            pj(&pj(home, ".copilot"), "session-state"),
            "local/copilot-sessions",
            t,
        ),
        src(pj(&mir, "ucli-usage"), "local/claude-ucli-usage", t),
        src(
            pj(&pj(&dot_claude, "claudeops"), "ucli_usage"),
            "local/claude-ucli-usage",
            t,
        ),
    ]);
    for hdir in glob_star(&mir, "extract") {
        let rh = host_of(&hdir);
        for pr in [pj(&pj(&hdir, ".claude"), "projects"), pj(&hdir, "projects")] {
            out.push(src(pr, &format!("local/claude-{rh}-projects"), t));
        }
        out.push(src(
            pj(&pj(&hdir, ".claude"), "history.jsonl"),
            &format!("local/claude-{rh}-history"),
            t,
        ));
        out.push(src(
            pj(&pj(&hdir, ".codex"), "sessions"),
            &format!("local/codex-{rh}-sessions"),
            t,
        ));
    }
    for (d, n) in ucli_chat_roots(home) {
        out.push(src(d, &format!("local/claude-ucli/{n}"), t));
    }
    out.extend(instance_sources(env, &mir));
    out.extend(memory_sources(env, &mir));
    out.extend(brain_sources(env, &mir));
    out
}

// ------------------------------------------------------------------ dosya taraması

/// Python `_walk_files(src, kind)`: tek dosya ise kendisi; dizinde `os.walk` (sembolik dizine inmez), sıralı.
pub fn walk_files(srcp: &str, kind: &str) -> R<Vec<String>> {
    if std::fs::metadata(srcp)
        .map(|m| m.is_file())
        .unwrap_or(false)
    {
        return Ok(vec![srcp.to_string()]);
    }
    let mut out: Vec<String> = Vec::new();
    fn walk(root: &str, kind: &str, out: &mut Vec<String>) -> R<()> {
        let Ok(rd) = std::fs::read_dir(root) else {
            return Ok(());
        };
        let mut subdirs: Vec<String> = Vec::new();
        for e in rd.flatten() {
            // UTF-8 olmayan ad: Python `surrogateescape` sıralaması bilinmiyor
            let Some(name) = e.file_name().to_str().map(str::to_string) else {
                return Err(Unsupported);
            };
            let p = pj(root, &name);
            let lft = e.file_type().ok();
            let is_link = lft.map(|t| t.is_symlink()).unwrap_or(false);
            let is_dir = if is_link {
                std::fs::metadata(&p).map(|m| m.is_dir()).unwrap_or(false)
            } else {
                lft.map(|t| t.is_dir()).unwrap_or(false)
            };
            if is_dir {
                if !is_link {
                    subdirs.push(p);
                }
                continue;
            }
            let take = match kind {
                "raw" => std::fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false) && !is_link,
                "mem" => {
                    !MEM_SKIP.iter().any(|s| name.ends_with(s))
                        && !name.contains(".pre-update-backup")
                        && !name.contains(".bak-")
                }
                "text" => TEXT_EXT.iter().any(|x| name.ends_with(x)),
                _ => BIN_EXT
                    .iter()
                    .chain(TEXT_EXT.iter())
                    .any(|x| name.ends_with(x)),
            };
            if take {
                out.push(p);
            }
        }
        for d in subdirs {
            walk(&d, kind, out)?;
        }
        Ok(())
    }
    walk(srcp, kind, &mut out)?;
    out.sort();
    Ok(out)
}

// ------------------------------------------------------------------ plan

/// Python `_db_stamp`: veritabanının (imza, mtime)'ı `-wal` dahil (WAL kipinde yeni yazımlar ana dosyaya değil `-wal`a gider). Ana dosyası
/// yanında duran `-wal`/`-journal` için `None` (ayrı yedeklenmez, içeriği ana dosyanın kopyasındadır).
fn db_stamp(path: &str, mt: f64) -> std::io::Result<Option<(String, f64)>> {
    for suf in ["-wal", "-journal"] {
        let base = path.len().checked_sub(suf.len()).and_then(|i| {
            let tail = path.get(i..)?;
            tail.eq_ignore_ascii_case(suf).then(|| &path[..i])
        });
        if base.is_some_and(|b| Path::new(b).exists()) {
            return Ok(None);
        }
    }
    let wal = std::fs::metadata(format!("{path}-wal"))
        .ok()
        .filter(|w| w.size() > 0)
        .map_or(mt, |w| mt.max(mtime_f(&w)));
    Ok(Some((crate::chat_dump::db_sig(path)?, wal)))
}

fn mtime_f(m: &std::fs::Metadata) -> f64 {
    m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9
}

fn is_db_name(path: &str) -> bool {
    DB_NAME.is_match(path.strip_suffix('\n').unwrap_or(path))
}

/// Python plan girdisi (`changed[i]`).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub src: String,
    pub sig: String,
    pub dest: String,
    pub mt: f64,
    pub size: u64,
    pub kind: String,
    pub group: String,
    pub day: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub repo: String,
    pub seen: usize,
    pub changed: Vec<Entry>,
    /// `dest:<yol>` -> `str(int(mt))` (imzası değişmemiş girdiler).
    pub marks: BTreeMap<String, String>,
}

/// Python `_day_of`: yerel saat `YYYY-MM-DD`; aralık dışı/bozuk mtime bugüne düşer.
pub fn day_of(mt: f64) -> String {
    day_of_opt(mt).unwrap_or_else(|| {
        local_ymd(unsafe { libc::time(std::ptr::null_mut()) } as i64).unwrap_or_default()
    })
}

fn day_of_opt(mt: f64) -> Option<String> {
    if !mt.is_finite() {
        return None;
    }
    // Python `datetime.fromtimestamp`: mikrosaniyeye yarım-çifte yuvarlar
    let mut t = mt.floor();
    let frac = mt - t;
    let us = (frac * 1e6).round_ties_even();
    if us >= 1e6 {
        t += 1.0;
    }
    if !(-62135596800.0..=253402300799.0).contains(&t) {
        return None;
    }
    local_ymd(t as i64)
}

fn local_ymd(t: i64) -> Option<String> {
    // SAFETY: localtime_r yalnız yerel yığın yapısına yazar.
    unsafe {
        let tt = t as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&tt, &mut tm).is_null() {
            return None;
        }
        let y = tm.tm_year as i64 + 1900;
        if !(1..=9999).contains(&y) {
            return None;
        }
        Some(format!("{:04}-{:02}-{:02}", y, tm.tm_mon + 1, tm.tm_mday))
    }
}

/// Python `int(str)` (yeterince: boşluk kırpma, işaret, alt çizgi); `None` = ValueError. ASCII dışı rakam `Unsupported`.
pub(crate) fn py_int(s: &str) -> R<Option<i128>> {
    let t = s.trim();
    if !t.is_ascii() && t.chars().any(|c| c.is_numeric()) {
        return Err(Unsupported);
    }
    let (neg, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if body.is_empty()
        || body.starts_with('_')
        || body.ends_with('_')
        || body.contains("__")
        || !body.chars().all(|c| c.is_ascii_digit() || c == '_')
    {
        return Ok(None);
    }
    let digits: String = body.chars().filter(|c| *c != '_').collect();
    let v = digits.parse::<i128>().unwrap_or(i128::MAX);
    Ok(Some(if neg { -v } else { v }))
}

/// Python `_dest_marks`.
pub fn dest_marks(ents: &[&Entry]) -> BTreeMap<String, String> {
    ents.iter()
        .map(|e| (format!("{DEST_PFX}{}", e.dest), (e.mt as i64).to_string()))
        .collect()
}

/// Python `manifest` (`str -> str`) belge değerinden; tam sayı değerleri metne çevrilir, başkası `Unsupported`.
pub fn manifest_from_json(j: &Json) -> R<HashMap<String, String>> {
    let mut m = HashMap::new();
    match j {
        Json::Null => {}
        Json::Object(o) => {
            for (k, v) in o {
                match v {
                    Json::Str(s) => {
                        m.insert(k.clone(), s.clone());
                    }
                    Json::Int(i) => {
                        m.insert(k.clone(), i.to_string());
                    }
                    _ => return Err(Unsupported),
                }
            }
        }
        _ => return Err(Unsupported),
    }
    Ok(m)
}

/// Python `plan_chat_backup`: yeni/değişen dosyalar (boyut+mtime imzası; veritabanında `-wal` dahil, [`db_stamp`]). Dosya OKUNMAZ/YAZILMAZ.
pub fn plan_chat_backup(cfg: &Cfg, manifest: &HashMap<String, String>, env: &Env) -> R<Plan> {
    plan_with_sources(cfg, manifest, env, &local_sources(env))
}

pub fn plan_with_sources(
    cfg: &Cfg,
    manifest: &HashMap<String, String>,
    env: &Env,
    sources: &[Source],
) -> R<Plan> {
    let mut best: BTreeMap<String, Entry> = BTreeMap::new();
    let mut seen = 0usize;
    for sd in sources {
        if std::fs::metadata(&sd.src).is_err() {
            continue;
        }
        let is_dir = std::fs::metadata(&sd.src)
            .map(|m| m.is_dir())
            .unwrap_or(false);
        for f in walk_files(&sd.src, &sd.kind)? {
            let Ok(st) = std::fs::metadata(&f) else {
                continue;
            };
            let mt = mtime_f(&st);
            let stamp = if is_db_name(&f) {
                let Ok(x) = db_stamp(&f, mt) else { continue };
                x
            } else {
                Some((format!("{}:{}", st.size(), mt as i64), mt))
            };
            seen += 1;
            let Some((sig, mt)) = stamp else { continue };
            let rel = if is_dir {
                f.strip_prefix(sd.src.trim_end_matches('/'))
                    .unwrap_or(&f)
                    .trim_start_matches('/')
                    .to_string()
            } else {
                Path::new(&f)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string()
            };
            let dest = safe_rel(&pj(&sd.prefix, &rel));
            let size = st.size();
            if let Some(cur) = best.get(&dest) {
                // Python demet karşılaştırması `(mt, size) >= (mt', size')`
                if cur.mt > mt || (cur.mt == mt && cur.size >= size) {
                    continue;
                }
            }
            best.insert(
                dest.clone(),
                Entry {
                    src: f.clone(),
                    sig,
                    dest,
                    mt,
                    size,
                    kind: sd.kind.clone(),
                    group: group_of(&sd.prefix),
                    day: day_of(mt),
                },
            );
        }
    }
    let mirror = pj(&env.claudeops_dir, "backups/chat-mirror/");
    let mut changed = Vec::new();
    let mut unchanged: Vec<&Entry> = Vec::new();
    for e in best.values() {
        if manifest.get(&e.src) == Some(&e.sig) {
            unchanged.push(e);
            continue;
        }
        let mark = manifest
            .get(&format!("{DEST_PFX}{}", e.dest))
            .map(String::as_str)
            .unwrap_or("0");
        // Daha önce yedeklenen CANLI dosyanın mtime'ı geri gitmiş olabilir (`cp -p`, `rsync -t`, saat kayması): imza farkı yeter.
        // Hiç yedeklenmemiş kaynak ve ayna, repodaki yeni sürümü ezmesin.
        let live_known = manifest.contains_key(&e.src) && !e.src.starts_with(&mirror);
        let regress = !live_known
            && match py_int(mark)? {
                Some(v) => (e.mt as i64 as i128) < v,
                None => false,
            };
        if !regress {
            changed.push(e.clone());
        }
    }
    Ok(Plan {
        repo: cfg.group_repo("claude", &env.home)?,
        seen,
        changed,
        marks: dest_marks(&unchanged),
    })
}

// ------------------------------------------------------------------ bayt hazırlığı (`_is_db` + `_write_changed` içindeki saf kısım)

static DB_NAME: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)\.(?:db|sqlite3?)(?:-wal|-journal)?$").expect("db kalibi")
});

/// Python `_is_db`.
pub fn is_db(path: &str, head: &[u8]) -> bool {
    head.starts_with(b"SQLite format 3\0") || is_db_name(path)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Prepared {
    /// İkili veritabanı / büyük ikili ham dosya: repoya girmez, `raw_remote`a gider.
    Db,
    /// Yazılacak `(repo içi yol, bayt)` listesi ve maskelenen yer sayısı.
    Blobs {
        blobs: Vec<(String, Vec<u8>)>,
        redacted: usize,
    },
}

fn parts(dest: &str, data: &[u8], chunk: usize) -> Vec<(String, Vec<u8>)> {
    data.chunks(chunk)
        .enumerate()
        .map(|(i, c)| (format!("{dest}.part{i:03}"), c.to_vec()))
        .collect()
}

/// Python `_write_changed` içinde dosya yazımından ÖNCEki bayt kararları: veritabanı mı, ham/metin, sır maskesi, `CHUNK_MB` parçalama.
/// `ent.kind` `mem` ise NUL varlığına göre `bin`/`text`, `raw` ise (büyük ikili değilse) `bin`, `.zst` kaynağı `bin`.
pub fn prepare(ent: &Entry, raw: &[u8], cfg: &Cfg) -> R<Prepared> {
    let chunk = (CHUNK_MB * 1024 * 1024) as usize;
    let limit = cfg.limit_bytes()?;
    let head = &raw[..raw.len().min(16)];
    if is_db(&ent.src, head) {
        return Ok(Prepared::Db);
    }
    let nul = raw[..raw.len().min(8192)].contains(&0);
    let mut kind = ent.kind.as_str();
    if kind == "mem" {
        kind = if nul { "bin" } else { "text" };
    }
    if kind == "raw" {
        if raw.len() > chunk && nul {
            return Ok(Prepared::Db);
        }
        kind = "bin";
    } else if ent.src.ends_with(".zst") {
        kind = "bin";
    }
    if kind == "bin" {
        let blobs = if raw.len() <= chunk {
            vec![(ent.dest.clone(), raw.to_vec())]
        } else {
            parts(&ent.dest, raw, chunk)
        };
        return Ok(Prepared::Blobs { blobs, redacted: 0 });
    }
    let (text, n) = redact(&String::from_utf8_lossy(raw))?;
    let blob = text.into_bytes();
    let blobs = if blob.len() > limit {
        parts(&ent.dest, &blob, chunk)
    } else {
        vec![(ent.dest.clone(), blob)]
    };
    Ok(Prepared::Blobs { blobs, redacted: n })
}

// ------------------------------------------------------------------ sha1 (yalnız `_instance_sources` etiketi için)

fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (i, c) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_known() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn group_and_safe_rel() {
        assert_eq!(group_of("local/claude-projects"), "claude");
        assert_eq!(group_of("local/copilot-sessions"), "claude");
        assert_eq!(group_of("memory/h/copilot/data"), "claude");
        assert_eq!(group_of("memory/h/gemini/x"), "gemini");
        assert_eq!(safe_rel("a/.git/b/.GitModules"), "a/_.git/b/_.GitModules");
    }
}
