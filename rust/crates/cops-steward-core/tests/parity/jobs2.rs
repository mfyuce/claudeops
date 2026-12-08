//! C8a jobs2 paritesi: `fixtures/c8a/steward_jobs.*.jsonl.gz` (`parity/c8a_jobs2.py` GERÇEK Python'dan üretir: elle
//! kenar durumları, `test_steward_jobs`/`test_steward_job_gate_and_qcap` sahneleri, tohumlu rastgele sahneler).
//! `steward_jobs._seq_ratio` modül işlevi değil: `difflib.SequenceMatcher.ratio` yardımcısının paritesi.
use crate::harness::{run_c8a, Case};
use crate::nowork::outcome;
use cops_steward_core::jobs2::*;
use cops_steward_core::{pyc, pylib};
use serde_json::{json, Map, Value};

type Doc = Map<String, Value>;

/// Python'da `None` olabilen metin argümanı (`x or ""`).
fn text(c: &Case, name: &str) -> String {
    c.opt::<String>(name).unwrap_or_default()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("onaltılık")).collect()
}

/// Derin sonuç (üretici `DEEP_RET`ten derin iç içe değeri `serde_json` satır okumasının 128 kat sınırı yüzünden
/// `{"__deep__": json.dumps(ret, ensure_ascii=False)}` yazar): Rust sonucu aynı biçimde metne çevrilip karşılaştırılır
/// (anahtar sırası, sayı biçimi ve içerik birebir; `Map` eşitliği sırayı saymadığından metin daha sıkı).
fn deep(c: &Case, v: Value) -> Value {
    match c.ret.get("__deep__") {
        Some(_) => json!({"__deep__": pyc::json_dumps(&v)}),
        None => v,
    }
}

/// py: steward_jobs.validate_url
#[test]
fn validate_url_vectors() {
    run_c8a("steward_jobs.validate_url", |c| outcome(c, validate_url(&text(c, "url")), |u| json!(u)));
}

/// py: steward_jobs._safe_filename
#[test]
fn safe_filename_vectors() {
    run_c8a("steward_jobs._safe_filename", |c| json!(safe_filename(&text(c, "name"))));
}

/// py: steward_jobs._parse_json
#[test]
fn parse_json_vectors() {
    run_c8a("steward_jobs._parse_json", |c| outcome(c, parse_json(&unhex(&c.str("raw"))), |v| deep(c, v)));
}

/// py: steward_jobs.make_idempotency_key
#[test]
fn make_idempotency_key_vectors() {
    run_c8a("steward_jobs.make_idempotency_key", |c| {
        let (params, shas): (Value, Vec<String>) = (c.arg("params"), c.arg("file_shas"));
        let (sid, project, kind) = (c.str("sid"), c.str("project"), c.str("kind"));
        json!(make_idempotency_key(&sid, &project, &kind, &params, &text(c, "spec_text"), &shas))
    });
}

/// py: steward_jobs.parse_auto_request
#[test]
fn parse_auto_request_vectors() {
    run_c8a("steward_jobs.parse_auto_request", |c| {
        let given: Option<Vec<String>> = c.opt("auto_kinds");
        let kinds: Vec<&str> = match &given {
            Some(k) => k.iter().map(String::as_str).collect(),
            None => JOB_AUTO_KINDS.to_vec(),
        };
        outcome(c, parse_auto_request(&text(c, "body"), &kinds), |r| deep(c, json!(r)))
    });
}

/// py: steward_jobs.sql_from_file_text
#[test]
fn sql_from_file_text_vectors() {
    run_c8a("steward_jobs.sql_from_file_text", |c| json!(sql_from_file_text(&text(c, "text"), c.or("limit", 65536))));
}

/// py: steward_jobs.parse_kinds
#[test]
fn parse_kinds_vectors() {
    run_c8a("steward_jobs.parse_kinds", |c| json!(parse_kinds(&c.arg::<Value>("body"))));
}

/// py: steward_jobs.closest_kinds
#[test]
fn closest_kinds_vectors() {
    run_c8a("steward_jobs.closest_kinds", |c| {
        let names: Vec<Value> = c.arg("names");
        json!(closest_kinds(&text(c, "kind"), &names, c.or("n", 3)))
    });
}

/// py: steward_jobs.file_rule_text
#[test]
fn file_rule_text_vectors() {
    run_c8a("steward_jobs.file_rule_text", |c| json!(file_rule_text(c.or("max_files", 50))));
}

/// py: steward_jobs.format_kinds
#[test]
fn format_kinds_vectors() {
    run_c8a("steward_jobs.format_kinds", |c| {
        let rows: Vec<Doc> = c.arg("rows");
        outcome(c, format_kinds(&c.str("service"), &rows, &text(c, "kind")), |t| json!(t))
    });
}

/// `difflib.SequenceMatcher(None, a, b).ratio()` (`closest_kinds`in sıralama anahtarı; autojunk dahil).
#[test]
fn seq_ratio_vectors() {
    run_c8a("steward_jobs._seq_ratio", |c| {
        let (a, b): (String, String) = (c.arg("a"), c.arg("b"));
        json!(pylib::seq_ratio(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>()))
    });
}

/// `urllib.parse.urlsplit(url)` (`validate_url`in ayrıştırıcısı): beş parça ya da `ValueError`. `validate_url` şemayı
/// http/https diye süzdüğünden ayrıştırıcı farkları (ör. rakamla başlayan şema) yalnız burada görünür.
#[test]
fn urlsplit_vectors() {
    run_c8a("steward_jobs._urlsplit", |c| {
        outcome(c, pylib::urlsplit(&c.str("url")), |u| json!([u.scheme, u.netloc, u.path, u.query, u.fragment]))
    });
}

/// py: steward_jobs.JOB_AUTO_KINDS, steward_jobs.KINDS_HINT, steward_jobs._SQL_FENCE_RE, steward_jobs._SQL_START_RE
#[test]
fn jobs2_constants_match_python() {
    run_c8a("steward_jobs.consts2", |_| {
        json!({
            "JOB_AUTO_KINDS": JOB_AUTO_KINDS, "KINDS_HINT": KINDS_HINT, "_SQL_FENCE_RE": SQL_FENCE_RE,
            "_SQL_START_RE": SQL_START_RE, "flags": [[true, true], [true, false]], "sql_file": SQL_FILE_RE,
            "file_token": FILE_TOKEN_RE, "unsafe_filename": UNSAFE_FILENAME_RE,
            "nfkc_delims": pylib::NFKC_URL_DELIMS,
            "urlsplit": {
                "variant": pylib::URLSPLIT_VARIANT, "c0_strip": true,
                "scheme_first_alpha": pylib::URLSPLIT_SCHEME_FIRST_ALPHA
            },
            "int_max_str_digits": pylib::INT_MAX_STR_DIGITS
        })
    });
}
