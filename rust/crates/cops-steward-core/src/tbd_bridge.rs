//! `tbd_formats` okuyucusunu soru deposuna bağlayan SAF köprü (sahip kararı q20261207_192252_990b, TODO "Rust TBD okuyucu BAĞLAMA").
//!
//! `tbd.rs` (Python paritesi) DEĞİŞMEZ ve kendi sorularını (`tbd-file:<ref>`) yönetmeye devam eder. Bu köprü ANAHTAR AÇIKKEN onun
//! ardından koşar; kapalıyken çağrılmaz, hiçbir şey değişmez.
//!
//! Kurallar:
//! * YALNIZ `Ask::Strong` açık madde sahibe SORU olur (`source = "tbd-fmt:<kimlik>"`). `Weak` ve `Section` bildirimsiz ve soru
//!   DEĞİL: ayrı listeye ([`WeakEntry`]) yazılır (çağıran saklar), sahibin listesine girmez.
//! * Ayrı önek (`tbd-fmt:`): Python `sync_apply` kendi önekinde olmayan (`tbd-file:`) soruya dokunmaz; yoksa açtığımız soruyu
//!   "dosyada artık açık değil" diye kapatırdı. Motor görünümü ve birleştirme muafiyeti `is_tbd_source` ile iki öneki de kapsar.
//! * Çift açılma yok: Python okuyucusunun gördüğü (`open_items`) kimlik burada açılmaz (Python sahibidir); proje için herhangi bir
//!   durumdaki (açık/cevaplanmış) `tbd-file:`/`tbd-fmt:` sorusu aynı kimliği KALICI olarak tüketir (cevaplanan yeniden açılmaz).
//!   Kimlik kanonu: Python `madde 22` = biçim `22`; `Q47`, `TBD#46` aynı.
//! * Açık `tbd-fmt:` sorusunun kimliği dosyada artık Strong-açık değilse ya da Python okuyucu aynı kimliği açtıysa motor cevabıyla
//!   kapanır (`CLOSED_ANSWER`); kapanan yeniden açılmaz.
//! * Sınır ([`PER_PROJECT_OPEN_FMT`]): proje başına açık `tbd-fmt:` sorusu en çok bu kadar (en büyük numara önce). Kalan Strong
//!   adaylar ([`WeakEntry::kind`] `strong-backlog`) listede bekler, yer açıldıkça sıraya girer. Hiçbir açılış bildirim üretmez
//!   (`notified_at = now`, Python dosya sorularıyla aynı), yani anahtar ilk açıldığında bile yüzlerce bildirim gitmez; ilk
//!   eşitleme de aynı sınırla koşar (proje başına en çok 3, toplam proje sayısı x 3).
use crate::mask::mask_credentials;
use crate::pyc;
use crate::store::Minted;
use crate::tbd::{self, CLOSED_ANSWER};
use crate::tbd_formats::{self, Ask, Shape};
use crate::types::Question;
use std::collections::BTreeSet;

/// Köprünün soru `source` öneki.
pub const FMT_SOURCE: &str = "tbd-fmt:";

/// Proje başına aynı anda açık `tbd-fmt:` sorusu sınırı (ilk eşitleme dahil).
pub const PER_PROJECT_OPEN_FMT: usize = 3;

const MAX_QUESTION_CHARS: usize = crate::consts_gen::P_MAX_QUESTION_CHARS as usize;
const MAX_DETAIL_CHARS: usize = crate::consts_gen::P_MAX_DETAIL_CHARS as usize;

/// `tbd-file:` ya da `tbd-fmt:` kaynaklı mı (motor görünümü, birleştirme muafiyeti).
pub fn is_tbd_source(source: &str) -> bool {
    source.starts_with(tbd::SOURCE_PREFIX) || source.starts_with(FMT_SOURCE)
}

/// Ayrı listeye yazılan kayıt: sahibe SORU DEĞİL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeakEntry {
    pub project: String,
    pub id: String,
    /// `weak`, `section` ya da `strong-backlog` (sınır yüzünden henüz soru açılmamış güçlü aday).
    pub kind: &'static str,
    /// `id`, `table`, `soru`
    pub shape: &'static str,
    pub title: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FmtSynced {
    pub added: usize,
    pub closed: usize,
    pub changed: bool,
    /// Sync'e giren projelerin yeni listesi (çağıran, bu projelerin eski kayıtlarını bununla DEĞİŞTİRİR).
    pub weak: Vec<WeakEntry>,
}

/// Python ref'i ya da biçim kimliğini kanona çevirir: `madde 22` -> `22`; baştaki sıfırlar atılır (biçim okuyucusu gibi).
pub fn canon(id: &str) -> String {
    let s = id.strip_prefix("madde ").unwrap_or(id);
    if s.bytes().all(|b| b.is_ascii_digit()) && !s.is_empty() {
        let t = s.trim_start_matches('0');
        return if t.is_empty() { "0".into() } else { t.into() };
    }
    s.to_string()
}

fn source_id(source: &str) -> Option<&str> {
    source.strip_prefix(tbd::SOURCE_PREFIX).or_else(|| source.strip_prefix(FMT_SOURCE))
}

fn shape_name(s: Shape) -> &'static str {
    match s {
        Shape::Id => "id",
        Shape::TableRow => "table",
        Shape::SoruBlock => "soru",
    }
}

/// Sayısal sıralama anahtarı (büyük numara önce); sayı olmayan kimlik sona, satır numarasıyla.
fn rank(id: &str, line: usize) -> (u8, usize, usize) {
    let digits: String = id.chars().filter(char::is_ascii_digit).collect();
    match digits.parse::<usize>() {
        Ok(n) => (0, usize::MAX - n, line),
        Err(_) => (1, 0, line),
    }
}

/// Anahtar açıkken `tbd::sync_apply`dan SONRA, aynı kilit altında, aynı soru listesiyle çağrılır. `docs` = `tbd::sync_docs` çıktısı.
pub fn sync_fmt(
    docs: &[(String, String)],
    questions: &mut Vec<Question>,
    now: f64,
    mint: &mut dyn FnMut() -> Minted,
) -> FmtSynced {
    let mut res = FmtSynced::default();
    for (name, text) in docs {
        let py_open: BTreeSet<String> = tbd::open_items(text)
            .map(|v| v.iter().map(|i| canon(&i.r#ref)).collect())
            .unwrap_or_default();
        let all = tbd_formats::parse(text);
        let mut strong: Vec<&tbd_formats::Item> = Vec::new();
        for it in all.iter().filter(|i| !i.closed) {
            match it.ask {
                Some(Ask::Strong) => strong.push(it),
                Some(a) => res.weak.push(WeakEntry {
                    project: name.clone(),
                    id: it.id.clone(),
                    kind: if a == Ask::Weak { "weak" } else { "section" },
                    shape: shape_name(it.shape),
                    title: it.title.clone(),
                    line: it.line,
                }),
                None => {}
            }
        }
        let strong_ids: BTreeSet<String> = strong.iter().map(|i| canon(&i.id)).collect();
        // bu projenin tüm dosya soruları (her iki önek, her durum) ve Python'un açık tuttukları
        let mine: Vec<usize> = (0..questions.len())
            .filter(|&k| questions.get(k).is_some_and(|q| &q.project == name && is_tbd_source(&q.source)))
            .collect();
        let known: BTreeSet<String> = mine
            .iter()
            .filter_map(|&k| questions.get(k))
            .filter_map(|q| source_id(&q.source).map(canon))
            .collect();
        let py_asked_open: BTreeSet<String> = mine
            .iter()
            .filter_map(|&k| questions.get(k))
            .filter(|q| q.status == "open" && q.source.starts_with(tbd::SOURCE_PREFIX))
            .filter_map(|q| source_id(&q.source).map(canon))
            .collect();
        let mut n_open = 0usize;
        for &k in &mine {
            let Some(q) = questions.get_mut(k) else { continue };
            if q.status != "open" || !q.source.starts_with(FMT_SOURCE) {
                continue;
            }
            let c = canon(source_id(&q.source).unwrap_or_default());
            if strong_ids.contains(&c) && !py_asked_open.contains(&c) {
                n_open += 1;
                continue;
            }
            q.status = "answered".into();
            q.answer = CLOSED_ANSWER.into();
            q.answered_by = "motor".into();
            q.answered_at = now;
            q.delivered_at = now;
            res.closed += 1;
            res.changed = true;
        }
        let mut fresh: Vec<&&tbd_formats::Item> = strong
            .iter()
            .filter(|i| {
                let c = canon(&i.id);
                !known.contains(&c) && !py_open.contains(&c)
            })
            .collect();
        fresh.sort_by_key(|i| rank(&i.id, i.line));
        let room = PER_PROJECT_OPEN_FMT.saturating_sub(n_open);
        for (n, it) in fresh.into_iter().enumerate() {
            if n >= room {
                res.weak.push(WeakEntry {
                    project: name.clone(),
                    id: it.id.clone(),
                    kind: "strong-backlog",
                    shape: shape_name(it.shape),
                    title: it.title.clone(),
                    line: it.line,
                });
                continue;
            }
            let flat = pyc::split_ws(it.body.trim_start_matches(['#', '-', ' '])).collect::<Vec<_>>().join(" ");
            let Minted { id, key } = mint();
            questions.push(Question {
                id,
                project: name.clone(),
                source: format!("{FMT_SOURCE}{}", it.id),
                created_at: now,
                notified_at: now,
                text: pyc::head(&mask_credentials(&format!("[TOBEDECIDED {}] {flat}", it.id)), MAX_QUESTION_CHARS).to_string(),
                detail: pyc::head(&mask_credentials(&it.body), MAX_DETAIL_CHARS).to_string(),
                key,
                ..Question::default()
            });
            res.added += 1;
            res.changed = true;
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minter() -> impl FnMut() -> Minted {
        let mut n = 0;
        move || {
            n += 1;
            Minted { id: format!("q{n}"), key: format!("k{n}") }
        }
    }

    fn doc(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()
    }

    // Python okuyucunun TANIMADIĞI ama biçim okuyucunun Strong saydığı madde: başlık `### 31)`
    const FMT_ONLY: &str = "### 31) Kota ne olsun?\nÖneri: A\n";
    // Python'un da gördüğü madde
    const BOTH: &str = "- Q47. Hangi tarih? Öneri: A.\n";

    #[test]
    fn canon_maps_python_refs() {
        assert_eq!(canon("madde 022"), "22");
        assert_eq!(canon("22"), "22");
        assert_eq!(canon("Q47"), "Q47");
        assert_eq!(canon("TBD#7"), "TBD#7");
    }

    #[test]
    fn only_strong_becomes_a_question_weak_goes_to_list() {
        let t = format!("{FMT_ONLY}\n### 32) Belki?\nBu olabilir mi?\n");
        let d = doc(&[("p", &t)]);
        let mut qs = Vec::new();
        let r = sync_fmt(&d, &mut qs, 10.0, &mut minter());
        assert_eq!((r.added, qs.len()), (1, 1));
        assert_eq!(qs[0].source, "tbd-fmt:31");
        assert_eq!(qs[0].notified_at, 10.0, "bildirimsiz");
        assert!(r.weak.iter().any(|w| w.id == "32" && w.kind == "weak"), "{:?}", r.weak);
        assert!(!r.weak.iter().any(|w| w.id == "31"));
    }

    #[test]
    fn same_item_is_never_opened_by_both_readers() {
        let d = doc(&[("p", BOTH)]);
        let mut qs = Vec::new();
        // Python önce açar
        let mut m = minter();
        let py = tbd::sync_apply(&d, &mut qs, 1.0, &mut m).unwrap();
        assert_eq!(py.added, 1);
        let r = sync_fmt(&d, &mut qs, 1.0, &mut m);
        assert_eq!((r.added, qs.len()), (0, 1), "çift açılmadı");
        // anahtar sonradan açıldığında da (Python'un sorusu zaten var), tekrar sync'te
        let r = sync_fmt(&d, &mut qs, 2.0, &mut m);
        assert_eq!((r.added, qs.len()), (0, 1));
        // Python sync tbd-fmt'e dokunmaz
        let mut qs2 = Vec::new();
        let d2 = doc(&[("p", &format!("{BOTH}{FMT_ONLY}"))]);
        let mut m = minter();
        sync_fmt(&d2, &mut qs2, 1.0, &mut m);
        let before = qs2.clone();
        tbd::sync_apply(&d2, &mut qs2, 2.0, &mut m).unwrap();
        let fmt_after: Vec<_> = qs2.iter().filter(|q| q.source.starts_with(FMT_SOURCE)).cloned().collect();
        let fmt_before: Vec<_> = before.iter().filter(|q| q.source.starts_with(FMT_SOURCE)).cloned().collect();
        assert_eq!(fmt_before, fmt_after, "Python tbd-fmt sorusunu kapatmadı");
    }

    #[test]
    fn answered_question_is_not_reopened() {
        let d = doc(&[("p", FMT_ONLY)]);
        let mut qs = Vec::new();
        let mut m = minter();
        sync_fmt(&d, &mut qs, 1.0, &mut m);
        assert_eq!(qs.len(), 1);
        qs[0].status = "answered".into();
        qs[0].answer = "A".into();
        qs[0].answered_by = "owner_cli".into();
        for t in [2.0, 3.0] {
            let r = sync_fmt(&d, &mut qs, t, &mut m);
            assert_eq!((r.added, r.closed, qs.len()), (0, 0, 1));
        }
        assert_eq!(qs[0].answer, "A", "sahip cevabı ezilmedi");
    }

    #[test]
    fn closed_in_file_closes_open_question() {
        let mut qs = Vec::new();
        let mut m = minter();
        sync_fmt(&doc(&[("p", FMT_ONLY)]), &mut qs, 1.0, &mut m);
        let r = sync_fmt(&doc(&[("p", "### 31) Kota ne olsun? KAPANDI\nÖneri: A\n")]), &mut qs, 2.0, &mut m);
        assert_eq!((r.closed, qs[0].status.as_str(), qs[0].answered_by.as_str()), (1, "answered", "motor"));
        // yeniden Strong olsa bile yeniden açılmaz
        let r = sync_fmt(&doc(&[("p", FMT_ONLY)]), &mut qs, 3.0, &mut m);
        assert_eq!((r.added, qs.len()), (0, 1));
    }

    #[test]
    fn first_sync_is_capped_per_project_rest_is_backlog() {
        let mut t = String::new();
        for n in 1..=10 {
            t.push_str(&format!("### {n}) Soru {n}?\nÖneri: A\n"));
        }
        let mut qs = Vec::new();
        let mut m = minter();
        let r = sync_fmt(&doc(&[("p", &t)]), &mut qs, 1.0, &mut m);
        assert_eq!(r.added, PER_PROJECT_OPEN_FMT);
        let srcs: Vec<&str> = qs.iter().map(|q| q.source.as_str()).collect();
        assert_eq!(srcs, ["tbd-fmt:10", "tbd-fmt:9", "tbd-fmt:8"], "en büyük numara önce");
        assert!(qs.iter().all(|q| q.notified_at == 1.0), "bildirim yok");
        assert_eq!(r.weak.iter().filter(|w| w.kind == "strong-backlog").count(), 7);
        // ikinci koşu aynı (kararlı)
        let r2 = sync_fmt(&doc(&[("p", &t)]), &mut qs, 2.0, &mut m);
        assert_eq!((r2.added, r2.closed, qs.len()), (0, 0, 3));
        // biri cevaplanınca sıradaki girer
        qs[0].status = "answered".into();
        let r3 = sync_fmt(&doc(&[("p", &t)]), &mut qs, 3.0, &mut m);
        assert_eq!((r3.added, qs.last().map(|q| q.source.as_str())), (1, Some("tbd-fmt:7")));
    }

    #[test]
    fn python_taking_over_closes_the_fmt_duplicate() {
        let mut qs = vec![Question {
            id: "q1".into(),
            project: "p".into(),
            source: "tbd-fmt:Q47".into(),
            ..Question::default()
        }];
        qs[0].status = "open".into();
        qs.push(Question { id: "q2".into(), project: "p".into(), source: "tbd-file:Q47".into(), status: "open".into(), ..Question::default() });
        let r = sync_fmt(&doc(&[("p", BOTH)]), &mut qs, 5.0, &mut minter());
        assert_eq!((r.closed, qs[0].status.as_str(), qs[1].status.as_str()), (1, "answered", "open"));
    }

    #[test]
    fn line_shift_of_derived_ids_does_not_reopen() {
        let a = "- **Kota 95 mi 80 mi olsun?** Öneri: 95\n";
        let mut qs = Vec::new();
        let mut m = minter();
        sync_fmt(&doc(&[("p", a)]), &mut qs, 1.0, &mut m);
        assert_eq!(qs.len(), 1);
        qs[0].status = "answered".into();
        let shifted = format!("# başlık\n\nara\n\n{a}");
        let r = sync_fmt(&doc(&[("p", &shifted)]), &mut qs, 2.0, &mut m);
        assert_eq!((r.added, qs.len()), (0, 1), "satır kayınca aynı soru yeniden açılmadı");
    }
}
