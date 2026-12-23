//! Projenin TODO.md taraması (C8a): `py/claudeops/commands/web_steward.py`nin `_scan_todo`, `_todo_line_tagged`,
//! `_todo_owned_by_other`, `_oldest_open_of`, `_open_work_gated_of` ve `_claim_check_of` işlevlerinin SAF çekirdeği.
//!
//! G/Ç (dosya bulma `_doc_path`, realpath, `TODO_MAX_BYTES` sınırı, okuma, `_cwd_resolver`, git, pid) çağıranda kalır: buradaki
//! işlevler çözülmüş metni ve değerleri alır. Metin, dosyanın `errors="replace"` ile çözülmüş HAM içeriğidir; Python'daki
//! metin kipi okumasının satır sonu çevirisi (`\r\n`, tek `\r` -> `\n`; satırlar yalnız `\n`de bölünür, `\x0b \x0c \x1c-\x1e
//! \x85 U+2028 U+2029` BÖLMEZ) burada yapılır (`pyc::readlines`).

use crate::consts_gen::{OWNER_TODO_LINE_RE, OWNER_WAIT_LINE_RE};
use crate::idletext::{has_next_note, stale_next_note};
use crate::prompts::{check_note_claims, note_claims};
use crate::pyc;
use std::sync::LazyLock;

type Fancy = LazyLock<Option<fancy_regex::Regex>>;

/// Kapanmış satır işaretleri (`re.I`).
///
/// py: web_steward._TODO_DONE_RE
pub const TODO_DONE_RE: &str = "(?i)YAPILDI|ÇÖZÜLDÜ|KAPANDI|TAMAM|✅|\\bDONE\\b";

/// Kutudan sonraki ilk parantez (etiket); `re.match`.
///
/// py: web_steward._TODO_OPEN_TAG_RE
pub const TODO_OPEN_TAG_RE: &str = "\\s*(?:[-*+]|\\d+[.)])\\s*\\[[ ~]\\]\\s*\\(([^)]*)\\)";

/// `_scan_todo`nun `re.match` desenleri (tek tek işlevde satır içi yazılmışlardır).
pub const BOXED_RE: &str = "\\s*(?:[-*+]|\\d+[.)])\\s*\\[[xX]\\]";
pub const OPEN_BOX_RE: &str = "\\s*(?:[-*+]|\\d+[.)])\\s*\\[[ ~]\\]";
pub const UNBOXED_RE: &str = "(?:[-*+]|\\d+[.)])\\s+\\S";
/// `_oldest_open_of`taki `re.sub(r"^...", "", ln)` deseni.
pub const ITEM_PREFIX_RE: &str = "\\s*(?:[-*+]|\\d+[.)])\\s*\\[[ ~]\\]\\s*";

static DONE: Fancy = LazyLock::new(|| pyc::py_regex(TODO_DONE_RE));
static TAG: Fancy = LazyLock::new(|| pyc::py_regex(&format!("^(?:{TODO_OPEN_TAG_RE})")));
static BOXED: Fancy = LazyLock::new(|| pyc::py_regex(&format!("^(?:{BOXED_RE})")));
static OPEN_BOX: Fancy = LazyLock::new(|| pyc::py_regex(&format!("^(?:{OPEN_BOX_RE})")));
static UNBOXED: Fancy = LazyLock::new(|| pyc::py_regex(&format!("^(?:{UNBOXED_RE})")));
static ITEM_PREFIX: Fancy = LazyLock::new(|| pyc::py_regex(&format!("^(?:{ITEM_PREFIX_RE})")));
static OWNER_TODO: Fancy = LazyLock::new(|| pyc::py_regex(OWNER_TODO_LINE_RE.as_str()));
static OWNER_WAIT: Fancy = LazyLock::new(|| pyc::py_regex(OWNER_WAIT_LINE_RE.as_str()));

/// `re.I` desenlerinde `search` (girdi `ci_input`tan geçer).
fn ci_search(re: &Fancy, s: &str) -> bool {
    pyc::is_match(re, &pyc::ci_input(s))
}

/// `re.match` ya da `re.search` (desen `^` ile kurulduğundan aynı), büyük/küçük harf duyarlı desenler.
fn found(re: &Fancy, s: &str) -> bool {
    pyc::is_match(re, s)
}

/// Satır kutulu-açık (`[ ]`/`[~]`) madde mi.
fn is_open_box(ln: &str) -> bool {
    found(&OPEN_BOX, ln)
}

/// `re.sub(r"[\W_]", "", s).lower()`: harf/rakam dışı her karakter atılır.
fn squash(s: &str) -> String {
    pyc::lower(&s.chars().filter(|c| pyc::is_alnum(*c)).collect::<String>())
}

/// Ortak TODO satırı bu projeye mi etiketli: kutudan sonraki ilk parantezin `,`/`;` ile ayrılan parçalarından biri, harf/rakam
/// dışı karakterler atılınca proje adına eşit (`(rs-prov, ...)` -> rsprov, `(26 Kas, copsdev; kapı: cops)` -> copsdev).
///
/// py: web_steward._todo_line_tagged
pub fn todo_line_tagged(ln: &str, proj: &str) -> bool {
    let Some(re) = TAG.as_ref() else { return false };
    let Some(caps) = re.captures(ln).ok().flatten() else { return false };
    let want = squash(proj);
    caps.get(1).is_some_and(|m| m.as_str().split([',', ';']).any(|t| squash(t) == want))
}

/// `_scan_todo`nun dosya okuma sonrası kısmı: (açık iş sayısı, sahibe bağlı etiketli açık satır sayısı).
/// `shared`: TODO.md başka kayıtlı projenin klasöründe (`owned_by_other`); o zaman yalnız bu projeye etiketli satırlar
/// sayılır ve ikisi de 0 ise `None` (bilinmiyor). Kutulu satır hiç yoksa kutusuz maddeler sayılır (biçim tanınmadı).
///
/// py: web_steward._scan_todo
pub fn scan_todo_text(text: &str, proj: &str, shared: bool, skip_cila: bool) -> Option<(i64, i64)> {
    let (mut n_open, mut n_owner, mut n_boxed, mut n_unboxed) = (0_i64, 0_i64, 0_i64, 0_i64);
    for ln in pyc::readlines(text) {
        if shared && !todo_line_tagged(&ln, proj) {
            continue;
        }
        if found(&BOXED, &ln) {
            n_boxed += 1;
            continue;
        }
        if !is_open_box(&ln) {
            if found(&UNBOXED, &ln) && !ci_search(&DONE, &ln) && !ci_search(&OWNER_WAIT, &ln) {
                n_unboxed += 1;
            }
            continue;
        }
        n_boxed += 1;
        if ci_search(&OWNER_TODO, &ln) {
            n_owner += 1;
        }
        if skip_cila && ln.contains("Fable cila") {
            continue;
        }
        if !ci_search(&OWNER_WAIT, &ln) {
            n_open += 1;
        }
    }
    if shared {
        return (n_open != 0 || n_owner != 0).then_some((n_open, n_owner));
    }
    if n_boxed == 0 && n_open == 0 {
        n_open = n_unboxed;
    }
    Some((n_open, n_owner))
}

/// `_oldest_open_of`: dosyada ilk açık sahipsiz kutulu madde metni; `Fable cila` maddeleri en sona (yalnız onlar kaldıysa
/// ilki); yok = "". `shared`: ortak dosya, başka projenin maddesi bu projeden istenmez (`scan_todo_text` ile aynı kural).
///
/// py: web_steward._oldest_open_of
pub fn oldest_open_text(text: &str, proj: &str, shared: bool) -> String {
    let mut cila = String::new();
    for ln in pyc::readlines(text) {
        if shared && !todo_line_tagged(&ln, proj) {
            continue;
        }
        if is_open_box(&ln) && !ci_search(&OWNER_WAIT, &ln) {
            let rest =
                ITEM_PREFIX.as_ref().and_then(|r| r.find(&ln).ok().flatten()).map_or(ln.as_str(), |m| &ln[m.end()..]);
            let item = pyc::strip(rest).to_string();
            if !ln.contains("Fable cila") {
                return item;
            }
            if cila.is_empty() {
                cila = item;
            }
        }
    }
    cila
}

/// `_todo_owned_by_other`: TODO.md'nin GERÇEK yolunun klasörü (`home`) bu projenin kendi klasörünün (`own_real`) dışında ve
/// BAŞKA kayıtlı bir projenin klasöründeyse, ya da aynı klasörü paylaşan kayıtlı projeden adı uzun olan bu projeyse true.
/// `others`: kayıt sırasıyla `(ad, çözülmüş realpath)`; klasörü bilinmeyen (uzak/yok) proje `""` taşır; `proj` kendisi atlanır.
///
/// py: web_steward._todo_owned_by_other
pub fn owned_by_other(proj: &str, own_real: &str, home: &str, others: &[(String, String)]) -> bool {
    others.iter().any(|(name, other_real)| {
        name != proj
            && !other_real.is_empty()
            && other_real == home
            && (home != own_real || (pyc::len(proj) > pyc::len(name) && proj.starts_with(name.as_str())))
    })
}

/// `_open_work_gated_of`in `count` gövdesi (Fable cila ters kapısı): `real` = cila hariç sayı, `all` = cila dahil sayı,
/// `tbd` = açık TBD sayısı (hepsi `None` = bilinmiyor). Cila dışı iş varsa (ya da bilinmiyorsa) o sayı; yalnız cila
/// kaldıysa açık TBD yokken cila sayısı, varken 0. `all` okunamadıysa `None` ("cila yok" sayılmaz). Python `all`/`tbd` okumasını
/// her zaman yapmaz (G/Ç, yan etkisiz).
///
/// py: web_steward._open_work_gated_of
pub fn gated_open_work(real: Option<i64>, all: Option<i64>, tbd: Option<i64>) -> Option<i64> {
    let real = match real {
        Some(r) if r <= 0 => r,
        other => return other,
    };
    let cila = all?.saturating_sub(real).max(0);
    if cila != 0 && tbd.unwrap_or(0) > 0 {
        return Some(0);
    }
    Some(cila)
}

/// `_claim_check_of` gövdesi: notun doğrulanabilir iddialarını (bayat `sıradaki:`, PID, "kapıda bekliyor") gerçekle
/// karşılaştırır. Notsuz/boşluk notu `[]`. `todo_text`/`done_text` projenin YEREL dosyaları (okunamayan, uzak, başkasının
/// dosyası = ""); `pid_alive`/`gate_ahead` yalnız ilgili iddia varken çağrılır. Uzak proje ve G/Ç hataları çağıranda
/// (Python'da `except Exception` -> `[]`: saf kısım hata vermez).
///
/// py: web_steward._claim_check_of
pub fn claim_check(
    notes: &str,
    todo_text: &str,
    done_text: &str,
    pid_alive: &dyn Fn(i64) -> Option<bool>,
    gate_ahead: &dyn Fn() -> Option<i64>,
) -> Vec<String> {
    if pyc::strip(notes).is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let stale = if has_next_note(notes) { stale_next_note(notes, todo_text, done_text) } else { String::new() };
    if !stale.is_empty() {
        out.push(format!(
            "notta sıradaki iş \"{stale}\" deniyor ama TODO.md/DONE.md'de KAPALI; notu açık bir maddeyle güncelle"
        ));
    }
    let claims = note_claims(notes);
    if !claims.pids.is_empty() || claims.gate {
        out.extend(check_note_claims(notes, pid_alive, gate_ahead, true));
    }
    out
}
