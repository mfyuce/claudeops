//! İletilemeyen sahip cevabının ve direktifin TODO/TOBEDECIDED içeriğine eklenmesi (grup 1, SAF metin işlevleri).

use crate::consts_gen::{
    P_ANSWER_CLOSED_RE, P_ANSWER_NOTE_RE, P_ITEM_START_RE, P_TBD_HEAD_RE, P_TBD_ID_RE, TBD_UNLINKED_ANSWERS_HEADING,
};
use crate::pyc;
use std::sync::LazyLock;

type Fancy = LazyLock<Option<fancy_regex::Regex>>;
static TBD_ID_RE: Fancy = LazyLock::new(|| pyc::py_regex(P_TBD_ID_RE.as_str()));
static ITEM_START_RE: Fancy = LazyLock::new(|| pyc::py_regex(P_ITEM_START_RE.as_str()));
// satır içi desen: `^- \[ \] \([^)]*direktif [0-9a-f]+\) (.*)$`
static OPEN_DIRECTIVE_RE: Fancy = LazyLock::new(|| pyc::py_regex(r"^- \[ \] \([^)]*direktif [0-9a-f]+\) (.*)$"));

static ANSWER_NOTE_RE: Fancy = LazyLock::new(|| pyc::py_regex(&format!("^(?:{})", P_ANSWER_NOTE_RE.as_str())));
static ANSWER_CLOSED_RE: Fancy = LazyLock::new(|| pyc::py_regex(P_ANSWER_CLOSED_RE.as_str()));

/// Proje dosyasına yazılan tek satırlık cevap; kesildiyse tamamının nerede olduğu yazılır.
///
/// py: _file_answer
pub fn file_answer(answer: &str, limit: usize, qid: &str) -> String {
    let ans = pyc::collapse_ws(answer);
    if pyc::len(&ans) <= limit {
        return ans;
    }
    format!("{}… (tamamı: soru kaydı {qid})", pyc::head(&ans, limit))
}

fn collapsed_head(text: &str, n: usize) -> String {
    pyc::head(&pyc::collapse_ws(text), n).to_string()
}

/// Girinti (kod noktası): `len(ln) - len(ln.lstrip())`
fn indent_of(line: &str) -> usize {
    pyc::len(line) - pyc::len(pyc::lstrip(line))
}

/// `mm and len(mm.group(1)) <= ind`: aynı ya da daha az girintili madde/başlık başlangıcı.
fn starts_sibling(line: &str, indent: usize) -> bool {
    ITEM_START_RE
        .as_ref()
        .and_then(|r| r.captures(line).ok().flatten())
        .is_some_and(|c| c.get(1).map_or(0, |g| pyc::len(g.as_str())) <= indent)
}

static TBD_HEAD_RE: Fancy = LazyLock::new(|| pyc::py_regex(P_TBD_HEAD_RE.as_str()));

/// Başlık düzeyi (`#` sayısı); başlık değilse `None`.
fn head_level(line: &str) -> Option<usize> {
    TBD_HEAD_RE.as_ref().and_then(|r| r.captures(line).ok().flatten()).map(|c| c.get(1).map_or(0, |g| g.as_str().len()))
}

/// `h` başlığının bloğunun sonu (aynı ya da üst düzey sonraki başlık), sondaki boş satırların üstü.
///
/// py: _tbd_section_end
pub fn tbd_section_end(lines: &[String], h: usize) -> usize {
    let level = lines.get(h).and_then(|l| head_level(l)).unwrap_or(0);
    let mut j = h + 1;
    while lines.get(j).is_some_and(|l| head_level(l).is_none_or(|lv| lv > level)) {
        j += 1;
    }
    while j > h + 1 && lines.get(j - 1).is_some_and(|l| pyc::strip(l).is_empty()) {
        j -= 1;
    }
    j
}

/// Kayıtlı cevap satırı `tail` ile bitiyor mu; oturumun sona eklediği not ("(YAPILDI ...)", "✅") farklı cevap sayılmaz, cevabın
/// kendi parantezi ("evet (yalnız staging)") sayılır.
///
/// py: _line_has_answer
pub fn line_has_answer(line: &str, tail: &str) -> bool {
    let ends = line.char_indices().map(|(i, _)| i).chain([line.len()]);
    ends.filter_map(|i| line.get(i..)?.strip_prefix(tail)).any(|rest| pyc::is_match(&ANSWER_NOTE_RE, rest))
}

/// İletilemeyen sahip cevabını TOBEDECIDED.md içeriğine ekler. Yer sırası: soru kimliğinin geçtiği başlığın bölümü, sorudaki
/// `TBD#N`in başlığı (`## #N` / `### N)`), `TBD#N`in geçtiği maddenin bloğu, dosyada başlık varsa
/// `TBD_UNLINKED_ANSWERS_HEADING` bölümü, yoksa dosyanın sonu. Aynı cevap zaten yazılıysa ya da kimliğin geçtiği satır kapanış
/// diyorsa `None` (yalnız anma cevap değildir); cevap DEĞİŞTİYSE son cevap satırının altına "Sahip cevabı güncellendi" satırı.
///
/// py: tbd_insert_answer
pub fn tbd_insert_answer(text: &str, qid: &str, q_text: &str, answer: &str, date: &str) -> Option<String> {
    let ans = file_answer(answer, 1500, qid);
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let mark = format!("[{qid}]");
    if !qid.is_empty() && text.contains(&mark) {
        if let Some(last) = lines.iter().rposition(|l| l.contains(&mark) && l.contains("Sahip cevabı")) {
            let line = lines.get(last)?.clone();
            if line_has_answer(&line, &format!(": {ans}")) {
                return None;
            }
            let pad = line.strip_suffix(pyc::lstrip(&line)).unwrap_or("");
            lines.insert(last + 1, format!("{pad}- Sahip cevabı güncellendi ({date}, değnekçi) {mark}: {ans}"));
            return Some(lines.join("\n"));
        }
        if lines.iter().any(|l| l.contains(&mark) && pyc::is_match(&ANSWER_CLOSED_RE, l)) {
            return None;
        }
    }
    let full = format!("- Sahip cevabı ({date}, değnekçi) [{qid}] (soru: {}): {ans}", collapsed_head(q_text, 140));
    let under = |mut lines: Vec<String>, h: usize| {
        let j = tbd_section_end(&lines, h);
        lines.insert(j.min(lines.len()), full.clone());
        lines.join("\n")
    };
    let heads: Vec<usize> = (0..lines.len()).filter(|&i| head_level(&lines[i]).is_some()).collect();
    if !qid.is_empty() {
        if let Some(hit) = lines.iter().position(|ln| ln.contains(qid)) {
            if let Some(&h) = heads.iter().rev().find(|&&h| h <= hit) {
                return Some(under(lines, h));
            }
        }
    }
    let ids: Vec<String> = TBD_ID_RE
        .iter()
        .flat_map(|r| r.captures_iter(q_text))
        .map_while(Result::ok)
        .map(|m| m.get(1).map_or("", |g| g.as_str()).to_string())
        .collect();
    for n in &ids {
        let Some(head) = pyc::py_regex(&format!(r"^#{{1,6}}\s+(?:#\s*{n}|{n}\))(?!\d)")) else {
            continue;
        };
        if let Some(&h) = heads.iter().find(|&&i| head.is_match(&lines[i]).unwrap_or(false)) {
            return Some(under(lines, h));
        }
    }
    for n in &ids {
        let Some(pat) = pyc::py_regex(&format!(r"(?i)TBD\s*#?\s*{n}(?!\d)")) else {
            continue;
        };
        let found = lines.iter().position(|ln| pat.is_match(ln).unwrap_or(false));
        let Some(i) = found else {
            continue;
        };
        let ind = lines.get(i).map_or(0, |l| indent_of(l));
        let mut j = i + 1;
        while lines.get(j).is_some_and(|l| !starts_sibling(l, ind)) {
            j += 1;
        }
        while j > i + 1 && lines.get(j - 1).is_some_and(|l| pyc::strip(l).is_empty()) {
            j -= 1; // bloğun sonundaki boş satırların ÜSTÜNE
        }
        let pad = " ".repeat(ind + 2);
        lines.insert(j.min(lines.len()), format!("{pad}- Sahip cevabı ({date}, değnekçi) [{qid}]: {ans}"));
        return Some(lines.join("\n"));
    }
    let body = text.trim_end_matches('\n');
    if !heads.is_empty() {
        if let Some(&h) = heads.iter().find(|&&i| lines[i] == TBD_UNLINKED_ANSWERS_HEADING) {
            return Some(under(lines, h));
        }
        return Some(format!("{body}\n\n{TBD_UNLINKED_ANSWERS_HEADING}\n{full}\n"));
    }
    let head = if body.is_empty() { String::new() } else { format!("{body}\n\n") };
    Some(format!("{head}{full}\n"))
}

/// Cevap bir EYLEM taşıyor mu: 4+ sözcük ya da 40+ karakter.
///
/// py: answer_has_action
pub fn answer_has_action(answer: &str) -> bool {
    let a = pyc::collapse_ws(crate::idletext::bare_answer(answer));
    pyc::split_ws(&a).count() >= 4 || pyc::len(&a) >= 40
}

/// TODO.md içeriğine direktif satırı ekler. Aynı kimlik ya da aynı özet açık satırsa `None`.
///
/// py: todo_insert_directive
pub fn todo_insert_directive(body: &str, did: &str, summary: &str, date: &str) -> Option<String> {
    if body.contains(&format!("direktif {did})")) || body.contains(&format!("direktif {did},")) {
        return None;
    }
    let duplicate = pyc::splitlines(body).into_iter().any(|ln| {
        OPEN_DIRECTIVE_RE
            .as_ref()
            .and_then(|r| r.captures(ln).ok().flatten())
            .is_some_and(|c| c.get(1).is_some_and(|g| pyc::collapse_ws(g.as_str()) == summary))
    });
    if duplicate {
        return None;
    }
    let sep = if body.ends_with('\n') || body.is_empty() { "" } else { "\n" };
    Some(format!("{body}{sep}- [ ] ({date}, direktif {did}) {summary}\n"))
}

/// TODO.md içeriğine `(sahip cevabı <qid>)` satırı ekler. Aynı kimlik aynı cevapla zaten varsa `None`; cevap DEĞİŞTİYSE açık satır
/// yenisiyle değiştirilir, kapatılmışsa yeni açık satır eklenir.
///
/// py: todo_insert_answer
pub fn todo_insert_answer(text: &str, qid: &str, answer: &str, date: &str) -> Option<String> {
    let ans = file_answer(answer, 600, qid);
    let new = format!("- [ ] (sahip cevabı {qid}, {date}) {ans}");
    if !qid.is_empty() {
        let mark = format!("(sahip cevabı {qid},");
        let mut lines: Vec<&str> = text.split('\n').collect();
        if let Some(i) = lines.iter().rposition(|l| l.contains(&mark)) {
            if line_has_answer(lines[i], &format!(") {ans}")) {
                return None;
            }
            if lines[i].starts_with("- [ ] (sahip cevabı ") {
                lines[i] = &new;
                return Some(lines.join("\n"));
            }
        }
    }
    let body = text.trim_end_matches('\n');
    let sep = if body.is_empty() { "" } else { "\n" };
    Some(format!("{body}{sep}{new}\n"))
}
