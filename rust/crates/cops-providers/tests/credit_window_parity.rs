//! `ucli_cost._date_ms` / `credit_window` <-> `real::ledger::date_ms` / `cost::credit_window`, çok dilimli (yaz saati,
//! gece yarısı atlayan, yarım saat kaymalı, geçmişte kural değiştiren) Python kehaneti. Python `time.mktime` ve `round`
//! dilimin yerel saatine bağlıdır; süreç `TZ`si paralel testlerde değiştirilemez: bu ikili her dilim için `TZ` verilmiş
//! çocuk olarak yeniden koşar (kalıp `real_ledger::day_start_and_date_ms_match_python_across_dst`). `fam_ledger` (tek dilim,
//! sabit `now`) bunu tamamlar: burada `now` bitiş gününe göre değişir (geçmiş/yarım gün/tam gün/0,05 yuvarlama kenarı),
//! `credit_total_usd` sıfır/negatif/küçük, harcama negatif/aşan, bozuk ve sıra dışı tarih dizeleri.
use cops_providers::cost;
use cops_providers::real::ledger;
use cops_providers::settings::UcliCostConfig;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

const MARK: &str = "COPS_TEST_CREDIT_CHILD";
const TZS: [&str; 11] = [
    "UTC",
    "Europe/Berlin",
    "Europe/Istanbul",
    "America/New_York",
    "America/Havana",
    "America/Santiago",
    "America/Sao_Paulo",
    "Australia/Lord_Howe",
    "Asia/Kolkata",
    "Asia/Tehran",
    "Pacific/Apia",
];

/// `_date_ms` girdileri (bozuk, sınır, Unicode, boşluk, alt çizgi, taşma, yaz saati geçiş günleri).
fn day_strings() -> Vec<String> {
    let mut v: Vec<String> = [
        "2026-11-22",
        "2026-12-01",
        "2026-02-31",
        "2026-13-01",
        "2026-00-00",
        "2026-01-00",
        "2026-00-01",
        "0001-01-01",
        "0000-01-01",
        "9999-12-31",
        "10000-01-01",
        "1900-01-01",
        "1969-12-31",
        "1970-01-01",
        "1970-01-02",
        "2038-01-19",
        "2100-02-29",
        "2024-02-29",
        "2026-1-1",
        "2026-01-1",
        "+2026-+1-+1",
        " 2026- 1 -1 ",
        "2026-11",
        "2026",
        "a-b-c",
        "",
        "-",
        "--",
        "---",
        "2026-11-22-1",
        "-1-1-1",
        "2026--1-1",
        "٢٠٢٦-١١-٢٢",
        "２０２６-１１-２２",
        "2_026-1_1-2",
        "2026_-1-1",
        "2026-1-1_",
        "_2026-1-1",
        "1e3-1-1",
        "0x10-1-1",
        "2026-11-22\n",
        "\n2026-11-22",
        "2026-11-22 ",
        "2026-11-22\u{a0}",
        "2026-11-22\t",
        "2026-１１-22",
        "999999999999-1-1",
        "99999999999999999999-1-1",
        "2026-99999999999999999999-1-1",
        "2026-1-99999999999999999999",
        "-2026-1-1",
        "2026-1.5-1",
        "2026-1-1.0",
        "2026-1e1-1",
        "2026-١-١",
        "nan-1-1",
        "inf-1-1",
        "2026-11-22T00:00",
        "2026/11/22",
        "20261122",
        "2026.11.22",
        // yaz saati geçiş günleri (gece yarısı atlanan/yinelenen dilimler dahil)
        "2026-03-29",
        "2026-10-25",
        "2026-03-08",
        "2026-11-01",
        "2026-03-14",
        "2026-03-15",
        "2026-09-06",
        "2026-09-05",
        "2026-04-05",
        "2026-04-04",
        "2026-10-04",
        "2026-10-03",
        "2011-12-30",
        "2011-12-29",
        "2011-12-31",
        "2019-02-17",
        "2018-11-04",
        "2022-09-21",
        "2022-09-22",
        "2026-06-30",
        "2026-12-31",
        "2026-01-01",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    v.push("2026-11-22".repeat(3));
    v
}

/// `now`un bitiş gününe (ya da sabit tabana) göre kayması, gün.
const OFFSETS: [f64; 19] = [
    -400.0, -1.0, -0.5, -1e-9, 0.0, 1e-6, 0.00001, 0.049, 0.05, 0.0500001, 0.25, 0.5, 0.999, 1.0,
    1.0001, 1.5, 2.5, 7.123456, 100.55,
];
/// Kredi toplamı ve harcama çiftleri.
const MONEY: [(f64, f64); 9] = [
    (0.0, 0.0),
    (-5.0, 1.0),
    (10.0, 0.0),
    (10.0, 12.0),
    (162.5, 3.0),
    (162.5, 162.5),
    (1e6, 0.5),
    (0.01, -3.0),
    (123.456, 0.005),
];
const UNTILS: [&str; 15] = [
    "",
    "2026-12-01",
    "2026-11-22",
    "2027-03-28",
    "2026-10-25",
    "2026-03-08",
    "bozuk",
    "2026-13-45",
    "2026-02-31",
    "٢٠٢٦-١٢-٠١",
    "2026-12-1",
    " 2026-12-01 ",
    "2026-12-01\n",
    "0001-01-01",
    "9999-12-31",
];
const SINCES: [&str; 3] = ["", "2026-11-22", "bozuk"];
const FALLBACK_NOW: f64 = 1_795_341_600.0;

const ORACLE: &str = r#"
import json, sys, time
sys.path.insert(0, sys.argv[1] + "/py")
from claudeops import ucli_cost as c
spec = json.loads(sys.stdin.read())
days = [[d, c._date_ms(d), c._date_ms(d, end=True)] for d in spec["days"]]
wins = []
for until, since, total, spent, off in spec["windows"]:
    end_ms = c._date_ms(until, end=True) if until else 0.0
    base = end_ms / 1000.0 if end_ms > 0 else spec["fallback"]
    now = base + off * 86400.0
    cfg = {"credit_total_usd": total, "credit_since": since, "credit_until": until}
    wins.append([now, c.credit_window(cfg, spent, now)])
print(json.dumps({"tz": list(time.tzname), "days": days, "wins": wins}))
"#;

fn windows() -> Vec<Value> {
    let mut w = Vec::new();
    for (ui, until) in UNTILS.iter().enumerate() {
        for (oi, off) in OFFSETS.iter().enumerate() {
            let (total, spent) = MONEY[(ui + oi) % MONEY.len()];
            let since = SINCES[(ui * 7 + oi) % SINCES.len()];
            w.push(json!([until, since, total, spent, off]));
            // aynı (bitiş, kayma) için ikinci para çifti: bütçe kolu farklı çıksın
            let (total, spent) = MONEY[(ui + oi + 4) % MONEY.len()];
            w.push(json!([until, since, total, spent, off]));
        }
    }
    w
}

fn child() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let tmp = tempfile::tempdir().unwrap();
    let days = day_strings();
    let windows = windows();
    let spec = json!({"days": days, "windows": windows, "fallback": FALLBACK_NOW});
    let mut c = Command::new("python3")
        .args(["-I", "-c", ORACLE, repo.to_str().unwrap()])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", tmp.path().join("home"))
        .env("CLAUDEOPS_DIR", tmp.path().join("state"))
        .env("TZ", std::env::var("TZ").unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let out = c.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let want: Value = serde_json::from_slice(&out.stdout).unwrap();
    let tz = std::env::var("TZ").unwrap();
    // bugün yaz saati uygulayan dilimlerde tzname iki farklı ad verir; diğerleri (İstanbul, Kolkata, Sao Paulo, Tahran,
    // Apia) YALNIZ geçmiş kural değişikliği/ofset sınaması içindir
    if [
        "Europe/Berlin",
        "America/New_York",
        "America/Havana",
        "America/Santiago",
        "Australia/Lord_Howe",
    ]
    .contains(&tz.as_str())
    {
        assert_ne!(want["tz"][0], want["tz"][1], "{tz}: dilimde yaz saati yok");
    }
    let mut compared = 0;
    // kenarlar gerçekten sınanıyor: bozuk tarih (0) ve geçerli tarih birlikte, bütçe kolu açık/kapalı
    let days_arr = want["days"].as_array().unwrap();
    let zero = days_arr
        .iter()
        .filter(|r| r[1].as_f64() == Some(0.0))
        .count();
    assert!(
        zero >= 15 && zero < days_arr.len() - 50,
        "{zero}/{}",
        days_arr.len()
    );
    let wins = want["wins"].as_array().unwrap();
    let with = |k: &str| wins.iter().filter(|w| w[1].get(k).is_some()).count();
    assert!(
        with("daily_budget_usd") >= 50 && with("days_left") >= 300,
        "{} {}",
        with("daily_budget_usd"),
        with("days_left")
    );
    assert!(
        wins.iter()
            .filter(|w| w[1].get("days_left").is_some() && w[1].get("daily_budget_usd").is_none())
            .count()
            >= 100
    );
    for row in want["days"].as_array().unwrap() {
        let day = row[0].as_str().unwrap();
        assert_eq!(
            ledger::date_ms(day, false),
            row[1].as_f64().unwrap(),
            "{tz} {day:?}"
        );
        assert_eq!(
            ledger::date_ms(day, true),
            row[2].as_f64().unwrap(),
            "{tz} {day:?} son"
        );
        compared += 2;
    }
    for (spec, got) in windows.iter().zip(want["wins"].as_array().unwrap()) {
        let s = spec.as_array().unwrap();
        let cfg = UcliCostConfig {
            daily_cap_usd: 0.0,
            cache_ttl: "1h",
            credit_total_usd: s[2].as_f64().unwrap(),
            credit_since: s[1].as_str().unwrap().to_string(),
            credit_until: s[0].as_str().unwrap().to_string(),
            cap_problem: None,
        };
        let now = got[0].as_f64().unwrap();
        let rs = Value::Object(cost::credit_window(
            &cfg,
            s[3].as_f64().unwrap(),
            now,
            &|d| ledger::date_ms(d, true),
        ));
        assert_eq!(rs, got[1], "{tz} {spec} now={now}");
        compared += 1;
    }
    println!(
        "kredi karşılaştırıldı {tz} {compared} (tarih {} + pencere {}; bütçeli {}, bozuk tarih {zero})",
        days_arr.len(),
        wins.len(),
        with("daily_budget_usd")
    );
}

#[test]
fn date_ms_and_credit_window_match_python_across_zones() {
    if std::env::var_os(MARK).is_some() {
        child();
        return;
    }
    assert!(day_strings().len() >= 80 && windows().len() >= 200);
    for tz in TZS {
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "date_ms_and_credit_window_match_python_across_zones",
                "--nocapture",
            ])
            .env(MARK, "1")
            .env("TZ", tz)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("kredi karşılaştırıldı"),
            "{tz}: {text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
