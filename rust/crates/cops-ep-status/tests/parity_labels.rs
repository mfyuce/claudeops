//! `labels.py` okuma yolu <-> `cops_ep_status::{label_key, attach_labels, label_assignments, label_definitions}`: her
//! `labels.json` varyantı için GERÇEK `claudeops.labels` (`attach`, `definitions`, `assignments`) geçici `CLAUDEOPS_DIR`de
//! koşar; Rust aynı dosyayı okur, çıktı `json.dumps` biçiminde bayt bayt eşit olmalı.
//!
//! Bağlam: `label_key` / `attach_labels` `GET /api/status` satır zenginleştirmesinde kullanılır (yerel satırlar: `ad` +
//! `blueprint` -> `labels`, `label_key`); `label_assignments`/`label_definitions` aynı yanıtın `label_assign`/`label_defs`
//! alanlarıdır. (`cops-cli::label_cmd::key_for` ayrı bağlam: `cops label NAME`, blueprint yok; bkz. `cops-cli/tests/label_names_parity.rs`.)
//! Python `attach(rows, key_of=...)` parametresini hiçbir çağıran kullanmaz; Rust karşılığı yok.
mod common;
#[path = "../../cops-ep-registry/tests/common/label_vectors.rs"]
mod label_vectors;
use common::Env;
use cops_ep_state::pyjson;
use cops_ep_status::{attach_labels, label_assignments, label_definitions, label_key};
use cops_state::{Backend, Json};

const PY: &str = "from claudeops import labels as L
rows = json.loads(sys.stdin.read())
out = []
for r in rows:
    r = json.loads(json.dumps(r))
    try:
        L.attach([r])
        out.append(r)
    except Exception as e:
        out.append({'__exc__': type(e).__name__})
print(json.dumps({'defs': L.definitions(), 'assign': L.assignments(), 'rows': out}))";

/// Satır vektörleri (JSON metni). `exc`: Python istisna verir (Rust'ta tanımsız, karşılaştırılmaz, sayılır).
fn rows() -> Vec<&'static str> {
    vec![
        r##"{"name": "ae20261101"}"##,
        r##"{"name": "ae20261101_1", "blueprint": "bp"}"##,
        r##"{"name": "ae20261101", "blueprint": ""}"##,
        r##"{"name": "ae20261101", "blueprint": null}"##,
        r##"{"name": "alfa"}"##,
        r##"{"blueprint": "bp"}"##,
        r##"{}"##,
        r##"{"name": null}"##,
        r##"{"name": ""}"##,
        r##"{"name": "20261101"}"##,
        r##"{"name": "Ae20261101"}"##,
        "{\"name\": \"ae20261101\\n\"}",
        "{\"name\": \"ae\u{0662}\u{0660}\u{0662}\u{0666}\u{0661}\u{0661}\u{0660}\u{0661}\"}",
        r##"{"name": "ü"}"##,
        r##"{"name": "x", "blueprint": "ü"}"##,
        r##"{"name": "proj", "extra": 1, "labels": ["old"], "label_key": "old", "z": null}"##,
        r##"{"name": "a", "blueprint": 5}"##,
        r##"{"name": "a", "blueprint": 0}"##,
        r##"{"name": "a", "blueprint": true}"##,
        r##"{"name": "ae20261101", "blueprint": false}"##,
        r##"{"name": "ae20261101", "blueprint": 1.5}"##,
        r##"{"name": "a", "blueprint": {}}"##,
        r##"{"name": "a", "blueprint": []}"##,
        r##"{"name": "a", "blueprint": ["bp"]}"##,
        r##"{"name": 5}"##,
        r##"{"name": ["x"]}"##,
        r##"{"name": 0}"##,
        r##"{"name": false}"##,
        r##"{"name": "bp"}"##,
        r##"{"name": "ae20261101", "blueprint": "ae"}"##,
        r##"{"name": "ae20261101", "blueprint": " "}"##,
        r##"{"name": "ae20261101", "blueprint": "stuck"}"##,
        r##"{"name": "mixed", "blueprint": "ae20261101"}"##,
        r##"{"name": "ae20261101\u0000"}"##,
        r##"{"name": "periodic20261101_x"}"##,
        r##"{"name": "dup", "blueprint": "dup"}"##,
    ]
}

fn ae_assign() -> &'static str {
    r##""ae": ["stuck", "x"], "bp": ["periodic"], "alfa": ["l1", "l2"], "ae20261101": ["needs-review"], "20261101": ["a"], "Ae20261101": ["b"], "proj": ["p"], "ü": ["u"], "stuck": ["s"], "a": ["short"], "periodic": ["pp"], "dup": ["d"], " ": ["sp"], "5": ["five"]"##
}

/// (açıklama, dosya baytları; `None` = dosya yok).
fn variants() -> Vec<(&'static str, Option<Vec<u8>>)> {
    let long = "ş".repeat(250);
    let name33 = "a".repeat(33);
    let name32 = "a".repeat(32);
    let text = |s: String| Some(s.into_bytes());
    let base = format!(
        r##"{{"version": 1, "defs": {{}}, "assign": {{{}}}}}"##,
        ae_assign()
    );
    vec![
        ("dosya yok", None),
        ("bos dosya", text(String::new())),
        ("yarim json", text("{yarim".into())),
        ("liste kok", text("[]".into())),
        ("dize kok", text("\"x\"".into())),
        ("null kok", text("null".into())),
        ("sayi kok", text("3".into())),
        ("assign sayi", text(r##"{"assign": 3}"##.into())),
        ("assign liste", text(r##"{"assign": []}"##.into())),
        ("assign null", text(r##"{"assign": null}"##.into())),
        ("defs liste + assign sayi", text(r##"{"defs": [], "assign": 3}"##.into())),
        ("gecerli", text(base.clone())),
        (
            "liste olmayan degerler",
            text(r##"{"assign": {"ae": "stuck", "bp": {"a": 1}, "alfa": 5, "proj": null, "x": ["stuck"], "ü": true}}"##.into()),
        ),
        (
            "gecersiz etiketler suzulur",
            text(format!(
                r##"{{"assign": {{"ae": ["stuck", 5, null, "Bad", "a b", "ok", ["x"], {{"a": 1}}, true, "", "{name33}", "y\n", "{name32}", 1.5, "stuck"]}}}}"##
            )),
        ),
        ("hepsi gecersiz dusurulur", text(r##"{"assign": {"ae": ["Bad", 5], "bp": ["ok"]}}"##.into())),
        ("bos liste dusurulur", text(r##"{"assign": {"ae": [], "bp": ["ok"]}}"##.into())),
        ("bos anahtar", text(r##"{"assign": {"": ["stuck"], "ae": ["a"]}}"##.into())),
        ("tekrarlayan etiket", text(r##"{"assign": {"ae": ["a", "a", "b", "a"]}}"##.into())),
        (
            "tekrarlayan anahtar",
            text(r##"{"assign": {"ae": ["a"]}, "assign": {"bp": ["b"]}}"##.into()),
        ),
        ("nan", text(r##"{"assign": {"ae": ["a"]}, "n": NaN}"##.into())),
        (
            "bom",
            Some([b"\xef\xbb\xbf".as_slice(), base.as_bytes()].concat()),
        ),
        ("utf8 degil", Some(b"\xff{\"assign\": {\"ae\": [\"a\"]}}".to_vec())),
        ("bosluklu", text(format!("\n  {base}\n\t"))),
        ("yan veri", text(format!("{base} x"))),
        (
            "unicode anahtar",
            text(r##"{"assign": {"ü": ["a"], "ae٢٠٢٦١١٠١": ["u"], "ae20261101\n": ["nl"]}}"##.into()),
        ),
        (
            "kacisli anahtar",
            text(r##"{"assign": {"ae": ["esc"], "ü": ["u2"]}}"##.into()),
        ),
        (
            "tanimlar",
            text(format!(
                r##"{{"defs": {{"mine": {{"color": "#aabbcc", "desc": "d"}}, "stuck": {{"color": "#000000", "desc": "sistem"}}, "Bad": {{}}, "c2": {{"color": "red"}}, "c3": {{"color": "#abcdeg"}}, "c4": {{"color": 5, "desc": 5}}, "c5": {{"desc": ["a", 1]}}, "c6": "str", "c7": null, "c8": {{"desc": null}}, "c9": {{"desc": false}}, "c10": {{"desc": true}}, "c11": {{"desc": {{"a": 1}}}}, "c12": {{"desc": "{long}"}}, "c13": {{"color": "#ABCDEF", "desc": "x"}}, "c14": {{"desc": 0}}, "c15": {{"desc": 1.5}}, "c16": {{"desc": "é\n", "color": "#aabbcc\n"}}, "c17": {{"color": "#abc"}}, "{name32}": {{"color": "#112233"}}, "{name33}": {{}}}}, "assign": {{{}}}}}"##,
                ae_assign()
            )),
        ),
        ("defs liste", text(r##"{"defs": [1], "assign": {"ae": ["a"]}}"##.into())),
        ("defs dize", text(r##"{"defs": "x"}"##.into())),
        (
            "defs bos sistem",
            text(r##"{"defs": {"periodic": {}, "needs-review": {"color": "#111111"}, "p2": {}}}"##.into()),
        ),
        ("derin ic ice", text(format!(r##"{{"assign": {{"ae": ["a"]}}, "x": {}0{}}}"##, "[".repeat(80), "]".repeat(80)))),
    ]
}

fn dump_all(v: &Json) -> Vec<String> {
    v.as_array().unwrap().iter().map(pyjson::dumps).collect()
}

#[test]
fn attach_and_readers_match_python() {
    let rows = rows();
    let rows_json = format!("[{}]", rows.join(","));
    let variants = variants();
    assert!(rows.len() >= 30 && variants.len() >= 30);
    let (mut compared, mut excs) = (0usize, 0usize);
    for (what, bytes) in &variants {
        let e = Env::new();
        if let Some(b) = bytes {
            let p = e.state.join("labels.json");
            std::fs::write(p, b).unwrap();
        }
        let (ok, out, err) = e.py_try("files", PY, &rows_json, &[]);
        assert!(ok, "{what}: python hata:\n{err}");
        let want = Json::parse(out.trim_end()).unwrap();
        let docs = e.ro(Backend::Files);
        assert_eq!(
            pyjson::dumps(&label_assignments(&docs)),
            pyjson::dumps(want.get("assign").unwrap()),
            "{what}: assignments"
        );
        assert_eq!(
            pyjson::dumps(&label_definitions(&docs)),
            pyjson::dumps(want.get("defs").unwrap()),
            "{what}: definitions"
        );
        let want_rows = dump_all(want.get("rows").unwrap());
        for (src, w) in rows.iter().zip(&want_rows) {
            if w.contains("__exc__") {
                excs += 1;
                continue;
            }
            let mut got = vec![Json::parse(src).unwrap()];
            attach_labels(&docs, &mut got);
            assert_eq!(&pyjson::dumps(&got[0]), w, "{what}: satir {src}");
            compared += 1;
        }
    }
    eprintln!(
        "labels attach: {} varyant x {} satir; karsilastirilan {compared}, Python istisnasi {excs}",
        variants.len(),
        rows.len()
    );
    assert!(compared >= 800, "karşılaştırılan az: {compared}");
    // Python'un istisna verdiği satırlar (dize olmayan doğru ad / liste blueprint): her varyantta aynı sayıda
    assert_eq!(excs % variants.len(), 0);
}

#[test]
fn label_key_matches_python() {
    let names = label_vectors::names();
    let blueprints: [Option<&str>; 8] = [
        None,
        Some(""),
        Some("bp"),
        Some(" "),
        Some("Bp\n"),
        Some("ae20261101"),
        Some("ü"),
        Some("0"),
    ];
    let bp_json: Vec<Json> = blueprints
        .iter()
        .map(|b| b.map_or(Json::parse("null").unwrap(), Json::from))
        .collect();
    let input = Json::Array(vec![
        Json::Array(names.iter().map(|n| Json::from(n.as_str())).collect()),
        Json::Array(bp_json),
    ]);
    let e = Env::new();
    let (ok, out, err) = e.py_try(
        "files",
        "from claudeops import labels as L\nnames, bps = json.loads(sys.stdin.read())\nprint(json.dumps([[L.key_for(n, b) for b in bps] for n in names]))",
        &input.to_compact(),
        &[],
    );
    assert!(ok, "python hata:\n{err}");
    let want = Json::parse(out.trim_end()).unwrap();
    let want = want.as_array().unwrap();
    assert!(names.len() * blueprints.len() >= 800);
    for (n, row) in names.iter().zip(want) {
        for (b, w) in blueprints.iter().zip(row.as_array().unwrap()) {
            assert_eq!(
                Some(label_key(n, *b)),
                w.as_str(),
                "ad {n:?} blueprint {b:?}"
            );
        }
    }
}
