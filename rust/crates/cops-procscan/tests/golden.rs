//! Python altın vektörleri (`parity/gen_golden.py` üretir, `tests/golden/`): aynı girdi, aynı çıktı.

use cops_procscan::discovery::fallback_name;
use cops_procscan::mirrors::spec_from_cmdline;
use cops_procscan::needs_ho::{committed_after, handover_done, has_real_user_turn, rfh_marker_in};
use cops_procscan::providers::{AgyState, Cli};
use cops_procscan::session::base_name;
use cops_procscan::transcript::encode_cwd;
use cops_procscan::usage::{fmt_tokens, UsageReader};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

static GOLDEN: LazyLock<Value> = LazyLock::new(|| {
    let raw = std::fs::read_to_string(dir().join("python.json")).expect("altın dosya yok: parity/gen_golden.py");
    serde_json::from_str(&raw).unwrap()
});

fn table(path: &[&str]) -> &'static Vec<Value> {
    let mut v = &*GOLDEN;
    for k in path {
        v = &v[*k];
    }
    v.as_array().unwrap_or_else(|| panic!("{path:?} dizi değil"))
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

/// BİLİNEN sapmalar (docs/rs-proc.md "Python'dan bilinen sapmalar" 4): serde `NaN`/`Infinity` satırını reddeder,
/// Python kabul eder. claude transkriptlerini Node `JSON.stringify` yazar, bu belirteçleri hiç üretmez.
const KNOWN: &[&str] = &["nan_line.handover_done"];

/// Uyuşmazlıkları tek seferde gösterir; bilinen sapma uyuşmazlık sayılmaz ama KAYBOLURSA test bunu da söyler.
fn check(name: &str, bad: Vec<String>) {
    let (known, bad): (Vec<_>, Vec<_>) = bad.into_iter().partition(|b| KNOWN.iter().any(|k| b.starts_with(k)));
    assert!(bad.is_empty(), "{name}: {} uyuşmazlık:\n{}", bad.len(), bad.join("\n"));
    if name == "transcripts" {
        assert_eq!(known.len(), KNOWN.len(), "bilinen sapma listesi bayat: {known:?}");
    }
}

#[test]
fn rfh_marker() {
    let bad = table(&["rfh"])
        .iter()
        .filter(|c| rfh_marker_in(s(&c[0])) != c[1].as_bool().unwrap())
        .map(|c| format!("{:?} python={}", c[0], c[1]))
        .collect();
    check("rfh", bad);
}

#[test]
fn names_paths_and_token_format() {
    let mut bad = Vec::new();
    for c in table(&["names", "base"]) {
        if base_name(s(&c[0])) != s(&c[1]) {
            bad.push(format!("base {:?} python={:?} rust={:?}", c[0], c[1], base_name(s(&c[0]))));
        }
    }
    for c in table(&["names", "fallback_name"]) {
        let got = fallback_name(s(&c[0]), s(&c[1]), c[2].as_u64().unwrap() as u32);
        if got != s(&c[3]) {
            bad.push(format!("fallback {c:?} rust={got:?}"));
        }
    }
    for c in table(&["names", "encode_cwd"]) {
        if encode_cwd(s(&c[0])) != s(&c[1]) {
            bad.push(format!("encode {c:?} rust={:?}", encode_cwd(s(&c[0]))));
        }
    }
    for c in table(&["names", "fmt_tokens"]) {
        let got = fmt_tokens(c[0].as_u64().unwrap());
        if got != s(&c[1]) {
            bad.push(format!("fmt {c:?} rust={got:?}"));
        }
    }
    check("names", bad);
}

#[test]
fn committed_after_iso_rules() {
    let bad = table(&["committed_after"])
        .iter()
        .filter(|c| committed_after(s(&c[0]), s(&c[1]).trim()) != c[2].as_bool().unwrap())
        .map(|c| format!("{:?} > {:?} python={}", c[0], c[1], c[2]))
        .collect();
    check("committed_after", bad);
}

#[test]
fn provider_detect_and_info() {
    let mut bad = Vec::new();
    for c in table(&["providers", "detect_info"]) {
        let cmd: Vec<String> = c[0].as_array().unwrap().iter().map(|a| s(a).to_owned()).collect();
        let cli = Cli::detect(&cmd);
        let got_cli = cli.map(Cli::as_str);
        let got_info = cli.map(|cli| {
            let i = cli.extract_info(&cmd, "", "", &mut AgyState::default());
            json!({"sid": i.sid, "model": i.model, "permission_mode": i.permission_mode, "effort": i.effort})
        });
        if got_cli != c[1].as_str() || got_info.as_ref().unwrap_or(&Value::Null) != &c[2] {
            bad.push(format!(
                "{:?}\n  python={} {}\n  rust={got_cli:?} {got_info:?}",
                c[0], c[1], c[2]
            ));
        }
    }
    for c in table(&["providers", "mirror_spec"]) {
        let cmd: Vec<String> = c[0].as_array().unwrap().iter().map(|a| s(a).to_owned()).collect();
        let got = spec_from_cmdline(&cmd);
        if got.as_deref() != c[1].as_str() {
            bad.push(format!("spec {:?} python={} rust={got:?}", c[0], c[1]));
        }
    }
    check("providers", bad);
}

#[test]
fn transcripts_needs_ho() {
    let mut bad = Vec::new();
    let cases = GOLDEN["transcripts"].as_object().unwrap();
    for (name, want) in cases {
        let p = dir().join("transcripts").join(format!("{name}.jsonl"));
        // TBD#365: Python artık istisna fırlatmaz; altında `{"error": ...}` kalırsa uyuşmazlık sayılır
        for (fname, got) in [
            ("has_real_user_turn", json!(has_real_user_turn(&p).value)),
            ("handover_done", json!(handover_done(&p).value)),
        ] {
            if got != want[fname] {
                bad.push(format!("{name}.{fname} python={} rust={got}", want[fname]));
            }
        }
    }
    check("transcripts", bad);
}

/// Usage'ta BİLİNEN sapmalar (Python hatası/özelliği, Rust kasıtlı farklı; docs/rs-proc.md "Python'dan bilinen sapmalar"):
/// - `deep_nesting`: Python `json.loads` çok derin satırda `RecursionError` fırlatır (yakalanmaz) ve TÜM kullanım `None` olur; Rust o satırı
///   atlar, toplamı verir.
/// - `glob_brackets[1]`: Python alt ajanları `glob.glob(<yol>/subagents/agent-*.jsonl)` ile bulur, yoldaki `[`/`*`/`?` glob özel karakteri
///   sayılır (yol `[1]` -> `1` karakter sınıfı, alt ajan bulunmaz); Rust dizini doğrudan okur. Gerçek transkript yolu (`-` kodlu cwd + uuid)
///   bu karakterleri taşımaz.
/// - `overflow_u64`: toplam u64'ü aşarsa Rust `u64::MAX`ta doyar (`saturating_add`), Python sınırsız tam sayı toplar. Gerçek sayaç < 1e15.
/// - `json_nonfinite`: serde `NaN`/`Infinity`/aralık dışı `1e400` belirtecini reddeder (satır atlanır, `needs_ho` sapma 4 ile aynı); Python
///   kabul edip alanı 0 sayar. claude transkriptlerini Node `JSON.stringify` yazar, bu belirteçleri hiç üretmez.
const KNOWN_USAGE: &[&str] = &["deep_nesting", "glob_brackets[1]", "overflow_u64", "json_nonfinite"];

#[test]
fn usage_totals_two_calls() {
    let mut bad = Vec::new();
    for (name, want) in GOLDEN["usage"].as_object().unwrap() {
        let file = GOLDEN["usage_main"][name].as_str().unwrap_or("s.jsonl");
        let main = dir().join("usage").join(name).join(file);
        let mut r = UsageReader::default();
        let got = [json!(r.usage_for_path(&main)), json!(r.usage_for_path(&main))];
        for (i, g) in got.iter().enumerate() {
            if g != &want[i] {
                bad.push(format!("{name} çağrı {}: python={} rust={g}", i + 1, want[i]));
            }
        }
    }
    let (known, bad): (Vec<_>, Vec<_>) = bad
        .into_iter()
        .partition(|b| KNOWN_USAGE.iter().any(|k| b.starts_with(&format!("{k} "))));
    assert!(bad.is_empty(), "usage: {} uyuşmazlık:\n{}", bad.len(), bad.join("\n"));
    for k in KNOWN_USAGE {
        assert!(
            known.iter().any(|b| b.starts_with(&format!("{k} "))),
            "bilinen sapma bayat (artık aynı): {k}"
        );
    }
}

fn b64(s: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(s).unwrap()
}

/// Altın adım listesini geçici dizinde yeniden uygular, her `call`da Rust çıktısını döndürür (`strip`: `skipped_rows` çıkar).
fn replay(steps: &[Value], strip: bool) -> Vec<Value> {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let main = tmp.path().join("s.jsonl");
    let sub = tmp.path().join("s").join("subagents");
    let path = |f: &str| if f == "main" { main.clone() } else { sub.join(f) };
    let mut r = UsageReader::default();
    let mut out = Vec::new();
    for st in steps {
        if let Some(f) = st.get("w").and_then(Value::as_str) {
            let p = path(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b64(s(&st["b"]))).unwrap();
        } else if let Some(f) = st.get("a").and_then(Value::as_str) {
            let p = path(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&p)
                .unwrap()
                .write_all(&b64(s(&st["b"])))
                .unwrap();
        } else if let Some(f) = st.get("t").and_then(Value::as_str) {
            std::fs::OpenOptions::new()
                .write(true)
                .open(path(f))
                .unwrap()
                .set_len(st["n"].as_u64().unwrap())
                .unwrap();
        } else if let Some(f) = st.get("rm").and_then(Value::as_str) {
            std::fs::remove_file(path(f)).unwrap();
        } else if st.get("call").is_some() {
            let mut v = json!(r.usage_for_path(&main));
            if strip {
                if let Some(o) = v.as_object_mut() {
                    o.remove("skipped_rows");
                }
            }
            out.push(v);
        }
    }
    out
}

/// Artımlı okuma: ekleme, yarım satır tamamlanması, kısalma/yeniden başlama, aynı boyutta değişiklik, silinip geri gelme, alt ajan
/// ekleme/silme/kısaltma. Python `_update_file` ile aynı sonuç dizisi (yalnız tam çağrı çıktıları; `skipped_rows` hariç).
#[test]
fn usage_incremental_matches_python() {
    let mut bad = Vec::new();
    for (name, sc) in GOLDEN["usage_incr"].as_object().unwrap() {
        let got = replay(sc["steps"].as_array().unwrap(), true);
        let want = sc["results"].as_array().unwrap();
        if &got != want {
            bad.push(format!("{name}: python={} rust={}", json!(want), json!(got)));
        }
    }
    check("usage_incr", bad);
}

/// Satır sınırı: Python `_MAX_LINE_BYTES`/`_SKIP_CHUNK` küçük yamayla, Rust `set_test_max_line` ile aynı sınırla.
#[test]
fn usage_line_bounds_match_python() {
    let mut bad = Vec::new();
    for (name, sc) in GOLDEN["usage_bounds"].as_object().unwrap() {
        cops_procscan::transcript::set_test_max_line(Some(sc["limit"].as_u64().unwrap() as usize));
        let got = replay(sc["steps"].as_array().unwrap(), false);
        cops_procscan::transcript::set_test_max_line(None);
        let want = sc["results"].as_array().unwrap();
        if &got != want {
            bad.push(format!("{name}: python={} rust={}", json!(want), json!(got)));
        }
    }
    check("usage_bounds", bad);
}
