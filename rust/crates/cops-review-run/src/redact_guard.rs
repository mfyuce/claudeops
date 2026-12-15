//! Maskeleme paritesi koruması: `cops-ep-steward::digests::redaction_matches_python` ile AYNI kalıplar (kopya; o crate
//! HTTP/tokio bağımlılıkları taşıdığı için buraya bağlanmaz). `false` dönen metinde Rust `redact_secrets` Python'dan
//! ayrışabilir: çağıran (D4 bağı) o koşuyu Python'a bırakır ya da yazmaz. Kalıpların gerekçesi kaynak crate'te.
use regex::Regex;
use std::sync::LazyLock;

static AMBIGUOUS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"[[\p{M}\p{Pc}\p{Join_Control}\p{No}[\p{Alphabetic}&&\p{So}]]--[_]]",
        r"|[^\x00-\x{24F}\x{370}-\x{3FF}\x{400}-\x{4FF}\x{600}-\x{6FF}\x{2000}-\x{206F}\x{20A0}-\x{20BF}",
        r"\x{2100}-\x{214F}\x{2190}-\x{23FF}\x{2500}-\x{27BF}\x{FEFF}\x{FFFD}\x{1F300}-\x{1F64F}]"
    ))
    .expect("sabit kalıp")
});

static CRED_BACKSLASH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:[Pp]ass|PASS|[Pp]wd|PWD|[Pp]arola|PAROLA|[Şş]ifre|ŞİFRE|[Ss]ifre|SIFRE)[^\n]{0,200}\\",
    )
    .expect("sabit kalıp")
});

pub fn redaction_matches_python(text: &str) -> bool {
    !AMBIGUOUS.is_match(text) && !CRED_BACKSLASH.is_match(text)
}
