//! Her biçimi tanıyan TOBEDECIDED.md okuyucusu (sahip kararı q20261207_192252_990b, TODO "Rust TBD okuyucu").
//!
//! `tbd.rs` (Python `tbd_questions.py` birebir portu, parite bağlı) yalnız üç açık kalıbı tanır; gerçek proje dosyalarında yüzlerce
//! soru bu üçünün dışında kalıyordu. Bu modül ONDAN BAĞIMSIZDIR (parite değişmez) ve SAFTIR: metin girer, madde listesi çıkar;
//! dosya okuma, soru deposu, kilit, canlı bağ çağıranındır. Anahtar/canlı yok.
//!
//! Madde başlangıçları (satır başı, girinti yok):
//!   başlık (`##`..`####`): `## TBD#7 ..`, `## #46 ..`, `### 31) ..`, `## 0. ..`, `## Q12 ..`, `## Vs-22 ..`, `## T8. ..`, `### TBD 44 ..`
//!   liste/paragraf: `- Q47. ..`, `- **12. (YENİ)** ..`, `22. **..**`, `**TBD#10 ..`, `- **K1 (R07):** ..`, `**K01. ..`, `- TBD#1 ..`
//! Kimlik ailesi: `Q47`, `TBD#7` (`#7` ve `TBD 7` aynı aile), düz numara `12`, harf+numara (`Vs-22`, `K01`, `T8`).
//!
//! Durum (kapalı/açık), sırayla:
//!   1. başlıkta açık işareti (`(açık)`, `AÇIK`, `SAHİBE AÇIK`, `bekliyor`) VE gövdede KESİN kapanış yok -> açık;
//!   2. gövdede kapanış işareti ([`CLOSED_RE`]: Python kümesi + `ÇÖZÜLDÜ`, `YAPILDI`, `UYGULANDI`, `CEVAP #N`, `[ESKI/KAPANDI]`) -> kapalı;
//!   3. kapalı bölümün (`## KAPANDI`, `## Sahip kararları`, `## Tarihçe`..) altında -> kapalı;
//!   4. dosyanın başka yerinde bu maddeyi anıp kapatan satır (`CEVAP #7`, `Q21 KAPANDI`) -> kapalı;
//!   5. aynı kimlik birden çok yerde geçiyorsa (soru + cevap kaydı) herhangi biri kapalıysa kapalı.
//!
//! G8h: iki yeni biçim: tablo satırı (`| 8 | konu | .. |`, kimlik `|8` ya da `|~<özet>`; başlık/ayırıcı satırı hariç, tek satır) ve kimliksiz
//! `Soru: ..` bloğu (kimlik `~soru-<özet>`). Kimlikli başlık maddesinin İÇİNDE sayılmazlar (seçenek tablosu/gövdedeki `Soru:` üst maddenindir);
//! `Item::shape` ile ayırt edilir. Eski biçimlerin sonucu DEĞİŞMEZ (kuru koşuda eski açık-soru kümesi birebir aynı).
//!
//! Açık maddenin SORU olması için bir işaret aranır ([`Ask`]): `Öneri/Seçenek` (güçlü), `?` (zayıf), ya da açık bölüm altında olmak
//! (bölüm). Hiçbiri yoksa madde açık ama soru DEĞİL (`Item::ask == None`, [`open_questions`] almaz).
#![allow(clippy::expect_used)] // sabit desenler: birim testleri derlemeyi sınar
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Kapalı madde işaretleri (Python `_CLOSED_RE` kümesinin üst kümesi).
pub const CLOSED_RE: &str = r"~~|✅|[Ss]oru yok|SORU YOK|CEVAPLAN|[Cc]evaplandı|\bCevap(?: \(|:)|KAPANDI|Kapandı|\bKARAR\b|DECIDED|\b[Aa]nswered\b|ANSWERED|CLOSED|Sahip cevabı|ONAYLI|[Oo]naylı|ONAYLANDI|[Oo]naylandı|YAZIM BEKL|[Aa]pproved|ÇÖZÜLDÜ|Çözüldü|\bYAPILDI\b|\bUYGULANDI\b|\bCEVAP\s*#?[A-Z]{0,3}\d|\[ESK[Iİ]|[Cc]evabı\b|✓|\bDONE\b|\bACCEPTED\b|[Aa]ccepted by|\b[Rr]esolved\b|RESOLVED|\b[Dd]ecided\b";
/// Başlıktaki açık işareti.
const OPEN_MARK_RE: &str = r"\(YENİ\)|\(Yeni\)|\(yeni\)|bekliyor|sahibe sorulacak|\((?:AÇIK|Açık|açık)\)|\bAÇIK\b";
/// Başlıktaki işaret KESİN kapanış mı (açık işaretine rağmen kapatır).
const HARD_CLOSE_RE: &str = r"KAPANDI|Kapandı|ÇÖZÜLDÜ|Çözüldü|\bYAPILDI\b|\bUYGULANDI\b|\bCEVAP\s*#?[A-Z]{0,3}\d|~~|✅|\[ESK[Iİ]";
/// Başlığın kendisi "bu soru değil" diyor.
const NOT_QUESTION_RE: &str = r"(?i)soru değil|karar kaydı|karar gerektirmez|bilgi,? sahibe";
/// G8j: başlıkta "karar verildi" sözü (maddeyi kapatır). Olumsuzu ([`DECISION_NEG_RE`]: "karar verilmedi/bekliyor/verilecek") kapatmaz.
const DECISION_HEAD_RE: &str = r"KARAR VERİLDİ|[Kk]arar verildi|\[KARAR\b|KARARLAŞTIRILDI|[Kk]ararlaştırıldı|KARARLAŞTI\b|[Kk]ararlaştı\b|\[İPTAL|\[IPTAL|İPTAL EDİLDİ";
const DECISION_NEG_RE: &str = r"KARAR VERİLMEDİ|[Kk]arar verilmedi|[Kk]arar verilmemiş|KARAR VERİLMEMİŞ|KARAR BEKL|[Kk]arar bekl|KARAR VERİLECEK|[Kk]arar verilecek|KARAR YOK|[Kk]arar yok";
/// Başlıkta "kısmen" (yarım kalmış): en çok Weak.
const PARTIAL_HEAD_RE: &str = r"KISMEN|[Kk]ısmen";
const CLOSED_SECTION_RE: &str = r"(?i)kapan|çözül|arşiv|tarihçe|yapıldı|uygulandı|\bdone\b|closed|answered|cevaplanan|karar özeti|cevaplar";
const OPEN_SECTION_RE: &str = r"(?i)\bopen\b|bekleyen|sahibe sorulacak|\b(?:AÇIK|Açık|açık)\b";
/// G8j: tablo satırında yalnız `(a)` yetmez (ölçümde yanlış pozitif); `Öneri/Seçenek/Options` gerekir.
const ASK_STRONG_ROW_RE: &str = r"Öneri|Recommend|Seçenek|\bOptions?\b";
const ASK_STRONG_RE: &str = r"Öneri|Recommend|Seçenek|\bOptions?\b|\(a\)";

static DECISION_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(DECISION_HEAD_RE).expect("dech"));
static DECISION_NEG: LazyLock<Regex> = LazyLock::new(|| Regex::new(DECISION_NEG_RE).expect("decn"));
static PARTIAL_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(PARTIAL_HEAD_RE).expect("part"));
static NOT_Q: LazyLock<Regex> = LazyLock::new(|| Regex::new(NOT_QUESTION_RE).expect("notq"));
static CLOSED: LazyLock<Regex> = LazyLock::new(|| Regex::new(CLOSED_RE).expect("closed"));
static OPEN_MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(OPEN_MARK_RE).expect("open mark"));
static HARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(HARD_CLOSE_RE).expect("hard"));
static CLOSED_SEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(CLOSED_SECTION_RE).expect("closed sec"));
static OPEN_SEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(OPEN_SECTION_RE).expect("open sec"));
static ASK_STRONG_ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(ASK_STRONG_ROW_RE).expect("askrow"));
static ASK_STRONG: LazyLock<Regex> = LazyLock::new(|| Regex::new(ASK_STRONG_RE).expect("ask"));
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,4})\s+(\S.*)$").expect("heading"));
static LIST_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[-*]\s+)?(?:\[[ xX]\]\s+)?").expect("prefix"));
/// Numarasız kalın soru maddesi: `- **Kota 95 mi 80 mi?** ...`.
static BOLD_Q: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\*\*([^*]{6,200}\?)[^*]{0,40}\*\*").expect("boldq"));
/// Kimliksiz `Soru:` bloğu: `Soru: ..`, `- **Soru:** ..`, `**Soru:** ..` (G8h).
static SORU_BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\*{0,2}Soru\*{0,2}\s*[:—]\s*(?:\*{1,2}\s*)?(\S.*)$").expect("soru"));
/// Tablo ayırıcı satırı `|---|:--:|`.
static TABLE_SEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\|\s*:?-{2,}").expect("tsep"));
/// Tablo satırının ilk hücresi: düz numara / `Q3` / `TBD#4` / `#4` (G8h).
static ROW_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\*\*)?(?:TBD[ -]?#?|#|Q)?(\d{1,6}[a-z]?)(?:\*\*)?$").expect("rowid"));
/// Kimlik belirteci (başlık metni ya da liste satırı, `**` soyulmuş): (ref, kalan).
static ID_TBD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:TBD[ -]?#?|#)(\d{1,9}[a-z]?)\b").expect("tbd"));
static ID_Q: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Q(\d{1,9}[a-z]?)\b").expect("q"));
static ID_NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,9}[a-z]?)[.)](?:\s|\*)").expect("num"));
/// Düz liste maddesi `- C6: ..`, `- Vs-28 (2026-10-30, ..)` (kalın yazı olmadan).
static ID_GEN_LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Z][A-Za-z]{0,2}-?\d{1,6})(?::\s|\s\()").expect("genlist"));
static ID_GEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Z][A-Za-z]{0,2}-?\d{1,6})(?:[.:)\s]|$)").expect("gen"));

/// Soru işareti türü.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// `Öneri`/`Seçenek`/`Options` var.
    Strong,
    /// Yalnız `?` var.
    Weak,
    /// İşaret yok ama açık bölümün (`## AÇIK`) altında.
    Section,
}

/// Maddenin biçimi: eski (kimlikli başlık/liste) ile G8h'nin yeni biçimleri. Tüketici yeni biçimleri ayrı süzebilir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Kimlikli başlık/liste/paragraf (G8g).
    Id,
    /// Tablo satırı `| 2 | ... |` (G8h); soru türü en çok `Weak`.
    TableRow,
    /// Kimliksiz `Soru:` bloğu (G8h); soru türü en çok `Weak`.
    SoruBlock,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Kimlik ailesiyle: `Q47`, `TBD#7`, `12`, `Vs-22`.
    pub id: String,
    /// İlk satır (kırpılmış).
    pub title: String,
    /// Maddenin ilk satır numarası (1 tabanlı).
    pub line: usize,
    /// Son satır (1 tabanlı, dahil).
    pub end: usize,
    /// Gövde (kapanış sınırına kadar, birleşmiş kayıtlar değil: ilk kayıt).
    pub body: String,
    pub closed: bool,
    /// Kapanış/açılış gerekçesi (denetim ve doğrulama için).
    pub why: &'static str,
    /// `None` = açık ama soru değil (ya da kapalı).
    pub ask: Option<Ask>,
    pub shape: Shape,
}

#[derive(Clone)]
struct Start {
    id: String,
    /// Başlık düzeyi (liste/paragraf = 0).
    level: usize,
    shape: Shape,
}

fn strip_bold(s: &str) -> &str {
    s.trim_start_matches("**").trim_start()
}

fn id_of(s: &str, bold: bool) -> Option<String> {
    if let Some(c) = ID_TBD.captures(s) {
        return Some(format!("TBD#{}", &c[1]));
    }
    if let Some(c) = ID_Q.captures(s) {
        return Some(format!("Q{}", &c[1]));
    }
    if let Some(c) = ID_NUM.captures(s) {
        return Some(c[1].trim_start_matches('0').to_string()).map(|n| if n.is_empty() { "0".into() } else { n });
    }
    // harf+numara: yalnız kalın yazıda (`- **K1 (R07):**`) ya da başlıkta; düz maddede yanlış pozitif çok.
    if bold {
        if let Some(c) = ID_GEN.captures(s) {
            return Some(c[1].to_string());
        }
    }
    None
}

fn start_of(line: &str) -> Option<Start> {
    if let Some(c) = HEADING.captures(line) {
        let level = c[1].len();
        if level < 2 {
            return None;
        }
        let text = strip_bold(&c[2]);
        return id_of(text, true).map(|id| Start { id, level, shape: Shape::Id });
    }
    if line.starts_with([' ', '\t']) {
        return None;
    }
    let rest = LIST_PREFIX.replace(line, "");
    let bold = rest.starts_with("**");
    let text = strip_bold(&rest);
    // düz `22. metin` yalnız satırda kalın yazı varsa madde (Python kuralı); `- Q47.`/`- TBD#1` her halükârda
    let listed = line.starts_with(['-', '*']);
    let id = id_of(text, bold).or_else(|| {
        if listed && !bold {
            ID_GEN_LIST.captures(text).map(|c| c[1].to_string())
        } else {
            None
        }
    });
    let Some(id) = id else {
        // kimliksiz kalın soru: `- **...?**` (yalnız liste maddesi; düz paragraf kalın cümleleri madde değil)
        if line.starts_with(['-', '*']) {
            if let Some(c) = BOLD_Q.captures(&rest) {
                let slug: String = c[1].chars().filter(|ch| ch.is_alphanumeric()).take(40).collect::<String>().to_lowercase();
                return Some(Start { id: format!("~{slug}"), level: 0, shape: Shape::Id });
            }
        }
        return None;
    };
    Some(Start { id, level: 0, shape: Shape::Id })
}

fn slug(t: &str) -> String {
    t.chars().filter(|ch| ch.is_alphanumeric()).take(40).collect::<String>().to_lowercase()
}

/// G8h: tablo satırı ya da kimliksiz `Soru:` bloğu. `prev`/`next` tablo başlık satırını elemek içindir.
fn start_new(line: &str, next: Option<&str>) -> Option<Start> {
    if line.starts_with('|') {
        if TABLE_SEP.is_match(line) || next.is_some_and(|n| TABLE_SEP.is_match(n)) {
            return None; // ayırıcı ve başlık satırı
        }
        let cells: Vec<&str> = line.trim().trim_matches('|').split('|').map(str::trim).collect();
        if cells.len() < 2 {
            return None;
        }
        let first = cells[0];
        let id = match ROW_ID.captures(first) {
            Some(c) => format!("|{}", &c[1]),
            None => format!("|~{}", slug(&cells[..2.min(cells.len())].join(" "))),
        };
        if id == "|~" {
            return None;
        }
        return Some(Start { id, level: 0, shape: Shape::TableRow });
    }
    if line.starts_with([' ', '\t']) {
        return None;
    }
    let rest = LIST_PREFIX.replace(line, "");
    let c = SORU_BLOCK.captures(&rest)?;
    let id = format!("~soru-{}", slug(&c[1]));
    Some(Start { id, level: 0, shape: Shape::SoruBlock })
}

/// Kimlik ailesi: `Q`, `TBD`, düz numara, harf+numara (kardeş maddeyi başka aileden iç içe maddeden ayırır).
fn family(id: &str) -> u8 {
    if id.starts_with('|') || id.starts_with("~soru-") {
        5
    } else if id.starts_with('Q') {
        1
    } else if id.starts_with("TBD#") {
        2
    } else if id.starts_with(|c: char| c.is_ascii_digit()) {
        3
    } else {
        4
    }
}

fn id_is_num(id: &str) -> bool {
    family(id) == 3
}

fn mentions(id: &str) -> Regex {
    // harf eki (`207b`) kimliğin parçası: `#207` kapanışı `#207b`yi kapatmaz
    let pat = if let Some(n) = id.strip_prefix('Q') {
        format!(r"\bQ{}\b", regex::escape(n))
    } else if let Some(n) = id.strip_prefix("TBD#") {
        format!(r"(?:TBD ?)?#{}\b", regex::escape(n))
    } else if id.chars().all(|c| c.is_ascii_digit()) {
        format!(r"(?i)\b(?:madde|item) {id}\b|CEVAP\s*#?{id}\b")
    } else {
        format!(r"\b{}\b", regex::escape(id))
    };
    Regex::new(&pat).expect("mentions")
}

struct Block {
    start: Start,
    first: usize,
    end: usize,
    /// Kapsayan bölümün başlığı (boş = yok); başlık maddesi için yalnız KENDİNDEN DÜŞÜK düzeyli bölüm sayılır.
    section: String,
}

fn blocks(lines: &[&str]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut section = String::new();
    let mut section_level = 0usize;
    let mut enclosing_end = 0usize;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let new_shape = if start_of(line).is_none() { start_new(line, lines.get(i + 1).copied()) } else { None };
        // G8h biçimleri kimlikli başlık maddesinin İÇİNDE sayılmaz: tablo satırı seçenek, `Soru:` üst maddenin gövdesidir
        let new_shape = new_shape.filter(|_| i >= enclosing_end);
        if let Some(st) = start_of(line).or(new_shape) {
            // başlık maddesinin içindeki düz numaralı (kalın yazısız) satırlar sıradan sayımdır, madde değil
            if st.level == 0 && i < enclosing_end && id_is_num(&st.id) && !line.contains("**") {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            if st.shape == Shape::TableRow {
                // tek satır
            } else if st.level > 0 {
                while j < lines.len() {
                    if HEADING.captures(lines[j]).is_some_and(|c| c[1].len() <= st.level) {
                        break;
                    }
                    // aynı aileden, girintisiz liste/paragraf kardeşi (`## 74. ..` sonrası `75. **..**`): bloğu bitirir
                    if let Some(sib) = start_of(lines[j]).filter(|x| x.level == 0) {
                        if family(&sib.id) == family(&st.id) && sib.id != st.id {
                            break;
                        }
                    }
                    j += 1;
                }
            } else {
                // liste/paragraf: girintili satırlar; boş satırdan sonra girintisiz metin bitirir; sonraki madde/başlık bitirir
                while j < lines.len() {
                    let l = lines[j];
                    if HEADING.is_match(l) || start_of(l).is_some() || (st.shape == Shape::SoruBlock && start_new(l, None).is_some()) {
                        break;
                    }
                    if l.trim().is_empty() {
                        let next = lines[j + 1..].iter().find(|x| !x.trim().is_empty());
                        if next.is_none_or(|n| !n.starts_with([' ', '\t'])) {
                            break;
                        }
                    }
                    j += 1;
                }
            }
            // düz dosyada kardeş `##` başlıkları birbirinin bölümü DEĞİLDİR: başlık maddesi yalnız kendinden üst düzeyli bölüm altında sayılır
            let inherit = st.level == 0 || st.level > section_level;
            let was = section.clone();
            if st.level > 0 && st.level <= section_level {
                // aynı ya da üst düzeyli madde başlığı önceki bölümü bitirir (düz dosyada ardışık kardeşler)
                section.clear();
                section_level = 0;
            }
            out.push(Block { start: st.clone(), first: i, end: j, section: if inherit { was } else { String::new() } });
            // iç içe maddeler de ayrı madde olarak taranır; üst maddenin kapanışı yalnız KENDİ satırlarına bakar (`parse`)
            if st.level > 0 {
                enclosing_end = j;
            }
            i += 1;
            continue;
        }
        if let Some(c) = HEADING.captures(line) {
            // dosya başlığı (`# TOBEDECIDED: x (sahip kararları)`) bölüm bağlamı değildir
            section = if c[1].len() >= 2 { c[2].to_string() } else { String::new() };
            section_level = c[1].len();
        }
        i += 1;
    }
    out
}

/// Metindeki TÜM maddeler (açık ve kapalı), ilk görülme sırasıyla; aynı kimlik tek madde (kapalı kayıt varsa kapalı).
pub fn parse(text: &str) -> Vec<Item> {
    let lines: Vec<&str> = text.split('\n').collect();
    let blks = blocks(&lines);
    let mut order: Vec<String> = Vec::new();
    let mut by_id: HashMap<String, Item> = HashMap::new();
    for b in &blks {
        // üst maddenin gövdesi: içindeki ayrı maddelerin satırları hariç
        let nested: Vec<(usize, usize)> = blks.iter().filter(|c| c.first > b.first && c.first < b.end).map(|c| (c.first, c.end.min(b.end))).collect();
        let own: Vec<&str> = (b.first..b.end).filter(|k| !nested.iter().any(|(a, z)| (*a..*z).contains(k))).map(|k| lines[k]).collect();
        let body = own.join("\n").trim_end().to_string();
        let head = lines[b.first];
        let (closed, why) = judge(&lines, b, &body, head);
        let mut ask = if closed { None } else { ask_of(&body, &b.section, b.start.shape) };
        if ask == Some(Ask::Strong) && PARTIAL_HEAD.is_match(head) {
            ask = Some(Ask::Weak); // G8j: "KISMEN" yarım kalmış madde, güçlü soru değil
        }
        let item = Item {
            id: b.start.id.clone(),
            title: head.trim().chars().take(160).collect(),
            line: b.first + 1,
            end: b.end,
            body,
            closed,
            why,
            ask,
            shape: b.start.shape,
        };
        match by_id.get_mut(&item.id) {
            None => {
                order.push(item.id.clone());
                by_id.insert(item.id.clone(), item);
            }
            Some(prev) => {
                if item.closed && !prev.closed {
                    prev.closed = true;
                    prev.why = "başka kayıt kapalı";
                    prev.ask = None;
                }
            }
        }
    }
    order.into_iter().filter_map(|k| by_id.remove(&k)).collect()
}

fn judge(lines: &[&str], b: &Block, body: &str, head: &str) -> (bool, &'static str) {
    if NOT_Q.is_match(head) {
        return (true, "başlık: soru değil");
    }
    if head.trim_start().starts_with(['-', '*']) && (head.contains("[x]") || head.contains("[X]")) {
        return (true, "kutu işaretli");
    }
    if DECISION_HEAD.is_match(head) && !DECISION_NEG.is_match(head) {
        return (true, "başlıkta karar verildi");
    }
    let head_open = OPEN_MARK.is_match(head);
    if head_open && !HARD.is_match(body) {
        return (false, "başlıkta açık işareti");
    }
    // G8j: "KARAR BEKLİYOR/karar verilmedi" kapanış sözü DEĞİL (`\bKARAR\b` onları kapatıyordu)
    if CLOSED.is_match(&DECISION_NEG.replace_all(body, " ")) {
        return (true, "kapanış işareti");
    }
    if CLOSED_SEC.is_match(&b.section) && !OPEN_SEC.is_match(&b.section) {
        return (true, "kapalı bölüm");
    }
    if b.start.shape != Shape::Id {
        return (false, "kapanış yok");
    }
    let rx = mentions(&b.start.id);
    for (k, ln) in lines.iter().enumerate() {
        if (b.first..b.end).contains(&k) {
            continue;
        }
        if rx.is_match(ln) && CLOSED.is_match(ln) {
            return (true, "başka satır kapatıyor");
        }
    }
    (false, "kapanış yok")
}

fn ask_of(body: &str, section: &str, shape: Shape) -> Option<Ask> {
    // G8h: yeni biçimlerde işaret yoksa tablo satırı `?` ister, `Soru:` bloğu kendiliğinden soru sayılır (en az `Weak`)
    if shape != Shape::Id && !ASK_STRONG.is_match(body) {
        return (shape == Shape::SoruBlock || body.contains('?')).then_some(Ask::Weak);
    }
    if shape == Shape::TableRow && ASK_STRONG.is_match(body) && !ASK_STRONG_ROW.is_match(body) {
        return Some(Ask::Weak);
    }
    if ASK_STRONG.is_match(body) {
        Some(Ask::Strong)
    } else if body.contains('?') {
        Some(Ask::Weak)
    } else if OPEN_SEC.is_match(section) {
        Some(Ask::Section)
    } else {
        None
    }
}

/// Açık VE soru olan maddeler (sahibe gidecek aday liste).
pub fn open_questions(text: &str) -> Vec<Item> {
    parse(text).into_iter().filter(|i| !i.closed && i.ask.is_some()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_in_head_closes_but_negated_decision_does_not() {
        let t = "5. **[KARAR VERİLDİ 2026-11-25 (a); uygulama bekliyor]** node_b-pull ne olsun? Öneri: a\n\
                 6. **[KARAR VERİLMEDİ, bekliyor]** kota ne olsun? Öneri: a\n\
                 7. **KARAR BEKLİYOR: log süresi?** Öneri: 30 gün\n";
        let p = parse(t);
        let by = |id: &str| p.iter().find(|i| i.id == id).unwrap();
        assert!(by("5").closed && by("5").why == "başlıkta karar verildi", "{:?}", by("5"));
        assert!(!by("6").closed && by("6").ask == Some(Ask::Strong), "{:?}", by("6"));
        assert!(!by("7").closed, "{:?}", by("7"));
    }

    #[test]
    fn karar_lasti_closes_and_table_row_needs_real_option_word() {
        let t = "## 8. Müşteri ISO'su — KARARLAŞTI 2026-10-12: art arda\n(a) iki tetik mi (b) döngü mü? Öneri: a\n";
        assert!(parse(t)[0].closed, "{:?}", parse(t)[0]);
        let t = "| Konu | Durum |\n|---|---|\n| Fikir X | (a) şunu yap; (b) bunu |\n| Fikir Y | (a) şu; (b) bu. Öneri: (a) |\n";
        let p = parse(t);
        assert_eq!(p.iter().find(|i| i.title.contains("Fikir X")).unwrap().ask, Some(Ask::Weak));
        assert_eq!(p.iter().find(|i| i.title.contains("Fikir Y")).unwrap().ask, Some(Ask::Strong));
    }

    #[test]
    fn cancelled_head_closes_but_cancel_question_does_not() {
        let t = "## TBD#4 — [İPTAL 21 Kas: Ankara gitti] Ankara GPU yolu\nÖneri: a\n\
                 ## TBD#5 — Eski kayıt İPTAL EDİLDİ\nÖneri: a\n\
                 ## TBD#6 — Bu iş iptal edilsin mi?\nSeçenek (a) evet (b) hayır. Öneri: a\n";
        let p = parse(t);
        let by = |id: &str| p.iter().find(|i| i.id == id).unwrap();
        assert!(by("TBD#4").closed && by("TBD#5").closed, "{:?}", p);
        assert!(!by("TBD#6").closed && by("TBD#6").ask == Some(Ask::Strong), "{:?}", by("TBD#6"));
    }

    #[test]
    fn partial_head_is_weak_not_strong() {
        let t = "### 5) Güvenlik izinleri — ⚠️ KISMEN (chmod yapıldı)\nÖneri: kalanı da yap\n### 6) Başka\nÖneri: a\n";
        let p = parse(t);
        assert_eq!(p[0].ask, Some(Ask::Weak), "{:?}", p[0]);
        assert_eq!(p[1].ask, Some(Ask::Strong));
        assert!(open_questions(t).iter().any(|i| i.id == "5"), "Weak yine açık madde, yalnız Strong değil");
    }

    #[test]
    fn derived_ids_survive_line_shifts_but_follow_text() {
        let a = "- **Kota 95 mi 80 mi olsun?** Öneri: 95\n\nSoru: Disk eşiği kaç olsun? Öneri: 90\n\n| 3 | Log süresi | açık? |\n";
        let shifted = format!("# yeni başlık\n\nara satır\n\n{a}");
        let ids = |t: &str| parse(t).into_iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(ids(a), ids(&shifted), "satır kayması kimliği değiştirmez");
        assert!(ids(a).iter().any(|i| i.starts_with('~')));
        // metin değişirse (ilk 40 harf) kimlik değişir: eski soru kapanır, yenisi açılır, yine de yinelenen açık soru olmaz
        let edited = a.replace("Kota 95 mi 80 mi olsun?", "Tavan 95 mi 80 mi olsun?");
        assert_ne!(ids(a), ids(&edited));
    }

    fn ids(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn kultur_q_items() {
        let t = "- Q47. Hangi tarih? Öneri: A.\n  devam satırı\n- Q48. Kapandı: B. Öneri yok\n- Q49. Not mu? Öneri: C.\n";
        let o = open_questions(t);
        assert_eq!(ids(&o), ["Q47", "Q49"]);
        assert_eq!(o[0].ask, Some(Ask::Strong));
        assert!(o[0].body.contains("devam"));
    }

    #[test]
    fn wifi5g_open_section_bold_numbered() {
        let t = "## AÇIK (2026-12-15: 4, 22)\n- **4. Zenodo Publish ve DOI** (sahip yapar)\n- **14. KAPANDI (2026-12-15): İkinci kodlayıcı.** dosya\n- **22. Editöre ön soru (sahip 15 Ara: A).** Taslak\n  - alt satır\n## Durum\nmetin\n";
        let p = parse(t);
        assert_eq!(ids(&p), ["4", "14", "22"]);
        assert!(!p[0].closed && p[0].ask == Some(Ask::Section));
        assert!(p[1].closed);
        // `22` başlığındaki "sahip 15 Ara: A" kapanış işareti değil; açık bölüm
        assert!(!p[2].closed, "{:?}", p[2]);
    }

    #[test]
    fn edgeppr_heading_with_open_mark_and_decided() {
        let t = "## TBD#7 Rakip ürünler (KARAR 14 Ara: ölç)\nÖneri: A\n## TBD#9 frp ad araya girmesi (açık)\nSeçenek: a, b. Öneri: a\n## TBD#10 Soru\nNe yapalım? Öneri: x\n";
        let p = parse(t);
        assert_eq!(ids(&p), ["TBD#7", "TBD#9", "TBD#10"]);
        assert!(p[0].closed && !p[1].closed && !p[2].closed);
        assert_eq!(open_questions(t).len(), 2);
    }

    #[test]
    fn faiz_hash_and_buweb_numbered_and_triple_hash() {
        let t = "## #6 Konu\nÖneri: X\n\n## #7 Konu\nÖneri: Y\nCevap: tamam\n## Madde listesi\n22. **Late final** ne olsun? Öneri: a\n### 31) Gerçek yazar incelemesi\nSeçenek A/B. Öneri: A\n### 32) Başka\nKAPANDI\n";
        let o = open_questions(t);
        assert_eq!(ids(&o), ["TBD#6", "22", "31"]);
    }

    #[test]
    fn closed_section_and_cross_reference() {
        let t = "## KAPANDI (2026-10-20)\n- Q1. Eski? Öneri: a\n## AÇIK\n- Q2. Yeni? Öneri: b\n- Q3. Başka? Öneri: c\n- CEVAP Q3: evet\n";
        let o = open_questions(t);
        assert_eq!(ids(&o), ["Q2"]);
    }

    #[test]
    fn letter_suffix_is_part_of_the_id_in_cross_references() {
        // R2-06: `TBD#207`nin kapanışı `TBD#207b`yi kapatmaz (tersi de)
        let t = "## TBD#207 kota: KAPANDI\n\n## TBD#207b hangi depo? Öneri: A\n";
        assert_eq!(ids(&open_questions(t)), ["TBD#207b"]);
        let t = "- Q47. Eski? KAPANDI\n- Q47a. Hangisi? Öneri: a\n";
        assert_eq!(ids(&open_questions(t)), ["Q47a"]);
        let t = "## TBD#207 kota? Öneri: A\n## TBD#207b hangi depo? KAPANDI\n";
        assert_eq!(ids(&open_questions(t)), ["TBD#207"]);
        // ekli kimliğin kendi kapanış satırı hâlâ kapatır
        let t = "## TBD#207b hangi depo? Öneri: A\n## Notlar\nTBD#207b KAPANDI: b\n";
        assert!(open_questions(t).is_empty(), "{:?}", parse(t));
        let t = "- Q47a. Hangisi? Öneri: a\n## Notlar\nCEVAP Q47a: evet, KAPANDI\n";
        assert!(open_questions(t).is_empty(), "{:?}", parse(t));
    }

    #[test]
    fn duplicate_id_merges_closed() {
        let t = "## #7 Soru\nÖneri: a\n## #7 kısmi cevap (2026-10-20)\nCevap: b\n";
        assert!(open_questions(t).is_empty());
        assert_eq!(parse(t).len(), 1);
    }

    #[test]
    fn bold_generic_ids_and_paragraph_items() {
        let t = "- **K1 (R07):** Ölüm tarihi? Seçenek a/b\n**TBD#10 (2026-11-07):** karar bekliyor? Öneri: A\n- B13 ~328: not\n";
        let p = parse(t);
        assert_eq!(ids(&p), ["K1", "TBD#10"]);
    }

    #[test]
    fn new_shapes_checkbox_suffix_plain_numbered_idless_and_list_ids() {
        let t = "- [ ] **TBD-13 Koşullu evet?** (a) x; (b) y\n### 207b) Konu\nÖneri: a\n## Liste\n17. h2 yavaş okuyucu? Öneri: evet\n- **Kota 95 mi 80 mi?** Öneri: 80.\n- C6: Teslim testi verilir mi? Öneri: R2\n";
        let o = open_questions(t);
        let v: Vec<&str> = o.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(v[0], "TBD#13");
        assert!(v.contains(&"TBD#207b") || v.contains(&"207b"), "{v:?}");
        assert!(v.contains(&"17") && v.contains(&"C6"), "{v:?}");
        assert!(v.iter().any(|x| x.starts_with("~kota")), "{v:?}");
    }

    #[test]
    fn answer_record_closes_and_loose_open_word_does_not_open() {
        let t = "**T-2 Taslak kararları:** (a) arXiv mi? Öneri: a\n**T-2 cevabı (sahip):** evet\n1. **Yayın izni.** kod açık (GPL) mı? Seçenekler: a, b KARAR: yok\n";
        let p = parse(t);
        assert!(p[0].closed, "{:?}", p[0]);
    }

    #[test]
    fn checked_box_done_and_accepted_are_closed() {
        let t = "- [x] **TBD-10 Artefaktlar?** Options: (A) x. Öneri: A\n## TBD-17 — makale çıkar mı? ✓ IMPL DONE\nÖneri: a\n## 49. Spec [ACCEPTED by the owner]\nÖneri: b\n";
        assert!(open_questions(t).is_empty(), "{:?}", parse(t));
    }

    #[test]
    fn sibling_headings_do_not_inherit_section_and_numbered_sibling_ends_heading_block() {
        let t = "## CEVAPLAR (sahip)\n## #276 Bilet? Öneri: a\n## 74. Soru mu? — YENİ\nÖneri: b\n75. **Longhorn yedek?** Öneri: c\n";
        let ids: Vec<String> = open_questions(t).into_iter().map(|i| i.id).collect();
        assert_eq!(ids, ["TBD#276", "74", "75"]);
    }

    #[test]
    fn table_rows_and_idless_soru_blocks() {
        let t = "| # | Konu | Not |\n|---|---|---|\n| 8 | JWT nerede saklansın? | açık |\n| 9 | Eski konu? | KAPANDI |\n| 10 | bilgi satırı | yok |\n\nSoru: Reader deploy edilsin mi?\nÖneri: evet\n\n- **Soru:** x mi yoksa y mi?\n";
        let o = open_questions(t);
        assert_eq!(o.len(), 3, "{o:?}");
        assert!(o.iter().all(|i| i.shape != Shape::Id), "{o:?}");
        assert_eq!(o[0].id, "|8");
        assert_eq!(o[0].ask, Some(Ask::Weak)); // yalnız `?`
        assert!(o[1].body.contains("Öneri"));
        assert_eq!(o[1].ask, Some(Ask::Strong));
        assert_eq!(o[2].ask, Some(Ask::Weak)); // `Soru:` işaretsiz = en az Weak
    }

    #[test]
    fn new_shapes_do_not_steal_from_heading_items() {
        let t = "## TBD#5 Konu\nSoru: A mı B mi?\nÖneri: A\n| 1 | seçenek a? | x |\n";
        let p = parse(t);
        assert_eq!(ids(&p), ["TBD#5"]);
        assert_eq!(p[0].ask, Some(Ask::Strong));
    }

    #[test]
    fn no_signal_is_not_a_question() {
        let t = "## 3. Başlık\nsadece bilgi\n";
        let p = parse(t);
        assert_eq!(ids(&p), ["3"]);
        assert!(open_questions(t).is_empty());
    }

    #[test]
    fn nested_list_inside_heading_item_is_separate_and_parent_ignores_child_closure() {
        let t = "## TBD#1 Konu? Öneri: x\n- Q9. alt? Öneri: a KAPANDI\n- Q10. alt2? Öneri: b\n1. sıradan sayım\n";
        let p = parse(t);
        assert_eq!(ids(&p), ["TBD#1", "Q9", "Q10"]);
        assert!(!p[0].closed && p[1].closed && !p[2].closed, "{p:?}");
    }
}
