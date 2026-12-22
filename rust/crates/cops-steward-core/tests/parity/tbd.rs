//! C8a tbd paritesi: `fixtures/c8a/tbd_questions.*.jsonl.gz` (`parity/c8a_tbd.py` GERÇEK Python'dan üretir: elle kenar
//! durumları, `test_steward_tbd_file_questions` sahneleri, tohumlu rastgele belgeler ve GERÇEK soru deposuyla turdan
//! tura taşınan `sync` zincirleri). `sync` vektöründe yeni kimlikler `<önek>_<n>`, anahtarlar `key_<sid>_<n>` (üretici
//! `_new_id`/`_unique_question_key`i bu sayaçla değiştirir; `mint_from` ilk `n`).
use crate::harness::{run_c8a, Case};
use crate::nowork::outcome;
use cops_steward_core::store::Minted;
use cops_steward_core::tbd::*;
use cops_steward_core::types::Question;
use serde_json::{json, Map, Value};
use std::cell::Cell;

/// Python'da `None` olabilen metin (`text or ""`).
fn text(c: &Case, name: &str) -> String {
    c.opt::<String>(name).unwrap_or_default()
}

/// py: tbd_questions.SOURCE_PREFIX, tbd_questions.PER_PROJECT_OPEN, tbd_questions.CLOSED_ANSWER, tbd_questions._STARTS, tbd_questions._CLOSED_RE, tbd_questions._ASKS_RE
#[test]
fn tbd_constants_match_python() {
    run_c8a("tbd_questions.consts", |_| {
        json!({
            "SOURCE_PREFIX": SOURCE_PREFIX, "PER_PROJECT_OPEN": PER_PROJECT_OPEN, "CLOSED_ANSWER": CLOSED_ANSWER,
            "STARTS": STARTS, "CLOSED_RE": CLOSED_RE, "ASKS_RE": ASKS_RE,
            // derlenmiş desenlerin bayrakları: yalnız `re.UNICODE` (32); `re.I` yalnız `_mentions`in madde deseninde
            "flags": [32]
        })
    });
}

/// py: tbd_questions._blocks
#[test]
fn p_blocks_vectors() {
    run_c8a("tbd_questions._blocks", |c| {
        let lines: Vec<String> = c.arg("lines");
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        json!(blocks(&lines))
    });
}

/// py: tbd_questions._mentions
#[test]
fn p_mentions_vectors() {
    run_c8a("tbd_questions._mentions", |c| json!(mentions(&c.str("ref"))));
}

/// py: tbd_questions.open_items, tbd_questions.Item
#[test]
fn open_items_vectors() {
    run_c8a("tbd_questions.open_items", |c| {
        outcome(c, open_items(&text(c, "text")), |items| {
            json!(items.iter().map(|it| json!([it.r#ref, it.text, it.detail, it.number])).collect::<Vec<_>>())
        })
    });
}

/// py: tbd_questions.is_tbd_file
#[test]
fn is_tbd_file_vectors() {
    run_c8a("tbd_questions.is_tbd_file", |c| json!(is_tbd_file(&c.arg::<Question>("q"))));
}

/// py: tbd_questions.engine_view
#[test]
fn engine_view_vectors() {
    run_c8a("tbd_questions.engine_view", |c| {
        let questions: Vec<Question> = c.arg("questions");
        json!(engine_view(&questions))
    });
}

/// `sync` iki adımda: kilitten önce `sync_docs` (ilk okuma), boş değilse kilit altında `sync_apply` (ikinci okuma; üretici
/// iki okuma arasında depoya yazmaz). Python dönüşü `{"added": n, "saved": kaydedilen liste ya da null}`.
///
/// py: tbd_questions.sync
#[test]
fn sync_vectors() {
    run_c8a("tbd_questions.sync", |c| {
        let projects: Vec<String> = c.arg("projects");
        let docs: Map<String, Value> = c.arg("docs");
        let read = |n: &str| docs.get(n).and_then(Value::as_str).unwrap_or_default().to_string();
        let mut questions: Vec<Question> = c.arg("questions");
        let (found, shared) = split_docs(&projects, &read, &questions);
        if found.is_empty() {
            return json!({"added": 0, "saved": null});
        }
        let sid = c.str("sid");
        let n = Cell::new(c.arg::<u64>("mint_from"));
        let mut mint = || {
            let k = n.replace(n.get() + 1);
            Minted { id: format!("q_{k}"), key: format!("key_{sid}_{k}") }
        };
        let got = sync_apply(&found, &mut questions, c.now, &mut mint).and_then(|mut s| {
            s.changed |= close_shared(&shared, &mut questions, c.now)?;
            Ok(s)
        });
        outcome(c, got, |s| json!({"added": s.added, "saved": if s.changed { json!(questions) } else { Value::Null }}))
    });
}

/// Python ile aynı kalıplar: `test_steward_tbd_file_questions.Parse` belgeleri (elle, vektörlerden bağımsız).
#[test]
fn python_test_documents() {
    let refs = |t: &str| open_items(t).map(|v| v.into_iter().map(|i| i.r#ref).collect::<Vec<_>>());
    let kultur = "# TOBEDECIDED\n\n## Raised\n- Q19. **A5 R7:** Keep minus 1 / restore. Recommend: keep.\n\
                  - Q25. **A5 robustness:** fix? Öneri: evet.\n- Q16. DECIDED 2026-11-27: sheet written. Enter 100?\n\
                  - Q37. **Final 1900004115 (öneri 149):** (a) olduğu gibi (b) düşür. Öneri: a.\n\n\
                  ## Bağlanamayan sahip cevapları (TBD maddesi bulunamadı)\n\
                  - Sahip cevabı (2026-12-05, değnekçi) [q1] (soru: Q25. A5 dayanıklılık): evet\n";
    assert_eq!(refs(kultur), Ok(vec!["Q19".to_string(), "Q37".to_string()]));
    let faiz = "## #5 Bot kontrolü\nCevaplandı (29 Kas). Öneri: (a).\n\n## #46 12. bölüme\nSeçenekler. Öneri: (a).\n";
    assert_eq!(refs(faiz), Ok(vec!["TBD#46".to_string()]));
    assert_eq!(refs(&format!("{faiz}\n## #47 not\nTBD#46 KAPANDI: eklendi.\n")), Ok(vec![]));
    assert_eq!(refs("- Q1. only a question?\n"), Ok(vec![]));
}
