//! Maliyet toplayıcısının iki tüketicisi (`cops_review_core::report::usage_cost_usd` ve `real::ledger::scan_usage`;
//! satır kuralları ortak `cops_review_core::usage`, dosya okuma ayrı) aynı günlükten AYNI toplamı vermeli: elle yazılmış
//! sınır satırları ve rastgele dosyalar.

use cops_providers::real::ledger::scan_usage;
use cops_review_core::report::{
    anthropic_spend, anthropic_spent_usd, usage_cost_usd, UNCOUNTABLE_SPENT_USD,
};
use cops_review_core::usage::{next_line, Raw, MAX_LINE_BYTES};
use std::fs;
use std::io::{self, BufReader, Read};

const MODELS: [&str; 4] = ["", "claude-haiku-5-5", "claude-sonnet-5-5", "bilinmeyen"];

fn totals(path: &str, model: &str, since: f64, mult: f64) -> (f64, f64) {
    (
        scan_usage(path, model, since, mult).total,
        usage_cost_usd(path, model, since, mult).unwrap(),
    )
}

/// Ayrışan (vaka, model, since) listesi.
fn differences(cases: &[(String, Vec<u8>)]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.jsonl").to_string_lossy().into_owned();
    let mut out = Vec::new();
    for (id, data) in cases {
        fs::write(&path, data).unwrap();
        for model in MODELS {
            for (since, mult) in [(0.0, 1.0), (100.0, 1.6), (-1.0, 1.0)] {
                let (ledger, report) = totals(&path, model, since, mult);
                if ledger.to_bits() != report.to_bits() {
                    out.push(format!(
                        "{id} model={model:?} since={since}: defter {ledger} review {report}"
                    ));
                }
            }
        }
    }
    out
}

const USAGE: &str = r#""usage":{"input_tokens":1000,"output_tokens":500}"#;

fn edge_lines() -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = Vec::new();
    let mut add =
        |id: &str, line: String| v.push((id.to_string(), format!("{line}\n").into_bytes()));
    let rec = |extra: &str| format!("{{{extra}{USAGE}}}");
    add("duz", rec(""));
    for t in [
        "5",
        "500",
        "0",
        "-1",
        "1e400",
        "NaN",
        "Infinity",
        "-Infinity",
        "true",
        "false",
        "null",
        r#""500""#,
        r#"" 500 ""#,
        r#""nan""#,
        r#""inf""#,
        r#""1_000""#,
        r#""bozuk""#,
        r#""""#,
        "[500]",
        "{}",
        "123456789012345678901234567890",
        r#""٥٠٠""#,
    ] {
        add(&format!("t={t}"), rec(&format!("\"t\":{t},")));
    }
    for depth in [
        10, 100, 127, 128, 200, 500, 510, 511, 512, 513, 600, 990, 1100, 5000,
    ] {
        for inner in ["", "1"] {
            add(
                &format!("derin-{depth}-{inner}"),
                rec(&format!(
                    "\"d\":{}{inner}{},",
                    "[".repeat(depth),
                    "]".repeat(depth)
                )),
            );
        }
    }
    add("derin-yarim", "[".repeat(100_000));
    let many = "[{".repeat(600);
    add("ayrac-dizede", rec(&format!("\"a\":\"x\\\"{many}\",")));
    add("ayrac-yarim-dizede", format!("{{\"a\":\"{many}"));
    add(
        "ayrac-sig",
        rec(&format!("\"a\":[{}1],", "[],".repeat(600))),
    );
    for n in [
        "0",
        "-1",
        "1.5",
        "true",
        "null",
        r#""7""#,
        "NaN",
        "Infinity",
        "1e15",
        "1.0000001e15",
        "1e400",
        "123456789012345678901234567890",
        "[1]",
        "{}",
    ] {
        for key in [
            "input_tokens",
            "prompt_tokens",
            "output_tokens",
            "completion_tokens",
            "cached_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
            "cache_write_tokens",
            "cache_read_tokens",
            "diger",
        ] {
            add(
                &format!("{key}={n}"),
                format!(
                    r#"{{"usage":{{"input_tokens":200000,"prompt_tokens":150000,"output_tokens":9,"{key}":{n}}}}}"#
                ),
            );
        }
    }
    add(
        "yinelenen-anahtar",
        format!(r#"{{"usage":{{"input_tokens":1}},{USAGE}}}"#),
    );
    add(
        "yinelenen-sayac",
        r#"{"usage":{"input_tokens":1,"input_tokens":9000}}"#.into(),
    );
    add("vekil", rec(r#""a":"\ud800","#));
    add(
        "vekil-model",
        format!("{{\"event\":\"task_start\",\"model\":\"claude-haiku-5-5\\ud800\"}}\n{{{USAGE}}}"),
    );
    for m in [
        r#""claude-haiku-5-5""#,
        "5",
        "true",
        r#"["haiku"]"#,
        r#"{"haiku":1}"#,
        r#""""#,
        "null",
        "NaN",
        "1.5",
    ] {
        add(
            &format!("task_start-{m}"),
            format!("{{\"event\":\"task_start\",\"model\":{m},{USAGE}}}\n{{{USAGE}}}"),
        );
    }
    let long = "9".repeat(4301);
    for (id, number) in [
        ("sinirda", "9".repeat(4300)),
        ("uzun", long.clone()),
        ("eksi-uzun", format!("-{long}")),
        ("ondalik", format!("{long}.5")),
        ("kesir", format!("1.{long}")),
        ("uslu", format!("{long}e-4300")),
        ("us", format!("1e-{long}")),
        ("dizede", format!("\"{long}\"")),
    ] {
        add(&format!("sayi-{id}"), rec(&format!("\"n\":{number},")));
    }
    add("task_end", rec(r#""event":"task_end","#));
    add("bom", format!("\u{feff}{{{USAGE}}}"));
    add("cr-sonu", format!("{{{USAGE}}}\r"));
    add("cr-ayrac", format!("{{{USAGE}}}\r{{{USAGE}}}"));
    add("iki-belge", format!("{{{USAGE}}}{{{USAGE}}}"));
    for pad in [" ", "\t", "\u{b}", "\u{c}", "\u{a0}", "\u{1c}"] {
        add(&format!("bosluk-{pad:?}"), format!("{pad}{{{USAGE}}}{pad}"));
    }
    add("nul", format!("{{{USAGE}}}\u{0}"));
    add("denetim-metinde", rec("\"a\":\"\u{1}\","));
    add("sondaki-virgul", format!("{{{USAGE},}}"));
    v.push((
        "utf8-bozuk".into(),
        [b"\xff\n".as_slice(), format!("{{{USAGE}}}\n").as_bytes()].concat(),
    ));
    v.push((
        "yarim".into(),
        format!("{{{USAGE}}}\n{{\"usage\":{{\"inp").into_bytes(),
    ));
    v.push(("satir-sonsuz".into(), format!("{{{USAGE}}}").into_bytes()));
    v.push(("bos".into(), Vec::new()));
    v
}

fn random_files(count: usize) -> Vec<(String, Vec<u8>)> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut below = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    let keys = [
        "input_tokens",
        "prompt_tokens",
        "output_tokens",
        "completion_tokens",
        "cached_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "cache_write_tokens",
        "cache_read_tokens",
    ];
    let values = [
        "0", "1", "99999", "100000", "100001", "-3", "2.5", "true", "null", r#""4""#, "NaN",
        "1e16", "1e400",
    ];
    let stamps = [
        "0", "50", "100", "101", r#""101""#, r#""x""#, "null", "NaN", "[1]",
    ];
    (0..count)
        .map(|i| {
            let mut data = String::new();
            for _ in 0..1 + below(8) {
                let mut fields = Vec::new();
                match below(6) {
                    0 => fields
                        .push(r#""event":"task_start","model":"claude-haiku-5-5""#.to_string()),
                    1 => fields
                        .push(r#""event":"task_start","model":"claude-fable-5-1""#.to_string()),
                    2 => fields.push(r#""event":"task_end""#.to_string()),
                    _ => {}
                }
                if below(3) > 0 {
                    fields.push(format!("\"t\":{}", stamps[below(stamps.len())]));
                }
                if below(8) > 0 {
                    let u: Vec<String> = (0..below(6))
                        .map(|_| {
                            format!(
                                "\"{}\":{}",
                                keys[below(keys.len())],
                                values[below(values.len())]
                            )
                        })
                        .collect();
                    fields.push(format!("\"usage\":{{{}}}", u.join(",")));
                }
                let mut line = format!("{{{}}}", fields.join(","));
                if below(10) == 0 {
                    line.truncate(below(line.len() + 1));
                }
                data.push_str(&line);
                data.push('\n');
            }
            (format!("rastgele-{i}"), data.into_bytes())
        })
        .collect()
}

/// Derinlik sınırında üç yol aynı karara varır: kayıt nesnesiyle birlikte 512 kat sayılır; daha derini toplama girmez,
/// defterde `problem` (açık tavan kapanır), review bütçe kapısında "sayılamadı" (Python `test_rsprov_cost_depth`).
#[test]
fn both_copies_draw_the_depth_limit_at_the_same_line() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("p/anthropic/claude-sonnet-5-5");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.usage.jsonl");
    let path = file.to_string_lossy().into_owned();
    let reviews = root.path().to_string_lossy().into_owned();
    // `levels`: kayıt nesnesi dahil iç içe kat
    for (levels, inner) in [(512, ""), (512, "1"), (513, ""), (513, "1"), (5000, "")] {
        let (open, close) = ("[".repeat(levels - 1), "]".repeat(levels - 1));
        fs::write(&file, format!("{{{USAGE},\"d\":{open}{inner}{close}}}\n")).unwrap();
        let ledger = scan_usage(&path, "", 0.0, 1.0);
        let report = usage_cost_usd(&path, "", 0.0, 1.0).unwrap();
        let spent = anthropic_spent_usd(&reviews).unwrap();
        assert_eq!(ledger.total.to_bits(), report.to_bits(), "{levels} {inner}");
        if levels <= 512 {
            assert!(report > 0.0, "{levels} {inner}");
            assert_eq!(ledger.problem, None, "{levels} {inner}");
            assert!(spent > 0.0 && spent < 1.0, "{levels} {inner}: {spent}");
        } else {
            assert_eq!(
                (report, ledger.problem),
                (0.0, Some("çok derin satır")),
                "{levels} {inner}"
            );
            assert_eq!(spent, UNCOUNTABLE_SPENT_USD, "{levels} {inner}");
        }
    }
}

#[test]
fn an_integer_python_cannot_parse_is_uncountable_in_both_copies() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("p/anthropic/claude-sonnet-5-5");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.usage.jsonl");
    let path = file.to_string_lossy().into_owned();
    let reviews = root.path().to_string_lossy().into_owned();
    let long = "9".repeat(4301);
    for (number, countable) in [
        ("9".repeat(4300), true),
        (long.clone(), false),
        (format!("-{long}"), false),
        (format!("{long}.5"), true),
        (format!("1.{long}"), true),
        (format!("{long}e-4300"), true),
        (format!("\"{long}\""), true),
    ] {
        fs::write(&file, format!("{{{USAGE},\"n\":{number}}}\n")).unwrap();
        let ledger = scan_usage(&path, "", 0.0, 1.0);
        let report = usage_cost_usd(&path, "", 0.0, 1.0).unwrap();
        let spent = anthropic_spent_usd(&reviews).unwrap();
        let head = &number[..8];
        assert_eq!(ledger.total.to_bits(), report.to_bits(), "{head}");
        if countable {
            assert!(report > 0.0 && ledger.problem.is_none(), "{head}");
            assert!(spent < 1.0, "{head}");
        } else {
            assert_eq!(
                (report, ledger.problem),
                (0.0, Some("çok uzun sayı")),
                "{head}"
            );
            assert_eq!(spent, UNCOUNTABLE_SPENT_USD, "{head}");
        }
    }
}

/// Satır sonu HARİÇ tam `size` baytlık istek satırı.
fn line_of(size: usize) -> String {
    let head = format!("{{{USAGE},\"x\":\"");
    let pad = size - head.len() - 2;
    format!("{head}{}\"}}", "x".repeat(pad))
}

/// Satır sınırında üç yol aynı karara varır: tam 16 MiB sayılır; bir bayt fazlası (satır sonu olsa da dosya sonunda
/// bitmese de) toplama girmez, defterde `problem`, review bütçe kapısında "sayılamadı"; sonraki satır yine okunur
/// (Python `test_rsprov_cost_line_length`).
#[test]
fn both_copies_draw_the_line_length_limit_at_the_same_byte() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("p/anthropic/claude-sonnet-5-5");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.usage.jsonl");
    let path = file.to_string_lossy().into_owned();
    let reviews = root.path().to_string_lossy().into_owned();
    let short = format!("{{{USAGE}}}");
    fs::write(&file, format!("{short}\n")).unwrap();
    let one = usage_cost_usd(&path, "", 0.0, 1.0).unwrap();
    let (fits, over) = (line_of(MAX_LINE_BYTES), line_of(MAX_LINE_BYTES + 1));
    assert_eq!(fits.len(), MAX_LINE_BYTES);
    for (id, data, lines, long) in [
        ("sinirda", format!("{fits}\n"), 1.0, false),
        ("sinirda-sonsuz", fits.clone(), 1.0, false),
        ("fazla", format!("{over}\n"), 0.0, true),
        ("fazla-sonsuz", over.clone(), 0.0, true),
        ("fazla-sonra-kisa", format!("{over}\n{short}\n"), 1.0, true),
        ("kisa-sonra-fazla", format!("{short}\n{over}"), 1.0, true),
    ] {
        fs::write(&file, data).unwrap();
        let ledger = scan_usage(&path, "", 0.0, 1.0);
        let report = usage_cost_usd(&path, "", 0.0, 1.0).unwrap();
        let spent = anthropic_spent_usd(&reviews).unwrap();
        assert_eq!(ledger.total.to_bits(), report.to_bits(), "{id}");
        // dolgulu satırın sayaçları kısa satırla aynı
        assert_eq!(report, one * lines, "{id}");
        assert_eq!(ledger.problem, long.then_some("çok uzun satır"), "{id}");
        if long {
            assert_eq!(spent, UNCOUNTABLE_SPENT_USD, "{id}");
        } else {
            assert!(spent > 0.0 && spent < 1.0, "{id}: {spent}");
        }
    }
}

/// İnceleme bütçe kapısı günlük tavanla AYNI günlüğe güvenmez (TBD#422): her sınır ve rastgele dosyada defterin
/// `problem`i neyse kapının nedeni odur; güvenilir dosyada toplamlar bit düzeyinde aynıdır.
#[test]
fn the_review_budget_distrusts_exactly_what_the_daily_cap_distrusts() {
    let root = tempfile::tempdir().unwrap();
    let rel = "p/anthropic/claude-sonnet-5-5/a.usage.jsonl";
    let file = root.path().join(rel);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let reviews = root.path().to_string_lossy().into_owned();
    let mut cases = edge_lines();
    cases.extend(random_files(3000));
    let mut distrusted = std::collections::BTreeSet::new();
    for (id, data) in &cases {
        fs::write(&file, data).unwrap();
        let ledger = scan_usage(&file, "claude-sonnet-5-5", 0.0, 1.0);
        let (total, reason) = anthropic_spend(&reviews);
        assert_eq!(
            reason,
            ledger.problem.map(|why| format!("{rel}: {why}")),
            "{id}"
        );
        match ledger.problem {
            Some(why) => {
                distrusted.insert(why);
            }
            None => assert_eq!(total.to_bits(), ledger.total.to_bits(), "{id}"),
        }
    }
    // vakalar kuralın satır nedenlerini gerçekten üretiyor
    for why in ["geçersiz sayaç", "geçersiz zaman damgası"] {
        assert!(distrusted.contains(why), "{why}: {distrusted:?}");
    }
}

/// Dosya ve dizin nedenleri (Python `test_rsprov_budget_gate`).
#[test]
fn the_review_budget_refuses_unreadable_files_and_directories() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{symlink, PermissionsExt};

    let tmp = tempfile::tempdir().unwrap();
    let reviews = tmp.path().join("reviews");
    let root = reviews.to_string_lossy().into_owned();
    assert_eq!(anthropic_spend(&root), (0.0, None), "olmayan kök");
    let model = reviews.join("p/anthropic/claude-sonnet-5-5");
    fs::create_dir_all(&model).unwrap();
    let good = model.join("a.usage.jsonl");
    fs::write(&good, format!("{{{USAGE}}}\n\n[1]\nyarım {{")).unwrap(); // satır sonusuz son satır yazılıyor olabilir
    let (one, none) = anthropic_spend(&root);
    assert!(one > 0.0 && none.is_none());

    let refused = |want: &str| {
        let (_, reason) = anthropic_spend(&root);
        assert_eq!(reason.as_deref(), Some(want));
        assert_eq!(anthropic_spent_usd(&root).unwrap(), UNCOUNTABLE_SPENT_USD);
    };
    let trusted = || assert_eq!(anthropic_spend(&root), (one, None));
    let bad = model.join("b.usage.jsonl");
    let at = |tail: &str| format!("p/anthropic/claude-sonnet-5-5/{tail}");

    // olmayan hedefe bağlantılar sorun değil
    symlink("yok", &bad).unwrap();
    symlink("yok", model.join("bag")).unwrap();
    symlink(&good, model.join("dosya-bagi")).unwrap();
    fs::write(reviews.join("README"), "").unwrap();
    trusted();
    fs::remove_file(&bad).unwrap();

    // satır sonlu bozuk / UTF-8 olmayan satır sayılamaz (TBD#397 madde 5)
    for data in [&b"{\"t\": 1}\nyar\xc4m {\n"[..], b"\xff\xfe\n"] {
        fs::write(&bad, data).unwrap();
        refused(&at("b.usage.jsonl: ayrıştırılamayan satır"));
    }
    fs::remove_file(&bad).unwrap();

    symlink("b.usage.jsonl", &bad).unwrap();
    refused(&at("b.usage.jsonl: okunamadı"));
    fs::remove_file(&bad).unwrap();

    if std::path::Path::new("/proc/self/mem").exists() {
        // açılır ve normal dosyadır, okuma EIO verir
        symlink("/proc/self/mem", &bad).unwrap();
        refused(&at("b.usage.jsonl: okunamadı"));
        fs::remove_file(&bad).unwrap();
    }

    fs::create_dir(&bad).unwrap();
    refused(&at("b.usage.jsonl: normal dosya değil"));
    fs::remove_dir(&bad).unwrap();

    let fifo = std::ffi::CString::new(bad.as_os_str().as_bytes()).unwrap();
    // SAFETY: geçerli, NUL ile biten yol.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    refused(&at("b.usage.jsonl: normal dosya değil"));
    fs::remove_file(&bad).unwrap();

    // UTF-8 olmayan adlı günlük de okunur
    let raw = model.join(std::ffi::OsStr::from_bytes(b"\xff.usage.jsonl"));
    fs::write(&raw, format!("{{{USAGE}}}\n")).unwrap();
    assert_eq!(anthropic_spend(&root), (one + one, None));
    fs::write(&raw, "{\"usage\":{\"input_tokens\":-1}}\n").unwrap();
    refused(&at("\\udcff.usage.jsonl: geçersiz sayaç"));
    fs::remove_file(&raw).unwrap();

    let outside = tmp.path().join("dis");
    fs::create_dir(&outside).unwrap();
    let link = reviews.join("p/anthropic/claude-opus-5-5");
    symlink(&outside, &link).unwrap();
    refused("p/anthropic/claude-opus-5-5: bağlantı dizini sayılamıyor");
    fs::remove_file(&link).unwrap();

    let other = reviews.join("q");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("anthropic"), "").unwrap();
    refused("q/anthropic: dizin okunamadı");
    fs::remove_file(other.join("anthropic")).unwrap();
    symlink("anthropic", other.join("anthropic")).unwrap();
    refused("q/anthropic: dizin okunamadı");
    fs::remove_file(other.join("anthropic")).unwrap();
    trusted();

    // SAFETY: argümansız, yan etkisiz.
    if unsafe { libc::geteuid() } != 0 {
        for (path, want) in [
            (good.clone(), at("a.usage.jsonl: okunamadı")),
            (
                model.clone(),
                at("").trim_end_matches('/').to_string() + ": dizin okunamadı",
            ),
            (reviews.join("p"), "p/anthropic: okunamadı".to_string()),
            (reviews.clone(), "reviews: dizin okunamadı".to_string()),
        ] {
            let before = fs::metadata(&path).unwrap().permissions();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
            let got = anthropic_spend(&root).1;
            fs::set_permissions(&path, before).unwrap();
            assert_eq!(got, Some(want));
        }
    }
    trusted();

    fs::write(tmp.path().join("kok"), "").unwrap();
    let file_root = tmp.path().join("kok").to_string_lossy().into_owned();
    assert_eq!(
        anthropic_spend(&file_root).1.as_deref(),
        Some("reviews: dizin okunamadı")
    );
}

/// Satır sonu olmayan dev satır belleğe alınmaz: tampon sınır + 1 bayttan (ayırma payıyla iki katından) büyümez, kalanı
/// akarken atılır; sonraki satır ve dosya sonu doğru görülür.
#[test]
fn a_huge_line_streams_through_a_bounded_buffer() {
    let huge = || io::repeat(b'x').take(20 * MAX_LINE_BYTES as u64);
    let mut reader = BufReader::new(huge().chain(&b"\nson\n"[..]).chain(huge()));
    let mut buf = Vec::new();
    for want in [Raw::TooLong, Raw::Line, Raw::TooLong, Raw::End] {
        assert_eq!(next_line(&mut reader, &mut buf).unwrap(), want);
        assert!(
            buf.capacity() <= 2 * (MAX_LINE_BYTES + 1),
            "{}",
            buf.capacity()
        );
        if want == Raw::Line {
            assert_eq!(buf, b"son\n");
        }
    }
}

#[test]
fn edge_lines_cost_the_same_in_both_copies() {
    let found = differences(&edge_lines());
    assert!(
        found.is_empty(),
        "{} fark:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn random_logs_cost_the_same_in_both_copies() {
    let found = differences(&random_files(3000));
    assert!(
        found.is_empty(),
        "{} fark:\n{}",
        found.len(),
        found
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// TBD#397 madde 5: satır sonlu ama ayrıştırılamayan ya da UTF-8 olmayan satır iki kopyada da toplamı güvenilmez kılar
/// (öteki satırlar yine sayılır); boş satır, nesne olmayan değer ve satır sonusuz son satır sorun değildir (Python
/// `test_rsprov_cost_unparsable.py`).
#[test]
fn a_complete_unparsable_line_is_uncountable_and_a_torn_tail_is_not() {
    let root = tempfile::tempdir().unwrap();
    let rel = "p/anthropic/claude-sonnet-5-5/a.usage.jsonl";
    let file = root.path().join(rel);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let reviews = root.path().to_string_lossy().into_owned();
    let good = format!("{{\"t\": 1, {USAGE}}}\n");
    let one = scan_usage(
        {
            fs::write(&file, &good).unwrap();
            &file
        },
        "claude-sonnet-5-5",
        0.0,
        1.0,
    )
    .total;
    let check = |middle: &[u8], tail: &[u8], want: Option<&str>| {
        let mut data = good.clone().into_bytes();
        data.extend_from_slice(middle);
        data.extend_from_slice(good.as_bytes());
        data.extend_from_slice(tail);
        fs::write(&file, &data).unwrap();
        let ledger = scan_usage(&file, "claude-sonnet-5-5", 0.0, 1.0);
        assert_eq!(ledger.problem, want, "{middle:?} {tail:?}");
        assert!((ledger.total - 2.0 * one).abs() < 1e-12, "{middle:?}");
        assert_eq!(
            anthropic_spend(&reviews).1,
            want.map(|w| format!("{rel}: {w}")),
            "{middle:?} {tail:?}"
        );
    };
    for broken in [
        &b"{\"t\": 5, \"usage\": {\"prompt_to\n"[..],
        b"{bozuk}\n",
        b"x\r\n",
        b"{\"t\": 1}{\"t\": 2}\n",
        b"\xff\xfe\n",
    ] {
        check(broken, b"", Some("ayrıştırılamayan satır"));
    }
    for fine in [
        &b"\n"[..],
        b"   \t\r\n",
        b"[]\n",
        b"5\n",
        b"{\"usage\": null}\n",
    ] {
        check(fine, b"", None);
    }
    for torn in [
        &b"{\"t\": 5, \"usage\": {\"prompt_to"[..],
        b"{",
        b"\xc4",
        b"x\r",
    ] {
        check(b"", torn, None);
    }
}
