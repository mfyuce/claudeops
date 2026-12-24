//! Projenin TOBEDECIDED.md'sindeki açık sahip soruları (C8a): `py/claudeops/tbd_questions.py`nin birebir karşılığı.
//!
//! Yalnız üç açık kalıp tanınır: `- Q37. ...` (liste maddesi), `22. **...**` (numaralı, kalın yazılı madde) ve
//! `## #46 ...` bölümü. Kapalı ya da belirsiz görünen madde alınmaz. Soru `source="tbd-file:<ref>"` ile proje+madde
//! başına BİR KEZ açılır; motor açık dosya sorusunu "bekleyen soru" saymaz (`engine_view`).
//!
//! SAF: dosya metni `read` geri çağrısıyla, saat `now` ile, yeni soru kimliği `mint` ile gelir. `sync`in kilidi, soru
//! deposunun okunması ve yazılması çağırandadır: `sync_docs` kilitten önce (ilk okuma), `sync_apply` kilit altında
//! (ikinci okuma) çağrılır; `sync_docs` boş dönerse kilit alınmaz, `Synced::changed` ise "kaydet" demektir.

use crate::cards::BadValue;
use crate::consts_gen::{P_MAX_DETAIL_CHARS, P_MAX_QUESTION_CHARS, TBD_FILE_SOURCE};
use crate::mask::mask_credentials;
use crate::pyc;
use crate::pylib::INT_MAX_STR_DIGITS;
use crate::store::Minted;
use crate::types::Question;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// Dosya sorusunun `source` öneki.
///
/// py: tbd_questions.SOURCE_PREFIX
pub const SOURCE_PREFIX: &str = TBD_FILE_SOURCE;

/// Proje başına aynı anda en çok bu kadar dosya sorusu (en yeni maddeler); kalanı cevaplandıkça gelir.
///
/// py: tbd_questions.PER_PROJECT_OPEN
pub const PER_PROJECT_OPEN: usize = 5;

/// Dosyada kapanan maddenin açık sorusuna yazılan cevap.
///
/// py: tbd_questions.CLOSED_ANSWER
pub const CLOSED_ANSWER: &str = "(TOBEDECIDED.md'de kapandı)";

/// Madde başlangıç desenleri ve ref biçimleri, sırayla (Python'daki desenlerin metni; eşleşme `start_ref`te elle).
///
/// py: tbd_questions._STARTS
pub const STARTS: [(&str, &str); 3] =
    [(r"^- (Q\d+)[.)] ", "{}"), (r"^(\d+)\. (?=.*\*\*)", "madde {}"), (r"^## #(\d+) ", "TBD#{}")];

/// Kapalı madde işaretleri.
///
/// py: tbd_questions._CLOSED_RE
pub const CLOSED_RE: &str = "~~|✅|[Ss]oru yok|SORU YOK|CEVAPLAN|[Cc]evaplandı|\\bCevap(?: \\(|:)|KAPANDI|Kapandı|\
                             \\bKARAR\\b(?!\\s+(?:BEKL|GEREK(?!Ç)))|DECIDED|\\b[Aa]nswered\\b|ANSWERED|CLOSED|Sahip cevabı|ONAYLI|[Oo]naylı|\
                             ONAYLANDI|[Oo]naylandı|YAZIM BEKL|[Aa]pproved";

/// Öneri yazılmış madde (yazılmamışı belirsiz sayılır).
///
/// py: tbd_questions._ASKS_RE
pub const ASKS_RE: &str = "Öneri|Recommend";

static CLOSED: LazyLock<Option<fancy_regex::Regex>> = LazyLock::new(|| pyc::py_regex(CLOSED_RE));

fn closed(s: &str) -> bool {
    pyc::is_match(&CLOSED, s)
}

/// `_ASKS_RE.search(s)`: iki düz metinden biri geçiyor mu.
fn asks(s: &str) -> bool {
    s.contains("Öneri") || s.contains("Recommend")
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Dosyadaki açık sahip sorusu.
///
/// py: tbd_questions.Item
pub struct Item {
    /// `Q37`, `madde 22` ya da `TBD#46`
    pub r#ref: String,
    /// `[TOBEDECIDED <ref>] <tek satır gövde>`
    pub text: String,
    /// kırpılmış blok gövdesi (satırlarıyla)
    pub detail: String,
    /// Python `int(ref'in rakamları)`: ASCII onluk yazımı, baştaki sıfırsız (Unicode rakamlar çevrilir; sınırsız).
    pub number: String,
}

/// `\d+`: baştaki Unicode onluk rakam dizisi ve kalan.
fn digits(s: &str) -> Option<(&str, &str)> {
    let end = s.char_indices().find(|&(_, c)| !pyc::is_decimal(c)).map_or(s.len(), |(i, _)| i);
    (end > 0).then(|| s.split_at(end))
}

/// Satırın madde başlangıcı mı (`_STARTS` sırasıyla ilk eşleşen); öyleyse ref.
fn start_ref(line: &str) -> Option<String> {
    if let Some((num, rest)) = line.strip_prefix("- Q").and_then(digits) {
        if rest.starts_with(". ") || rest.starts_with(") ") {
            return Some(format!("Q{num}"));
        }
    }
    if let Some((num, rest)) = digits(line) {
        // `(?=.*\*\*)`: `.` yalnız `\n` dışı; satırlar `\n` ile bölündüğünden satırın kalanında `**`
        if rest.strip_prefix(". ").is_some_and(|r| r.contains("**")) {
            return Some(format!("madde {num}"));
        }
    }
    let (num, rest) = line.strip_prefix("## #").and_then(digits)?;
    rest.starts_with(' ').then(|| format!("TBD#{num}"))
}

/// Blok `i`. satırdan sonra sürüyor mu: `##` bölümü sonraki `## `ye dek, liste maddesi girintili satırlarla.
fn continues(section: bool, line: &str) -> bool {
    if section {
        !line.starts_with("## ")
    } else {
        line.starts_with([' ', '\t'])
    }
}

/// `(ref, ilk satır, son satır+1)` üçlüleri. Liste maddesi girintili (boşluk/sekme) devam satırlarını, `##` bölümü
/// sonraki `## `ye kadarını kapsar.
///
/// py: tbd_questions._blocks
pub fn blocks(lines: &[&str]) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(r) = start_ref(line) else { continue };
        let section = line.starts_with("## ");
        let mut j = i + 1;
        while lines.get(j).is_some_and(|l| continues(section, l)) {
            j += 1;
        }
        out.push((r, i, j));
    }
    out
}

/// Maddenin başka satırda anılışını arayan Python deseni ve `re.I` bayrağı.
///
/// py: tbd_questions._mentions
pub fn mentions(r: &str) -> (String, bool) {
    let num: String = r.chars().filter(|&c| pyc::is_decimal(c)).collect();
    if r.starts_with('Q') {
        (format!(r"\bQ{num}\b"), false)
    } else if r.starts_with("TBD#") {
        (format!(r"(?:TBD ?)?#{num}\b"), false)
    } else {
        (format!(r"\b(?:madde|item) {num}\b"), true)
    }
}

/// `int(rakamlar)`: Unicode onluk rakamlar ASCII'ye çevrilir, baştaki sıfırlar atılır. `INT_MAX_STR_DIGITS`ten uzun
/// yazım Python'da `ValueError`.
fn py_int(num: &str) -> Result<String, BadValue> {
    let n = pyc::len(num);
    if n > INT_MAX_STR_DIGITS {
        return Err(BadValue(format!(
            "Exceeds the limit ({INT_MAX_STR_DIGITS}) for integer string conversion: value has {n} digits"
        )));
    }
    let ascii: String = num.chars().map(|c| char::from(b'0' + pyc::decimal_value(c) as u8)).collect();
    let trimmed = ascii.trim_start_matches('0');
    Ok(if trimmed.is_empty() { "0".to_string() } else { trimmed.to_string() })
}

/// `Item::number` karşılaştırması (Python `int` sırası).
fn num_cmp(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// Dosyadaki açık sahip soruları, dosya sırasıyla. Aynı ref iki kez geçiyorsa belirsiz sayılır ve alınmaz; gövdesinde
/// kapanış işareti olan, öneri yazılmamış ya da başka bir satırda kapanış işaretiyle anılan madde de alınmaz.
/// `BadValue`: madde numarası Python'un tam sayı basamak sınırını aşıyor (`ValueError`).
///
/// py: tbd_questions.open_items
pub fn open_items(text: &str) -> Result<Vec<Item>, BadValue> {
    let lines: Vec<&str> = text.split('\n').collect();
    let blocks = blocks(&lines);
    let mut closed_lines: Option<Vec<bool>> = None;
    let mut out = Vec::new();
    for (r, i, j) in &blocks {
        let body = pyc::strip(lines.get(*i..*j).map(|b| b.join("\n")).unwrap_or_default().as_str()).to_string();
        if blocks.iter().filter(|b| &b.0 == r).count() > 1 || closed(&body) || !asks(&body) {
            continue;
        }
        // `rx.search(ln) and _CLOSED_RE.search(ln)`: yan etkisiz; kapanış işaretli satırlar bir kez bulunur
        let cl = closed_lines.get_or_insert_with(|| lines.iter().map(|l| closed(l)).collect());
        let (pattern, ci) = mentions(r);
        let rx = pyc::py_regex(&if ci { format!("(?i){pattern}") } else { pattern });
        let mentioned = |l: &str| if ci { pyc::is_match(&rx, &pyc::ci_input(l)) } else { pyc::is_match(&rx, l) };
        let outside = |k: usize| !(*i..*j).contains(&k);
        let elsewhere = (0..lines.len())
            .any(|k| outside(k) && cl.get(k).copied().unwrap_or(false) && lines.get(k).is_some_and(|l| mentioned(l)));
        if elsewhere {
            continue;
        }
        let flat = pyc::split_ws(body.trim_start_matches(['#', '-', ' '])).collect::<Vec<_>>().join(" ");
        let num: String = r.chars().filter(|&c| pyc::is_decimal(c)).collect();
        let number = py_int(&num)?;
        out.push(Item { r#ref: r.clone(), text: format!("[TOBEDECIDED {r}] {flat}"), detail: body, number });
    }
    Ok(out)
}

/// Soru bir dosya sorusu mu (`source` öneki).
///
/// py: tbd_questions.is_tbd_file
pub fn is_tbd_file(q: &Question) -> bool {
    q.source.starts_with(SOURCE_PREFIX)
}

/// Motorun gördüğü liste: AÇIK dosya soruları çıkarılır (projeyi bekletmez, birleşmez, bildirilmez); cevaplananlar
/// kalır (iletim).
///
/// py: tbd_questions.engine_view
pub fn engine_view(questions: &[Question]) -> Vec<&Question> {
    questions.iter().filter(|q| !(q.status == "open" && (is_tbd_file(q) || q.source.starts_with(crate::tbd_bridge::FMT_SOURCE)))).collect()
}

/// `sync_apply` sonucu: açılan soru sayısı (Python'un dönüşü) ve deponun kaydedilmesi gerekip gerekmediği.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Synced {
    pub added: usize,
    pub changed: bool,
}

/// `sync`in kilitten ÖNCEKİ adımı: projelerin dosya metinleri (ada göre sıralı). Projeler, dosya sorusu olanlar önce
/// gelecek sırayla okunur (`first` = ilk okuma); okunamayan (boş metin) proje alınmaz, aynı dosyayı paylaşan
/// projelerden (worktree) yalnız ilki alınır. Boşsa `sync` 0 döner, kilit alınmaz.
///
/// py: tbd_questions.sync
pub fn sync_docs(projects: &[String], read: &dyn Fn(&str) -> String, first: &[Question]) -> Vec<(String, String)> {
    split_docs(projects, read, first).0
}

/// (proje, dosya metni) çiftleri.
pub type Docs = Vec<(String, String)>;

/// [`sync_docs`] + içeriği alınanlardan biriyle aynı olan projeler (`close_shared` için).
pub fn split_docs(projects: &[String], read: &dyn Fn(&str) -> String, first: &[Question]) -> (Docs, Docs) {
    let mine_first: BTreeSet<&str> = first.iter().filter(|q| is_tbd_file(q)).map(|q| q.project.as_str()).collect();
    let mut order: Vec<&String> = projects.iter().collect();
    // `key=lambda n: (n not in mine_first, n)`: dosya sorusu olan projeler önce, sonra ada göre (kararlı)
    order.sort_by(|a, b| {
        let (fa, fb) = (mine_first.contains(a.as_str()), mine_first.contains(b.as_str()));
        fb.cmp(&fa).then_with(|| a.cmp(b))
    });
    let mut seen = BTreeSet::new();
    let mut docs: Docs = Vec::new();
    let mut shared: Docs = Vec::new();
    for name in order {
        let text = read(name);
        if seen.contains(&text) {
            shared.push((name.clone(), text));
        } else if !text.is_empty() {
            seen.insert(text.clone());
            match docs.iter_mut().find(|d| &d.0 == name) {
                Some(d) => d.1 = text,
                None => docs.push((name.clone(), text)),
            }
        }
    }
    docs.sort();
    (docs, shared)
}

/// İçeriği başka projeyle aynı olan dosyalar: yeni soru açılmaz, ama önceden açılmış sorunun maddesi dosyada artık açık
/// değilse kapanır (yoksa sahibin listesinde donardı). Dönen: depo değişti mi.
///
/// py: tbd_questions.sync
pub fn close_shared(shared: &[(String, String)], questions: &mut [Question], now: f64) -> Result<bool, BadValue> {
    let mut changed = false;
    for (name, text) in shared {
        let items = open_items(text)?;
        for q in questions.iter_mut().filter(|q| &q.project == name && is_tbd_file(q) && q.status == "open") {
            let r = q.source.strip_prefix(SOURCE_PREFIX).unwrap_or_default();
            if !items.iter().any(|it| it.r#ref == r) {
                close_by_engine(q, now);
                changed = true;
            }
        }
    }
    Ok(changed)
}

fn close_by_engine(q: &mut Question, now: f64) {
    q.status = "answered".into();
    q.answer = CLOSED_ANSWER.into();
    q.answered_by = "motor".into();
    q.answered_at = now;
    q.delivered_at = now; // iletilecek bir şey yok
}

/// `sync`in kilit altındaki adımı (`questions` = ikinci okuma, yerinde değişir): her belgede dosyada artık açık
/// olmayan maddenin açık sorusu motor cevabıyla kapanır; yeni açık maddeler (en büyük numara önce) proje başına
/// `PER_PROJECT_OPEN` açık soruya dek açılır. `BadValue` (Python `ValueError`) dönerse depo KAYDEDİLMEZ.
///
/// py: tbd_questions.sync
pub fn sync_apply(
    docs: &[(String, String)],
    questions: &mut Vec<Question>,
    now: f64,
    mint: &mut dyn FnMut() -> Minted,
) -> Result<Synced, BadValue> {
    let mut res = Synced { added: 0, changed: false };
    for (name, text) in docs {
        let items = open_items(text)?;
        let open_refs: BTreeSet<&str> = items.iter().map(|it| it.r#ref.as_str()).collect();
        let mine: Vec<usize> = questions
            .iter()
            .enumerate()
            .filter(|(_, q)| &q.project == name && is_tbd_file(q))
            .map(|(k, _)| k)
            .collect();
        let known: BTreeSet<String> = mine
            .iter()
            .filter_map(|&k| questions.get(k))
            .map(|q| q.source.strip_prefix(SOURCE_PREFIX).unwrap_or_default().to_string())
            .collect();
        let mut n_open = 0;
        for &k in &mine {
            let Some(q) = questions.get_mut(k) else { continue };
            if q.status != "open" {
                continue;
            }
            if open_refs.contains(q.source.strip_prefix(SOURCE_PREFIX).unwrap_or_default()) {
                n_open += 1;
                continue;
            }
            close_by_engine(q, now);
            res.changed = true;
        }
        let mut fresh: Vec<&Item> = items.iter().filter(|it| !known.contains(&it.r#ref)).collect();
        fresh.sort_by(|a, b| num_cmp(&b.number, &a.number)); // `key=-number`, kararlı
        for it in fresh.into_iter().take(PER_PROJECT_OPEN.saturating_sub(n_open)) {
            let Minted { id, key } = mint();
            questions.push(Question {
                id,
                project: name.clone(),
                source: format!("{SOURCE_PREFIX}{}", it.r#ref),
                created_at: now,
                notified_at: now,
                text: pyc::head(&mask_credentials(&it.text), P_MAX_QUESTION_CHARS as usize).to_string(),
                detail: pyc::head(&mask_credentials(&it.detail), P_MAX_DETAIL_CHARS as usize).to_string(),
                key,
                ..Question::default()
            });
            res.added += 1;
            res.changed = true;
        }
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_compile_and_starts_match_by_hand() {
        assert!(CLOSED.is_some());
        for r in ["Q1", "TBD#7", "madde 22"] {
            let (p, ci) = mentions(r);
            assert!(pyc::py_regex(&if ci { format!("(?i){p}") } else { p }).is_some(), "{r}");
        }
        assert_eq!(start_ref("- Q١٢) x").as_deref(), Some("Q١٢"));
        assert_eq!(start_ref("- Q12.x"), None);
        assert_eq!(start_ref("12. a ** b").as_deref(), Some("madde 12"));
        assert_eq!(start_ref("12. a * * b"), None);
        assert_eq!(start_ref("## #5 x").as_deref(), Some("TBD#5"));
        assert_eq!(start_ref("## #5"), None);
    }

    #[test]
    fn closed_words_and_numbers() {
        assert!(closed("Cevap: a") && closed("UNANSWERED") && !closed("KARARLI") && !closed("unanswered"));
        assert!(closed("KARAR: a") && closed("KARAR GEREKÇESİ") && !closed("KARAR BEKLİYOR"));
        assert_eq!(py_int("٠٠١٢").as_deref(), Ok("12"));
        assert_eq!(py_int("000").as_deref(), Ok("0"));
        assert!(py_int(&"1".repeat(INT_MAX_STR_DIGITS + 1)).is_err());
        assert_eq!(num_cmp("9", "10"), Ordering::Less);
    }
}
