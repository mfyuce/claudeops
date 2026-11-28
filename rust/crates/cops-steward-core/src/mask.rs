//! Soru/cevap kaydında parola benzeri değerlerin maskelenmesi (Danış 4, sahip 28 Kas 2026).
//! Python eşi geriye bakış kullanır; burada anahtar sözcükten önceki karakter kalıbın dışında denetlenir.
//! Bütün yinelemeler sınırlı, geri başvuru yok: süre metin uzunluğuyla doğrusal.

use crate::consts_gen::{CRED_MASK, P_CRED_SAME_MARK, P_CRED_SYMBOLS};
use regex::Regex;
use std::sync::LazyLock;

/// "X / X" aramasında işaretten geriye bakılan karakter sayısı.
const SAME_WINDOW: usize = 200;

/// Python `_CRED_KEY_RE` (geriye bakışsız hali).
static KEY: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:[Pp]ass(?:word|wd)|PASS(?:WORD|WD)|[Pp]wd|PWD|[Pp]arola|PAROLA|[Şş]ifre|ŞİFRE|[Ss]ifre|SIFRE)",
        r#"[A-Za-zçğıöşüÇĞİÖŞÜ]{0,6}[\\"'`]{0,2}[ \t]{0,8}[:=][ \t]{0,8}[\\"'`]{0,2}"#
    ))
    .ok()
});

/// Python `_CRED_PWD_RE` (geriye bakışsız hali).
static PWD: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"(?:pwd|PWD|Pwd)[ \t]{1,8}[^ \t\r\n]{1,64}[ \t]{1,8}[\\"'`]{0,2}"#).ok());

fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t')
}

/// py: _secret_like
pub fn secret_like(value: &str) -> bool {
    let n = value.chars().count();
    let Some(first) = value.chars().next() else {
        return false;
    };
    if !(6..=128).contains(&n) || "$/~<>[{(*-.|".contains(first) || value.contains('(') {
        return false;
    }
    if value.chars().any(|c| c.is_ascii_digit() || P_CRED_SYMBOLS.contains(c)) {
        return true;
    }
    value.chars().skip(1).any(char::is_uppercase) && value.chars().any(|c| c.is_lowercase())
}

/// `from`dan başlayan değer parçasının (boşluk ve tırnak dışı, en çok 129 karakter) maskelenecek aralığı.
fn value_span(text: &str, from: usize) -> Option<(usize, usize)> {
    let rest = text.get(from..)?;
    let end = rest
        .char_indices()
        .enumerate()
        .find(|(n, (_, c))| *n >= 129 || matches!(c, ' ' | '\t' | '\r' | '\n' | '"' | '\'' | '`'))
        .map_or(rest.len(), |(_, (i, _))| i);
    let value = rest.get(..end)?.trim_end_matches(['.', ',', ';', ':', ')']);
    secret_like(value).then(|| (from, from + value.len()))
}

/// Anahtar sözcüğün önünde ASCII harf yoksa değeri toplar; reddedilen eşleşmeden sonra bir karakter ileriden sürer.
fn keyed_spans(text: &str, re: &Regex, spans: &mut Vec<(usize, usize)>) {
    let mut pos = 0;
    while let Some(m) = re.find_at(text, pos) {
        let before = text.get(..m.start()).and_then(|h| h.chars().next_back());
        if before.is_some_and(|c| c.is_ascii_alphabetic()) {
            pos = m.start() + text.get(m.start()..).and_then(|r| r.chars().next()).map_or(1, char::len_utf8);
            continue;
        }
        spans.extend(value_span(text, m.end()));
        pos = m.end();
    }
}

/// "X / X (kullanıcı adı ve parola aynı)": iki `X` de maskelenir.
fn same_spans(text: &str, spans: &mut Vec<(usize, usize)>) {
    for (at, _) in text.match_indices(P_CRED_SAME_MARK) {
        let Some(all) = text.get(..at) else { continue };
        let base = all.char_indices().rev().nth(SAME_WINDOW - 1).map_or(0, |(i, _)| i);
        let Some(head) = all.get(base..).map(|h| h.trim_end_matches(is_blank)) else {
            continue;
        };
        let Some((left, right)) = head.rsplit_once('/') else {
            continue;
        };
        let right = right.trim_start_matches(is_blank);
        let left = left.trim_end_matches(is_blank);
        let n = right.chars().count();
        if n == 0 || n > 64 || right.contains([' ', '\t', '\r', '\n']) || !left.ends_with(right) {
            continue;
        }
        spans.push((base + left.len() - right.len(), base + left.len()));
        spans.push((base + head.len() - right.len(), base + head.len()));
    }
}

/// `text` içindeki parola benzeri değerleri [`CRED_MASK`] yapar. SAF, yinelenebilir.
///
/// py: _mask_credentials
pub fn mask_credentials(text: &str) -> String {
    let mut spans = Vec::new();
    for re in [&KEY, &PWD] {
        if let Some(re) = LazyLock::force(re) {
            keyed_spans(text, re, &mut spans);
        }
    }
    same_spans(text, &mut spans);
    spans.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (start, end) in spans {
        let Some(keep) = text.get(last..start) else {
            continue;
        };
        out.push_str(keep);
        out.push_str(CRED_MASK);
        last = end;
    }
    out.push_str(text.get(last..).unwrap_or(""));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kalıp derlenmezse süzgeç sessizce kapanmasın.
    #[test]
    fn patterns_compile_and_mask() {
        assert!(KEY.is_some() && PWD.is_some());
        let m = CRED_MASK;
        assert_eq!(mask_credentials("x password: Zz9!uydurma1, y"), format!("x password: {m}, y"));
        assert_eq!(mask_credentials("pwd deneme Uyd0rmaPw"), format!("pwd deneme {m}"));
        assert_eq!(mask_credentials("compwd: Zz9!uydurma1"), "compwd: Zz9!uydurma1");
        assert_eq!(mask_credentials("pwd -P >| /tmp/x1"), "pwd -P >| /tmp/x1");
    }

    #[test]
    fn long_unbroken_token_is_linear() {
        let text = format!(
            "{} (kullanıcı adı ve parola aynı){}{}",
            "a1B2".repeat(150_000),
            " password:".repeat(20_000),
            " pwd ".repeat(20_000)
        );
        let start = std::time::Instant::now();
        let _ = mask_credentials(&text);
        assert!(start.elapsed().as_secs() < 20);
    }

    /// Üç kayıt noktası (soru + detay, sonradan detay, cevap) ve seçenekler maskeli yazar.
    ///
    /// py: test_steward_cred_mask.MaskRecords.test_question_and_answer_are_masked_on_record
    #[test]
    fn store_never_keeps_raw_password() {
        use crate::store::{add_question_ex, answer_question, set_question_detail, Ask, Minted, Reply};
        let mut mint = || Minted { id: "q1".to_string(), key: "k".to_string() };
        let options = serde_json::json!(["password: Zz9!uydurma0", "yok"]);
        let mut qs = Vec::new();
        let ask = Ask {
            project: "alpha",
            text: "Sunucu parola: Zz9!uydurma1 doğru mu?",
            source: "s",
            options: &options,
            routine: false,
            detail: "",
        };
        assert!(add_question_ex(&mut qs, ask, 1.0, &mut mint).is_ok());
        assert!(set_question_detail(&mut qs, "q1", "pwd u Abc12345"));
        let reply =
            Reply { question_id: "q1", answer: "evet, password: Yy8!uydurma2", by: "owner_panel", ..Reply::default() };
        assert!(answer_question(&mut qs, reply, 2.0, &mut mint).is_ok());
        let raw = format!("{qs:?}");
        assert!(!raw.contains("uydurma") && !raw.contains("Abc12345"), "{raw}");
        assert_eq!(raw.matches(CRED_MASK).count(), 4);
    }
}
