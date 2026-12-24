//! CLI-2 dilim A `steward questions|ideas|log|persona|dry-report`: Rust ↔ Python PARİTE (stdout, stderr, çıkış kodu).
//! Sahte değnekçi belgeleri geçici CLAUDEOPS_DIR altında (dosya ve db kipi); gerçek `~/.claude`, panel, ağ yok.
//! Rust hiçbir şey yazmaz (durum dizini önce/sonra eşit). `expect_rust`: Python'suz (`COPS_PY` geçersiz) koşunun da
//! Python ile bayt eşit olduğu (= Rust işledi) ya da devir hatası verdiği (= Python'a bırakıldı) ayrımı.
mod common;
use common::{bin, py_cops, repo, same, Sandbox};
use std::fs;
use std::path::Path;
use std::process::Command;

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn sdir(sb: &Sandbox) -> std::path::PathBuf {
    let d = sb.state().join("steward");
    fs::create_dir_all(&d).unwrap();
    d
}

fn put(sb: &Sandbox, name: &str, body: &[u8]) {
    fs::write(sdir(sb).join(name), body).unwrap();
}

/// Durum dizininin (dosya adı -> bayt) anlık görüntüsü.
fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Ok(b) = fs::read(&p) {
                out.push((p.strip_prefix(root).unwrap().display().to_string(), b));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// Python ile Rust aynı çıktıyı vermeli; `expect_rust` ise Rust Python'suz da aynı çıktıyı, değilse devir hatasını verir.
fn check(sb: &Sandbox, args: &[&str], expect_rust: bool, what: &str) {
    let before = snapshot(&sb.state());
    let py = sb.run(&py_cops(), args);
    let after_py = snapshot(&sb.state());
    let rs = sb.run(&bin(), args);
    same(&py, &rs, &format!("{what}: {args:?}"));
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(args);
    let alone = c.output().unwrap();
    if expect_rust {
        same(&py, &alone, &format!("{what}: Python'suz {args:?}"));
    } else {
        assert_eq!(
            alone.status.code(),
            Some(125),
            "{what}: {args:?} devredilmeliydi: {}",
            String::from_utf8_lossy(&alone.stderr)
        );
    }
    assert_eq!(
        after_py,
        snapshot(&sb.state()),
        "{what}: Rust durum dizinini değiştirdi {args:?}"
    );
    let _ = before;
}

fn all_read(sb: &Sandbox, what: &str, expect_rust: bool) {
    for args in [
        &["steward", "questions"][..],
        &["steward", "questions", "--all"],
        &["steward", "ideas"],
        &["steward", "ideas", "--all"],
    ] {
        check(sb, args, expect_rust, what);
    }
}

/// `secs` önce yaş kovasının (gün/saat) ORTASINA çekilir: Python ve Rust farklı anlarda koşar, kova sınırına en az
/// yarım saat kalmalı. Dakika/saniye kovası yükte sınırı geçer (`1dk`/`2dk`), burada kullanılmaz: dakikayı
/// `minute_ages_match_python` sınar.
fn ago_fix(secs: f64) -> String {
    assert!(secs >= 3600.0, "kararsız yaş: {secs}");
    let unit = if secs >= 86400.0 { 86400.0 } else { 3600.0 };
    format!("{:.1}", now() - ((secs / unit).floor() * unit + unit / 2.0))
}

fn normal_questions() -> String {
    questions_aged(4000.0, 7500.0, 11000.0)
}

/// `q7/q8` (q1), `q2` ve `q4`ün yaşı (sn) verilen [`normal_questions`].
fn questions_aged(q1: f64, q2: f64, q4: f64) -> String {
    let d = |s: f64| ago_fix(s);
    format!(
        r#"[
 {{"id":"q1","project":"cops","text":"Birinci soru: çğıöşü ÇĞİÖŞÜ 😀","created_at":{g},"status":"open","options":["evet","hayır","belki ş"],"answer":"","extra":1}},
 {{"id":"q2","project":"","text":"projesiz","created_at":{b},"status":"open","answer":"erken cevap"}},
 {{"id":"q3","project":"kitap","text":"cevaplandı teslim edildi","created_at":{c},"status":"answered","answer":"b","answered_at":1.5,"delivered_at":{c},"options":["a","b"]}},
 {{"id":"q4","project":"kitap","text":"cevaplandı teslim bekliyor","created_at":{e},"status":"answered","answer":"x","delivered_at":0}},
 {{"id":"q5","project":"p","text":"sıfır zaman","created_at":0,"status":"open"}},
 {{"id":"q6","project":"p","text":"tam sayı zaman","created_at":{f},"status":"open","options":[]}},
 {{"id":"","project":"p","text":"kimliksiz atlanır","created_at":1}},
 {{"project":"p","text":"id yok atlanır","created_at":1}},
 5, null, "x", [1],
 {{"id":"q7","project":"p","text":"satır\nsonu ve \"tırnak\" \\ ters","created_at":{a},"status":"open"}},
 {{"id":"q8","project":"p","text":"garip durum","created_at":{a},"status":"deferred","answer":"c"}}
]"#,
        a = d(q1),
        b = d(q2),
        c = d(3.0 * 86400.0 + 5000.0),
        e = d(q4),
        f = (now() as i64) - 100_000,
        // gelecekteki damga iki tarafta da hep `0sn`
        g = now() + 86400.0
    )
}

fn normal_ideas() -> String {
    format!(
        r#"[
 {{"id":"i1","text":"yeni fikir","created_at":1,"status":"new","project":"cops"}},
 {{"id":"i2","text":"{long}","created_at":1,"status":"new","project":"cok-uzun-proje-adi-onaltidan-fazla","reason":"neden metni"}},
 {{"id":"i3","text":"çğıöşü ÇĞİÖŞÜ 😀 Türkçe","created_at":1,"status":"exported","project":"","exported":["a"],"reason":""}},
 {{"id":"i4","text":"reddedildi","created_at":1,"status":"rejected","project":"ş","reason":"çok pahalı"}},
 {{"id":"i5","text":"proje yok","created_at":1}},
 {{"id":"i6","text":"durum uzun","created_at":1,"status":"uzun-durum-metni"}},
 {{"text":"id yok","created_at":1}},
 7
]"#,
        long = "ş".repeat(200)
    )
}

#[test]
fn missing_empty_and_normal_documents() {
    let sb = Sandbox::new();
    all_read(&sb, "belge yok", true);
    put(&sb, "questions.json", b"[]");
    put(&sb, "ideas.json", b"[]");
    all_read(&sb, "boş liste", true);
    put(&sb, "questions.json", b"{}");
    put(&sb, "ideas.json", b"\"x\"");
    all_read(&sb, "liste olmayan kök", true);
    put(&sb, "questions.json", b"");
    put(&sb, "ideas.json", b"  \n");
    all_read(&sb, "boş dosya", false);
    put(&sb, "questions.json", normal_questions().as_bytes());
    put(&sb, "ideas.json", normal_ideas().as_bytes());
    all_read(&sb, "normal", true);
}

/// Dakika yaşı saat ilerledikçe değişir: Rust iki Python koşusunun ARASINDA koşar. Python iki yanda da aynı metni
/// verdiyse aradaki anda da onu verirdi (yaş azalmaz); vermediyse sınır geçilmiştir, yeniden denenir.
#[test]
fn minute_ages_match_python() {
    let sb = Sandbox::new();
    let args = ["steward", "questions"];
    for _ in 0..20 {
        let body = format!(
            r#"[{{"id":"m1","project":"p","text":"dakika","created_at":{:.1},"status":"open"}}]"#,
            now() - 90.0
        );
        put(&sb, "questions.json", body.as_bytes());
        let before = sb.run(&py_cops(), args);
        let rs = sb.run(&bin(), args);
        let after = sb.run(&py_cops(), args);
        if before.stdout == after.stdout {
            assert!(String::from_utf8_lossy(&before.stdout).contains("dk"));
            same(&before, &rs, "dakika yaşı");
            return;
        }
    }
    panic!("20 denemede dakika sınırı hep geçildi");
}

#[test]
fn many_records() {
    let sb = Sandbox::new();
    let q: Vec<String> = (0..120)
        .map(|i| {
            format!(
                r#"{{"id":"q{i}","project":"p{}","text":"soru {i} ş","created_at":{},"status":"{}","options":["a{i}","b"],"answer":"{}","delivered_at":{}}}"#,
                i % 7,
                ago_fix(3700.0 + f64::from(i) * 777.0),
                if i % 3 == 0 { "open" } else { "answered" },
                if i % 5 == 0 { "cevap" } else { "" },
                if i % 4 == 0 { "1.0" } else { "0" }
            )
        })
        .collect();
    put(
        &sb,
        "questions.json",
        format!("[{}]", q.join(",")).as_bytes(),
    );
    let id: Vec<String> = (0..120)
        .map(|i| {
            format!(
                r#"{{"id":"i{i}","text":"fikir {i}","created_at":1,"status":"{}","project":"p{}"}}"#,
                ["new", "exported", "rejected"][i % 3],
                i % 5
            )
        })
        .collect();
    put(&sb, "ideas.json", format!("[{}]", id.join(",")).as_bytes());
    all_read(&sb, "çok kayıt", true);
}

#[test]
fn delegated_document_shapes_match_python() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("bozuk JSON", b"[{\"id\":".to_vec()),
        ("BOM", b"\xef\xbb\xbf[{\"id\":\"q\",\"project\":\"p\",\"text\":\"t\",\"created_at\":1}]".to_vec()),
        ("UTF-8 değil", b"[{\"id\":\"q\xff\",\"project\":\"p\",\"text\":\"t\",\"created_at\":1}]".to_vec()),
        ("NaN zaman", br#"[{"id":"q","project":"p","text":"t","created_at":NaN}]"#.to_vec()),
        ("Infinity zaman", br#"[{"id":"q","project":"p","text":"t","created_at":Infinity}]"#.to_vec()),
        ("büyük tam sayı", br#"[{"id":"q","project":"p","text":"t","created_at":99999999999999999999999}]"#.to_vec()),
        ("yalnız vekil", br#"[{"id":"q","project":"p","text":"\ud800","created_at":1}]"#.to_vec()),
        ("id sayı", br#"[{"id":5,"project":"p","text":"t","created_at":1}]"#.to_vec()),
        ("metin sayı", br#"[{"id":"q","project":"p","text":12,"created_at":1}]"#.to_vec()),
        ("proje sayı", br#"[{"id":"q","project":4,"text":"t","created_at":1}]"#.to_vec()),
        ("proje null", br#"[{"id":"q","project":null,"text":"t","created_at":1}]"#.to_vec()),
        ("zaman dize", br#"[{"id":"q","project":"p","text":"t","created_at":"5"}]"#.to_vec()),
        ("zaman bool", br#"[{"id":"q","project":"p","text":"t","created_at":true}]"#.to_vec()),
        ("zaman dev", br#"[{"id":"q","project":"p","text":"t","created_at":1e300}]"#.to_vec()),
        ("zaman negatif", br#"[{"id":"q","project":"p","text":"t","created_at":-5}]"#.to_vec()),
        ("zorunlu alan yok", br#"[{"id":"q","project":"p","created_at":1}]"#.to_vec()),
        ("options dize", br#"[{"id":"q","project":"p","text":"t","created_at":1,"options":"abc"}]"#.to_vec()),
        ("options sayı öğe", br#"[{"id":"q","project":"p","text":"t","created_at":1,"options":["a",2]}]"#.to_vec()),
        ("options sözlük", br#"[{"id":"q","project":"p","text":"t","created_at":1,"options":{"a":1}}]"#.to_vec()),
        ("answer sayı", br#"[{"id":"q","project":"p","text":"t","created_at":1,"answer":5}]"#.to_vec()),
        ("answer sıfır", br#"[{"id":"q","project":"p","text":"t","created_at":1,"answer":0}]"#.to_vec()),
        ("status sayı", br#"[{"id":"q","project":"p","text":"t","created_at":1,"status":7}]"#.to_vec()),
        ("status null", br#"[{"id":"q","project":"p","text":"t","created_at":1,"status":null}]"#.to_vec()),
        ("delivered dize", br#"[{"id":"q","project":"p","text":"t","created_at":1,"status":"answered","delivered_at":"x"}]"#.to_vec()),
        ("reason sayı", br#"[{"id":"i","text":"t","created_at":1,"reason":3}]"#.to_vec()),
        ("yinelenen anahtar", br#"[{"id":"q","id":"r","project":"p","text":"t","created_at":1,"text":"u"}]"#.to_vec()),
        ("derin", format!("[{}1{}]", "[".repeat(600), "]".repeat(600)).into_bytes()),
    ];
    for (name, body) in &cases {
        let sb = Sandbox::new();
        put(&sb, "questions.json", body);
        put(&sb, "ideas.json", body);
        // bazıları Rust'ın da işleyebildiği geçerli belgedir: eşitlik asıl ölçüt, devir şartı yok
        for args in [
            &["steward", "questions"][..],
            &["steward", "questions", "--all"],
            &["steward", "ideas"],
            &["steward", "ideas", "--all"],
        ] {
            let py = sb.run(&py_cops(), args);
            let rs = sb.run(&bin(), args);
            same(&py, &rs, &format!("{name}: {args:?}"));
        }
    }
}

fn log_line(i: usize) -> String {
    format!(
        r#"{{"ts":"2026-12-0{}T10:0{}:00","event":"tick","n":{i},"ad":"şişli {i}","nested":{{"a":[1,2.5,null,true,"x\n\"y\""],"b":{{}}}},"f":{}}}"#,
        i % 9 + 1,
        i % 10,
        i as f64 / 4.0
    )
}

#[test]
fn log_parity() {
    let sb = Sandbox::new();
    let check_all = |sb: &Sandbox, what: &str, rust: bool| {
        for args in [
            &["steward", "log"][..],
            &["steward", "log", "-n", "3"],
            &["steward", "log", "-n", "1"],
            &["steward", "log", "-n", "500"],
            &["steward", "log", "-n", "007"],
        ] {
            check(sb, args, rust, what);
        }
    };
    check_all(&sb, "günlük yok", true);
    put(&sb, "log.jsonl", b"");
    check_all(&sb, "boş günlük", true);
    let many: String = (0..130).map(|i| log_line(i) + "\n").collect();
    put(&sb, "log.jsonl", many.as_bytes());
    check_all(&sb, "130 satır", true);
    // bozuk satırlar, boş satırlar, sözlük olmayan, CRLF, son satırda satır sonu yok
    let mixed = format!(
        "{}\n\n   \n[1,2]\n5\n\"x\"\n{}\r\n{{\"ts\":\"2026-12-01T00:00:00\",\"event\":\"x\"}}\r\n{{\"event\":\"yalniz-olay\",\"k\":1}}\n{{\"ts\":\"t\",\"event\":\"çok-uzun-olay-adı-onaltıdan-fazla\"}}\n{{\"ts\":\"t\",\"event\":\"\"}}\n{{\"ts\":\"t\",\"event\":\"son\",\"u\":\"\\u00e7\\u0131\\u011f 😀 \\u007f \\u0001\"}}",
        log_line(1),
        log_line(2)
    );
    put(&sb, "log.jsonl", mixed.as_bytes());
    check_all(&sb, "karışık", true);
    // JSON olmayan satır: Python kabul/ret kararı için Python'a bırakılır
    let mut notjson = log_line(5).into_bytes();
    notjson.extend_from_slice(b"\nnot json\n");
    put(&sb, "log.jsonl", &notjson);
    check_all(&sb, "JSON olmayan satır", false);
    // geçersiz UTF-8 satır atlanır
    let mut bad = log_line(3).into_bytes();
    bad.extend_from_slice(b"\n{\"ts\":\"t\",\"event\":\"b\xffad\"}\n");
    bad.extend_from_slice(log_line(4).as_bytes());
    put(&sb, "log.jsonl", &bad);
    check_all(&sb, "geçersiz UTF-8 satır", true);
    // klasör
    fs::remove_file(sdir(&sb).join("log.jsonl")).unwrap();
    fs::create_dir(sdir(&sb).join("log.jsonl")).unwrap();
    check_all(&sb, "günlük bir dizin", true);
    fs::remove_dir(sdir(&sb).join("log.jsonl")).unwrap();
    // Python'a bırakılanlar
    for (name, body) in [
        ("ts sayı", &br#"{"ts":5,"event":"e","k":1}"#[..]),
        ("ts null", br#"{"ts":null,"event":"e"}"#),
        ("event sayı", br#"{"ts":"t","event":5}"#),
        ("event null", br#"{"ts":"t","event":null}"#),
        ("event yok", br#"{"ts":"t"}"#),
        ("NaN", br#"{"ts":"t","event":"e","x":NaN,"y":[Infinity,-Infinity]}"#),
        ("büyük sayı", br#"{"ts":"t","event":"e","x":123456789012345678901234567890}"#),
        ("vekil", br#"{"ts":"t","event":"e","x":"\ud800"}"#),
        ("yinelenen", br#"{"ts":"t","event":"e","a":1,"b":2,"a":3}"#),
        ("kayan", br#"{"ts":"t","event":"e","a":1e22,"b":1.0,"c":-0.0,"d":0.1,"e":1E-7,"f":100000000000000000000.0}"#),
        ("form feed", b"{\"ts\":\"t\",\"event\":\"e\"}\n\x0c\n"),
        ("BOM", b"\xef\xbb\xbf{\"ts\":\"t\",\"event\":\"e\"}"),
    ] {
        let sb = Sandbox::new();
        put(&sb, "log.jsonl", body);
        for args in [&["steward", "log"][..], &["steward", "log", "-n", "2"]] {
            let py = sb.run(&py_cops(), args);
            let rs = sb.run(&bin(), args);
            same(&py, &rs, &format!("{name}: {args:?}"));
        }
    }
}

#[test]
fn log_large_n_and_odd_forms_are_delegated() {
    let sb = Sandbox::new();
    let many: String = (0..600).map(|i| log_line(i) + "\n").collect();
    put(&sb, "log.jsonl", many.as_bytes());
    for args in [
        &["steward", "log", "-n", "0"][..],
        &["steward", "log", "-n", "501"],
        &["steward", "log", "-n", "-3"],
        &["steward", "log", "-n", "+3"],
        &["steward", "log", "-n", "5_0"],
        &["steward", "log", "-n", " 5"],
        &["steward", "log", "-n5"],
        &["steward", "log", "--n", "3"],
        &["steward", "log", "-n", "x"],
        &["steward", "log", "-n"],
        &["steward", "log", "extra"],
    ] {
        check(&sb, args, false, "log biçimleri");
    }
}

fn local_stamp(epoch: f64) -> String {
    let o = Command::new("date")
        .args(["+%Y-%m-%dT%H:%M:%S", "-d", &format!("@{}", epoch as i64)])
        .output()
        .unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

fn would_log(extra: &str) -> String {
    let n = now();
    let ev = |ago_h: f64, kind: &str, name: &str, chars: &str| {
        format!(
            r#"{{"ts":"{}","event":"would:{kind}","name":"{name}"{chars}}}"#,
            local_stamp(n - ago_h * 3600.0)
        )
    };
    let mut l = vec![
        ev(1.0, "handover", "ae1", r#","chars":120"#),
        ev(2.0, "handover", "ae1", r#","chars":80"#),
        ev(2.5, "handover", "çğ", ""),
        ev(3.0, "tour", "x", r#","chars":"abc""#),
        ev(5.0, "nudge", "", ""),
        ev(30.0, "nudge", "b", r#","chars":10"#),
        ev(50.0, "wake_repeat", "w", ""),
        ev(80.0, "keepwarm", "çok eski", ""),
        ev(1.5, "idle_big_handover", "a", ""),
        ev(1.6, "idle_big_handover", "b", ""),
        ev(1.7, "idle_big_handover", "c", ""),
        ev(1.8, "idle_big_handover", "d", ""),
        r#"{"ts":"2026-12-01T00:00:00","event":"tick"}"#.to_string(),
        "bozuk would: satırı".to_string(),
        r#"{"ts":"bozuk","event":"would:x"}"#.to_string(),
        r#"[1,"would:"]"#.to_string(),
    ];
    if !extra.is_empty() {
        l.push(extra.to_string());
    }
    l.join("\n") + "\n"
}

#[test]
fn dry_report_parity() {
    let sb = Sandbox::new();
    let run_all = |sb: &Sandbox, what: &str, rust: bool| {
        for args in [
            &["steward", "dry-report"][..],
            &["steward", "dry-report", "--hours", "6"],
            &["steward", "dry-report", "--hours", "2.5"],
            &["steward", "dry-report", "--hours", "0"],
            &["steward", "dry-report", "--hours", "0.5"],
            &["steward", "dry-report", "--hours", "1000"],
        ] {
            check(sb, args, rust, what);
        }
    };
    run_all(&sb, "günlük yok", true);
    put(&sb, "log.jsonl", b"");
    run_all(&sb, "boş günlük", true);
    put(&sb, "log.jsonl", would_log("").as_bytes());
    run_all(&sb, "would olayları", true);
    // döndürülmüş günlük + geçersiz UTF-8 + mevcut
    put(&sb, "log.jsonl.1", would_log("").as_bytes());
    let mut bad = would_log("").into_bytes();
    bad.extend_from_slice(b"{\"ts\":\"x\",\"event\":\"would:\xff\"}\n");
    put(&sb, "log.jsonl", &bad);
    run_all(&sb, "iki dosya", true);
    // ayar: dil en
    fs::write(
        sb.state().join("settings.json"),
        br#"{"steward":{"lang":"en"}}"#,
    )
    .unwrap();
    run_all(&sb, "lang en", true);
    fs::write(
        sb.state().join("settings.json"),
        br#"{"steward":{"lang":"fr"}}"#,
    )
    .unwrap();
    run_all(&sb, "lang fr", true);
    fs::write(sb.state().join("settings.json"), br#"{"steward":"x"}"#).unwrap();
    run_all(&sb, "steward bloğu sözlük değil", true);
    // sayı biçimleri: sayıya çevrilemeyen chars, sözlük/liste chars
    put(
        &sb,
        "log.jsonl",
        would_log(&format!(
            r#"{{"ts":"{}","event":"would:z","name":"n","chars":[1]}}"#,
            local_stamp(now() - 600.0)
        ))
        .as_bytes(),
    );
    run_all(&sb, "liste chars", true);
    // dizin
    fs::remove_file(sdir(&sb).join("log.jsonl.1")).unwrap();
    fs::remove_file(sdir(&sb).join("log.jsonl")).unwrap();
    fs::create_dir(sdir(&sb).join("log.jsonl")).unwrap();
    run_all(&sb, "günlük dizin", true);
}

#[test]
fn dry_report_other_timezone() {
    let sb = Sandbox::new();
    put(&sb, "log.jsonl", would_log("").as_bytes());
    for tz in ["UTC", "America/New_York", "Asia/Kolkata"] {
        for args in [
            &["steward", "dry-report"][..],
            &["steward", "dry-report", "--hours", "6"],
        ] {
            let mut p = sb.cmd(&py_cops());
            p.env("TZ", tz).args(args);
            let mut r = sb.cmd(&bin());
            r.env("TZ", tz).args(args);
            same(
                &p.output().unwrap(),
                &r.output().unwrap(),
                &format!("{tz} {args:?}"),
            );
        }
    }
}

#[test]
fn dry_report_odd_hours_are_delegated() {
    let sb = Sandbox::new();
    put(&sb, "log.jsonl", would_log("").as_bytes());
    for h in [
        "1e1", "-1", ".5", "5.", "+5", "5_0", " 5", "nan", "inf", "1234567", "0x10", "٣", "5.5.5",
        "",
    ] {
        check(&sb, &["steward", "dry-report", "--hours", h], false, "saat");
    }
    for args in [
        &["steward", "dry-report", "--hours=5"][..],
        &["steward", "dry-report", "--hour", "5"],
        &["steward", "dry-report", "--hours"],
        &["steward", "dry-report", "x"],
    ] {
        check(&sb, args, false, "dry-report biçimleri");
    }
}

#[test]
fn persona_parity() {
    let sb = Sandbox::new();
    let set = |body: &[u8]| fs::write(sb.state().join("settings.json"), body).unwrap();
    // ayar yok: paketlenmiş dosya
    // paketlenmiş persona için Python ağacı (`COPS_PY`) gerekir: Python'suz koşuda devir
    check(&sb, &["steward", "persona"], false, "ayar yok");
    for (name, body, rust) in [
        ("boş ayar", &br#"{}"#[..], false),
        (
            "override",
            r#"{"steward_persona_text":"  Ben özel persona.\n\nİkinci satır ş  \n"}"#.as_bytes(),
            true,
        ),
        (
            "yalnız boşluk",
            br#"{"steward_persona_text":"  \n\t "}"#,
            false,
        ),
        ("boş dize", br#"{"steward_persona_text":""}"#, false),
        ("null", br#"{"steward_persona_text":null}"#, false),
        ("sıfır", br#"{"steward_persona_text":0}"#, false),
        ("false", br#"{"steward_persona_text":false}"#, false),
        ("boş liste", br#"{"steward_persona_text":[]}"#, false),
        ("sayı", br#"{"steward_persona_text":5}"#, false),
        ("liste", br#"{"steward_persona_text":["x"]}"#, false),
        (
            "kaçışlar",
            br#"{"steward_persona_text":"a\r\nb\u00a0\u2003"}"#,
            true,
        ),
        (
            "yalnız NBSP",
            br#"{"steward_persona_text":"\u00a0\u2003\u001f"}"#,
            false,
        ),
        ("bozuk ayar", br#"{"steward_persona_text":"x""#, false),
        ("nesne olmayan", br#"[1]"#, false),
        (
            "BOM",
            b"\xef\xbb\xbf{\"steward_persona_text\":\"b\"}",
            false,
        ),
        ("UTF-8 değil", b"{\"steward_persona_text\":\"\xff\"}", false),
        ("vekil", br#"{"steward_persona_text":"\ud800"}"#, false),
    ] {
        set(body);
        check(&sb, &["steward", "persona"], rust, name);
    }
}

#[test]
fn identity_env_and_help_are_delegated() {
    let sb = Sandbox::new();
    // Bu test yükte dakikalarca sürer (her argüman iki süreç): dakika/saat kovasındaki yaş koşu sırasında sınır geçer.
    // Yaş biçimleri başka testlerde sınanır; burada gün kovası.
    let day = 2.0 * 86400.0;
    put(
        &sb,
        "questions.json",
        questions_aged(day, day, day).as_bytes(),
    );
    put(&sb, "ideas.json", normal_ideas().as_bytes());
    put(
        &sb,
        "log.jsonl",
        (0..5)
            .map(|i| log_line(i) + "\n")
            .collect::<String>()
            .as_bytes(),
    );
    for args in [
        // `-s default`/`--steward=default` F1'den beri Rust'ta (tests/steward_sid.rs)
        &["steward", "-s", "zz", "questions"][..],
        &["steward", "-s", "Zz", "persona"],
        &["steward", "questions", "-h"],
        &["steward", "questions", "--help"],
        &["steward", "questions", "--al"],
        &["steward", "questions", "--all", "--all"],
        &["steward", "questions", "x"],
        &["steward", "ideas", "--al"],
        &["steward", "ideas", "-a"],
        &["steward", "log", "-h"],
        &["steward", "persona", "-h"],
        &["steward", "dry-report", "-h"],
        &["steward", "--all", "questions"],
        &["steward", "quest"],
        &["steward", "--bogus"],
    ] {
        check(&sb, args, false, "kimlik/yardım");
    }
    // COPS_STEWARD ortamı
    for v in ["default", "zz", "  ", "Bad!", ""] {
        for args in [
            &["steward", "questions"][..],
            &["steward", "log"],
            &["steward", "persona"],
        ] {
            let mut p = sb.cmd(&py_cops());
            p.env("COPS_STEWARD", v).args(args);
            let mut r = sb.cmd(&bin());
            r.env("COPS_STEWARD", v).args(args);
            same(
                &p.output().unwrap(),
                &r.output().unwrap(),
                &format!("COPS_STEWARD={v:?} {args:?}"),
            );
        }
    }
    // yazan alt komutlar Python'a gider (Python'suz devir hatası) ve hiçbir dosya yazılmaz
    let before = snapshot(&sb.state());
    for args in [
        &["steward", "answer", "q1", "x"][..],
        &["steward", "fix-answered-by"],
        &["steward", "up", "--dry-run", "--dry-run"],
        &["steward", "summary", "--save", "--save"],
        &["steward", "status"],
        &["steward", "brain", "start", "stop"],
        &["steward", "directive"],
        &["steward", "directive", "a", "--did=x"],
        &["steward"],
    ] {
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(args);
        assert_eq!(c.output().unwrap().status.code(), Some(125), "{args:?}");
    }
    assert_eq!(before, snapshot(&sb.state()), "Rust yazdı");
}

/// db kipinde belge DB'den okunur (dosya AYNA): dosyayı farklı yaz, iki taraf da DB'yi görmeli.
fn db_write(sb: &Sandbox, name: &str, json: &str) {
    let code = format!(
        "import json,sys\nfrom claudeops import steward as sw\nsw._save_json(sw.{name}, json.loads(sys.argv[1]))\n"
    );
    let o = Command::new("/usr/bin/python3")
        .current_dir(repo().join("py"))
        .env_clear()
        .env("HOME", sb.home())
        .env("CLAUDEOPS_DIR", sb.state())
        .env("CLAUDEOPS_EXTENSIONS", "off")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .args(["-c", &code, json])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn db_mode_reads_the_database() {
    let sb = Sandbox::new();
    fs::write(
        sb.state().join("settings.json"),
        br#"{"store_backend":"db"}"#,
    )
    .unwrap();
    let qs = format!(
        r#"[{{"id":"d1","project":"cops","text":"DB sorusu ş","created_at":{},"status":"open","options":["a","b"]}},
            {{"id":"d2","project":"x","text":"DB cevaplı","created_at":{},"status":"answered","answer":"ok","delivered_at":5}}]"#,
        ago_fix(5000.0),
        ago_fix(400000.0)
    );
    db_write(&sb, "QUESTIONS_JSON", &qs);
    db_write(
        &sb,
        "IDEAS_JSON",
        r#"[{"id":"di1","text":"DB fikri","created_at":1,"status":"new","project":"ç"}]"#,
    );
    all_read(&sb, "db kipi (dosya=ayna)", true);
    // dosya aynası DB'den farklı: doğruluk kaynağı DB
    put(&sb, "questions.json", b"[]");
    put(
        &sb,
        "ideas.json",
        br#"[{"id":"x","text":"dosya","created_at":1}]"#,
    );
    all_read(&sb, "db kipi (dosya farklı)", true);
    // dosya bozuk: db kipinde yine DB
    put(&sb, "questions.json", b"{bozuk");
    all_read(&sb, "db kipi (dosya bozuk)", true);
    // dosya silinmiş
    fs::remove_file(sdir(&sb).join("questions.json")).unwrap();
    fs::remove_file(sdir(&sb).join("ideas.json")).unwrap();
    all_read(&sb, "db kipi (dosya yok)", true);
    // günlük db kipinde de dosyadan
    put(
        &sb,
        "log.jsonl",
        (0..3)
            .map(|i| log_line(i) + "\n")
            .collect::<String>()
            .as_bytes(),
    );
    check(&sb, &["steward", "log"], true, "db kipi günlük");
}

#[test]
fn dual_mode_and_odd_backend() {
    let sb = Sandbox::new();
    for mode in ["dual", "files", "bogus", ""] {
        fs::write(
            sb.state().join("settings.json"),
            format!(r#"{{"store_backend":"{mode}"}}"#),
        )
        .unwrap();
        put(&sb, "questions.json", normal_questions().as_bytes());
        put(&sb, "ideas.json", normal_ideas().as_bytes());
        for args in [
            &["steward", "questions"][..],
            &["steward", "ideas", "--all"],
        ] {
            let py = sb.run(&py_cops(), args);
            let rs = sb.run(&bin(), args);
            same(&py, &rs, &format!("{mode}: {args:?}"));
        }
    }
    // dual + bozuk ayna: Python kanıt yedeği alır, Rust devreder
    fs::write(
        sb.state().join("settings.json"),
        br#"{"store_backend":"dual"}"#,
    )
    .unwrap();
    put(&sb, "questions.json", b"[{bozuk");
    let mut c = sb.cmd(&bin());
    c.env("COPS_PY", "/yok/cops").args(["steward", "questions"]);
    assert_eq!(c.output().unwrap().status.code(), Some(125));
}

#[test]
fn corrupt_or_odd_settings_are_delegated() {
    for (name, body) in [
        ("bozuk", &b"{\"x\":"[..]),
        ("nesne olmayan", b"[1,2]"),
        ("UTF-8 değil", b"{\"x\":\"\xff\"}"),
        ("BOM", b"\xef\xbb\xbf{}"),
        ("vekil", br#"{"x":"\ud800"}"#),
    ] {
        let sb = Sandbox::new();
        fs::write(sb.state().join("settings.json"), body).unwrap();
        put(&sb, "questions.json", normal_questions().as_bytes());
        put(&sb, "log.jsonl", log_line(1).as_bytes());
        for args in [
            &["steward", "questions"][..],
            &["steward", "log"],
            &["steward", "persona"],
            &["steward", "dry-report"],
        ] {
            let mut c = sb.cmd(&bin());
            c.env("COPS_PY", "/yok/cops").args(args);
            assert_eq!(
                c.output().unwrap().status.code(),
                Some(125),
                "{name} {args:?}"
            );
        }
    }
}

#[test]
fn read_modes_run_without_python_and_write_nothing() {
    let sb = Sandbox::new();
    put(
        &sb,
        "questions.json",
        r#"[{"id":"q1","project":"cops","text":"Tamam mı?","created_at":0,"status":"open","options":["evet","hayır"]},
             {"id":"q2","project":"","text":"c","created_at":0,"status":"answered","answer":"x","delivered_at":2}]"#.as_bytes(),
    );
    put(
        &sb,
        "ideas.json",
        br#"[{"id":"i1","text":"f","created_at":1,"status":"new","reason":"r"}]"#,
    );
    put(
        &sb,
        "log.jsonl",
        br#"{"ts":"2026-12-01T10:00:00","event":"tick","n":1}"#,
    );
    let before = snapshot(&sb.state());
    let run = |args: &[&str]| {
        let mut c = sb.cmd(&bin());
        c.env("COPS_PY", "/yok/cops").args(args);
        let o = c.output().unwrap();
        (
            o.status.code(),
            String::from_utf8(o.stdout).unwrap(),
            o.stderr.is_empty(),
        )
    };
    assert_eq!(
        run(&["steward", "questions"]),
        (
            Some(0),
            "? [q1] cops (-): Tamam mı?\n    1) evet  2) hayır\n".into(),
            true
        )
    );
    assert_eq!(
        run(&["steward", "questions", "--all"]).1,
        "? [q1] cops (-): Tamam mı?\n    1) evet  2) hayır\n✓ [q2] - (-): c\n    → x\n"
    );
    assert_eq!(
        run(&["steward", "ideas"]),
        (
            Some(0),
            "[i1] new     -                f  (neden: r)\n".into(),
            true
        )
    );
    assert_eq!(
        run(&["steward", "log"]),
        (
            Some(0),
            "2026-12-01T10:00:00  tick             {\"n\": 1}\n".into(),
            true
        )
    );
    assert_eq!(
        run(&["steward", "dry-report"]),
        (Some(0), "Son 72 saatte `would:*` olayı yok.\n".into(), true)
    );
    assert_eq!(before, snapshot(&sb.state()));
}
