//! `GET /api/steward/digests` ve `/digest/file` (web_steward.py `http_digests` / `http_digest_file`): `daily/<tarih>.md` ve
//! `workspace/tours/tour-<ts>.md` dosyaları. Metin Python `review.redact_secrets` ile aynı maskelenir; maskeleme motorlarının
//! ayrışabileceği karakter içeren dosya Python'a.
use crate::store;
use cops_state::{pycompat, Json, StateDocs};
use regex::Regex;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// `DIGEST_LIST_MAX` / `DIGEST_FILE_MAX`.
pub const LIST_MAX: usize = 60;
pub const FILE_MAX: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Daily,
    Tours,
}

impl Kind {
    fn parse(s: &str) -> Option<Kind> {
        match s {
            "daily" => Some(Kind::Daily),
            "tours" => Some(Kind::Tours),
            _ => None,
        }
    }
    fn dir(self, root: &Path) -> PathBuf {
        match self {
            Kind::Daily => root.join("daily"),
            Kind::Tours => root.join("workspace").join("tours"),
        }
    }
    /// `_DIGEST_NAME_RES[kind].match(name).group(1)`: `\d` Unicode ondalık, `$` sondaki tek `\n`den önce de eşleşir.
    fn group(self, name: &str) -> Option<&str> {
        let stem = name
            .strip_suffix('\n')
            .unwrap_or(name)
            .strip_suffix(".md")?;
        let digits = |s: &str| s.chars().all(pycompat::is_re_digit);
        match self {
            Kind::Daily => {
                let c: Vec<char> = stem.chars().collect();
                (c.len() == 10
                    && c.iter().enumerate().all(|(i, c)| match i {
                        4 | 7 => *c == '-',
                        _ => pycompat::is_re_digit(*c),
                    }))
                .then_some(stem)
            }
            Kind::Tours => {
                let n = stem.strip_prefix("tour-")?;
                ((1..=12).contains(&n.chars().count()) && digits(n)).then_some(n)
            }
        }
    }
}

/// Kimlik reviewer mı (`sid != "default" and steward_config(sid).role == "reviewer"`).
pub(crate) fn is_reviewer(docs: &StateDocs, sid: &str) -> Option<bool> {
    if sid == "default" {
        return Some(false);
    }
    let cfg = store::settings(docs)?.steward_config(sid).ok()?;
    Some(cfg.str_of("role") == "reviewer")
}

fn rows(kind: Kind, dir: &Path) -> Vec<Json> {
    // `os.listdir` hatası (yarıda da olsa) boş liste
    let names: Vec<_> = std::fs::read_dir(dir)
        .and_then(|rd| rd.map(|e| e.map(|e| e.file_name())).collect())
        .unwrap_or_default();
    let mut out: Vec<(String, Json)> = Vec::new();
    for name in names {
        // UTF-8 olmayan ad desene uymaz
        let Some(name) = name.to_str() else { continue };
        let Some(group) = kind.group(name) else {
            continue;
        };
        let path = dir.join(name);
        let Ok(link) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !link.is_file() {
            continue;
        }
        use std::os::unix::fs::MetadataExt;
        let mtime = link.mtime() as f64 + link.mtime_nsec() as f64 * 1e-9;
        let mut fields = vec![
            ("file", Json::from(name)),
            ("size", Json::Int(link.len() as i64)),
            ("mtime", Json::Float(mtime)),
        ];
        let key = match kind {
            Kind::Daily => {
                fields.push(("date", Json::from(group)));
                group.to_string()
            }
            Kind::Tours => {
                let ts = pycompat::parse_int(group).map_or(0, |n| n.saturating_i64());
                fields.push(("ts", Json::Int(ts)));
                format!("{ts:020}")
            }
        };
        let row = fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        out.push((key, Json::Object(row)));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0)); // kararlı: `sort(reverse=True)` eşitlerin sırasını korur
    out.into_iter().take(LIST_MAX).map(|x| x.1).collect()
}

pub fn list(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let root = store::root(docs, &sid);
    let hidden = is_reviewer(docs, &sid)?;
    let of = |k: Kind| {
        Json::Array(if hidden {
            Vec::new()
        } else {
            rows(k, &k.dir(&root))
        })
    };
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("daily", of(Kind::Daily)),
        ("tours", of(Kind::Tours)),
    ]))
}

/// Python `re` ile Rust `regex`in `\w`/`\b` kararı ayrışabilen karakterler: (1) birleşik işaret, bağlayıcı noktalama,
/// ZWJ/ZWNJ, `No`, alfabetik semboller; (2) aşağıdaki bloklar DIŞINDAKİ her şey (Python 3.10 Unicode 13 tablosunda atanmamış
/// kod noktaları Rust tablosunda harf olabilir). Böyle bir karakter sırrın yanındaysa maskeleme farklı olabilir.
static AMBIGUOUS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"[[\p{M}\p{Pc}\p{Join_Control}\p{No}[\p{Alphabetic}&&\p{So}]]--[_]]",
        r"|[^\x00-\x{24F}\x{370}-\x{3FF}\x{400}-\x{4FF}\x{600}-\x{6FF}\x{2000}-\x{206F}\x{20A0}-\x{20BF}",
        r"\x{2100}-\x{214F}\x{2190}-\x{23FF}\x{2500}-\x{27BF}\x{FEFF}\x{FFFD}\x{1F300}-\x{1F64F}]"
    ))
    .expect("sabit kalıp")
});

/// `cops-credmask` (Rust) tırnak sınıfı ters bölüyü de kabul eder, Python `_mask_credentials` etmez (`docs/rs-ep-steward.md`
/// "Bulgular"): parola anahtar sözcüğünün ardından aynı satırda ters bölü varsa sonuç ayrışabilir.
static CRED_BACKSLASH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:[Pp]ass|PASS|[Pp]wd|PWD|[Pp]arola|PAROLA|[Şş]ifre|ŞİFRE|[Ss]ifre|SIFRE)[^\n]{0,200}\\",
    )
    .expect("sabit kalıp")
});

pub fn redaction_matches_python(text: &str) -> bool {
    !AMBIGUOUS.is_match(text) && !CRED_BACKSLASH.is_match(text)
}

pub fn file(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let kind = Kind::parse(&store::stripped(raw_query, "kind"));
    let name = store::stripped(raw_query, "name");
    let Some(kind) = kind.filter(|k| k.group(&name).is_some()) else {
        return Some(store::error("bad digest name"));
    };
    if is_reviewer(docs, &sid)? {
        return Some(store::error("not found"));
    }
    let path = kind.dir(&store::root(docs, &sid)).join(&name);
    // `islink or not isfile` (ad `/` içeremez: realpath denetimi hep sağlanır)
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return Some(store::error("not found"));
    }
    let mut raw = Vec::new();
    let read =
        std::fs::File::open(&path).and_then(|f| f.take(FILE_MAX as u64 + 1).read_to_end(&mut raw));
    if read.is_err() {
        return Some(store::error("not found"));
    }
    let truncated = raw.len() > FILE_MAX;
    raw.truncate(FILE_MAX);
    let text = String::from_utf8_lossy(&raw);
    if !redaction_matches_python(&text) {
        return None;
    }
    Some(store::object([
        ("ok", Json::Bool(true)),
        (
            "text",
            Json::from(cops_review_core::redact::redact_secrets(&text, &[]).as_str()),
        ),
        ("truncated", Json::Bool(truncated)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_like_python_regex() {
        for (k, n, want) in [
            (Kind::Daily, "2026-12-05.md", Some("2026-12-05")),
            (Kind::Daily, "2026-12-05.md\n", Some("2026-12-05")),
            (Kind::Daily, "2026-12-05.md\n\n", None),
            (Kind::Daily, "2026-1-05.md", None),
            (Kind::Daily, "../2026-12-05.md", None),
            (Kind::Daily, "tour-1.md", None),
            (Kind::Tours, "tour-123456789012.md", Some("123456789012")),
            (Kind::Tours, "tour-1234567890123.md", None),
            (Kind::Tours, "tour-.md", None),
            (Kind::Tours, "tour-1.mdx", None),
        ] {
            assert_eq!(k.group(n), want, "{n:?}");
        }
    }

    #[test]
    fn ambiguous_characters() {
        for ok in [
            "plain",
            "ğüşİı ÇÖ — “x” 😀 _a ² is not here"
                .replace('²', "2")
                .as_str(),
        ] {
            assert!(redaction_matches_python(ok), "{ok}");
        }
        for bad in [
            "a\u{301}",
            "x‿y",
            "a\u{200d}b",
            "²",
            "Ⓐ",
            "❤\u{fe0f}",
            "\u{870}",
            "漢",
            "parola\\: x",
        ] {
            assert!(!redaction_matches_python(bad), "{bad}");
        }
    }
}
