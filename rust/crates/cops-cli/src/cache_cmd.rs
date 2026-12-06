//! `cops cache` (CLI-1): istem önbelleği soğuk uyanış raporu (Python `commands/cache.py` + `cache_report.py`). Yalnız okur.
//!
//! Python'a devir (hiçbir şey yazılmaz): tanınmayan/belirsiz argüman biçimi; Python'un davranışını Rust'ın birebir taklit
//! edemediği satır içeriği (`NaN`/`Infinity`/tek başına vekil, `fromisoformat`ın kabul ettiği ama `YYYY-MM-DDTHH:MM:SS[.fff[fff]]Z`
//! dışındaki zaman damgaları, dizgi olmayan `model`/`requestId`, nesne olmayan JSON satırı); UTF-8 olmayan dizin adı;
//! `%g` biçiminin sınırı dışındaki `--days`.

use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;

const ASSISTANT: &[u8] = b"\"type\":\"assistant\"";
const TITLE: &[u8] = b"\"type\":\"custom-title\"";

/// (üst sınır sn, etiket); son kova sonsuz.
const GAP_BUCKETS: [(Option<i64>, &str); 8] = [
    (Some(300), "< 5 dk"),
    (Some(1800), "5-30 dk"),
    (Some(3300), "30-55 dk"),
    (Some(3600), "55-60 dk (kıl payı)"),
    (Some(7200), "1-2 sa (SOĞUK)"),
    (Some(43200), "2-12 sa (SOĞUK)"),
    (Some(172800), "12-48 sa (SOĞUK)"),
    (None, "> 48 sa (SOĞUK)"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct CacheArgs {
    pub days: f64,
    pub top: i64,
    pub ttl: i64,
    pub project: String,
    pub exclude_remote: bool,
}

fn plain_int(v: &str) -> Option<i64> {
    let d = v.strip_prefix('-').unwrap_or(v);
    if d.is_empty() || d.len() > 9 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}

pub(crate) fn plain_days(v: &str) -> Option<f64> {
    let (i, f) = v.split_once('.').unwrap_or((v, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if i.is_empty() || i.len() > 6 || f.len() > 6 || !digits(i) || !digits(f) || v.ends_with('.') {
        return None;
    }
    let d: f64 = v.parse().ok()?;
    // `%g` (6 anlamlı hane) bu aralıkta üstel biçime düşmez
    (d == 0.0 || (0.001..99999.0).contains(&d)).then_some(d)
}

/// `None` = Python'a.
pub fn parse(args: &[String]) -> Option<CacheArgs> {
    let mut a = CacheArgs {
        days: 7.0,
        top: 10,
        ttl: 3600,
        project: String::new(),
        exclude_remote: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--exclude-remote" => a.exclude_remote = true,
            f @ ("--days" | "--top" | "--ttl" | "--project") => {
                let v = args.get(i + 1)?;
                i += 1;
                match f {
                    "--days" => a.days = plain_days(v)?,
                    "--top" => a.top = plain_int(v)?,
                    "--ttl" => a.ttl = plain_int(v)?,
                    _ => {
                        if v.starts_with('-') {
                            return None;
                        }
                        a.project = v.clone();
                    }
                }
            }
            _ => return None,
        }
        i += 1;
    }
    Some(a)
}

#[derive(Debug, Clone)]
struct Req {
    t: f64,
    model: String,
    write: i128,
    read: i128,
}

struct Transcript {
    name: String,
    reqs: Vec<Req>,
}

#[derive(Default, Clone)]
struct Tally {
    requests: u64,
    cold: u64,
    cold_write: i128,
    switch_write: i128,
    warm_write: i128,
    read: i128,
    gaps_cold: Vec<f64>,
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_none_or(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python `isinstance(v, int) and not bool` ve değeri; `Err(())` = tam sayı gibi ama Rust'ın temsil edemediği (devir).
fn py_int(v: Option<&Value>) -> Result<Option<i128>, ()> {
    match v {
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(Some(i128::from(i)))
            } else if let Some(u) = n.as_u64() {
                Ok(Some(i128::from(u)))
            } else {
                let f = n.as_f64().unwrap_or(0.0);
                if f.fract() == 0.0 && f.abs() >= 9e18 {
                    Err(())
                } else {
                    Ok(None)
                }
            }
        }
        _ => Ok(None),
    }
}

/// `YYYY-MM-DDTHH:MM:SS[.fff|.ffffff]Z` -> epoch; `Ok(None)` = Python `fromisoformat` da None verir (geçersiz tarih/saat),
/// `Err` = başka biçim (devir).
fn parse_ts(s: &str) -> Result<Option<f64>, ()> {
    let b = s.as_bytes();
    let n = b.len();
    if !s.is_ascii() || n < 20 || b[n - 1] != b'Z' {
        return Err(());
    }
    let frac_len = match n {
        20 => 0,
        24 if b[19] == b'.' => 3,
        27 if b[19] == b'.' => 6,
        _ => return Err(()),
    };
    let fixed = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if fixed.iter().any(|(i, c)| b[*i] != *c) {
        return Err(());
    }
    let num = |a: usize, z: usize| -> Result<i64, ()> {
        let t = &s[a..z];
        if t.bytes().all(|c| c.is_ascii_digit()) {
            t.parse().map_err(|_| ())
        } else {
            Err(())
        }
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let micro = if frac_len == 0 {
        0
    } else {
        num(20, 20 + frac_len)? * if frac_len == 3 { 1000 } else { 1 }
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=9999).contains(&y)
        || !(1..=12).contains(&mo)
        || d < 1
        || d > dim[(mo - 1) as usize]
        || h > 23
        || mi > 59
        || sec > 59
    {
        return Ok(None);
    }
    // gün sayısı (1970-01-01'e göre), Howard Hinnant civil_from_days tersi
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let total_micro = ((days * 86_400 + h * 3600 + mi * 60 + sec) * 1_000_000) + micro;
    Ok(Some(total_micro as f64 / 1e6))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Python `json.loads`un kabul edip serde_json'un reddedebileceği içerik şüphesi.
fn python_might_accept(line: &[u8]) -> bool {
    contains(line, b"NaN")
        || contains(line, b"Infinity")
        || line
            .windows(3)
            .any(|w| w[0] == b'\\' && (w[1] | 0x20) == b'u' && w[2] != b'0')
        || line.iter().filter(|b| **b == b'[' || **b == b'{').count() > 100
}

/// Transkripti okur. `Err` = Python'a devret.
fn read_transcript(path: &Path) -> Result<Transcript, ()> {
    let stem = path.file_stem().and_then(|s| s.to_str()).ok_or(())?;
    let mut tr = Transcript {
        name: stem.chars().take(8).collect(),
        reqs: Vec::new(),
    };
    let Ok(f) = std::fs::File::open(path) else {
        return Ok(tr);
    };
    let mut rd = BufReader::new(f);
    let mut line = Vec::new();
    let mut last: Option<(Option<String>, String, i128, i128, i128)> = None;
    loop {
        line.clear();
        match rd.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let is_title = contains(&line, TITLE);
        if !is_title && !contains(&line, ASSISTANT) {
            continue;
        }
        let obj: Value = match serde_json::from_slice(&line) {
            Ok(v) => v,
            Err(_) if python_might_accept(&line) => return Err(()),
            Err(_) => continue,
        };
        let Value::Object(obj) = obj else {
            return Err(());
        };
        if is_title {
            if let Some(Value::String(t)) = obj.get("customTitle") {
                if !t.is_empty() {
                    tr.name.clone_from(t);
                }
            }
            continue;
        }
        if obj.get("type") != Some(&Value::String("assistant".into())) {
            continue;
        }
        if obj.get("isSidechain").is_some_and(truthy) {
            continue;
        }
        let Some(Value::Object(msg)) = obj.get("message") else {
            continue;
        };
        match msg.get("model") {
            None | Some(Value::Null) => continue,
            Some(Value::String(m)) if m.is_empty() || m == "<synthetic>" => continue,
            _ => {}
        }
        let Some(Value::Object(usage)) = msg.get("usage") else {
            continue;
        };
        let get = |k: &str| py_int(usage.get(k));
        let (fresh, write, read) = (
            get("input_tokens")?,
            get("cache_creation_input_tokens")?,
            get("cache_read_input_tokens")?,
        );
        let tokens: i128 = [fresh, write, read].iter().flatten().sum();
        if tokens <= 0 {
            continue;
        }
        let epoch = match obj.get("timestamp") {
            Some(Value::String(s)) => match parse_ts(s)? {
                Some(e) => e,
                None => continue,
            },
            _ => continue,
        };
        let Some(Value::String(model)) = msg.get("model") else {
            return Err(());
        };
        let pos = |v: Option<i128>| v.filter(|x| *x > 0).unwrap_or(0);
        let rid = match obj.get("requestId") {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            None => None,
            Some(v) if !truthy(v) => None,
            _ => return Err(()),
        };
        let key = (rid, model.clone(), pos(fresh), pos(write), pos(read));
        if last.as_ref() == Some(&key) {
            continue;
        }
        tr.reqs.push(Req {
            t: epoch,
            model: model.clone(),
            write: key.3,
            read: key.4,
        });
        last = Some(key);
    }
    Ok(tr)
}

/// `Err` = Python'a devret.
fn scan(root: &Path, a: &CacheArgs, now: f64) -> Result<Vec<Transcript>, ()> {
    let cutoff = now - a.days * 86400.0;
    let mut out = Vec::new();
    if !root.is_dir() {
        return Ok(out);
    }
    let mut dirs: Vec<_> = std::fs::read_dir(root)
        .map_err(|_| ())?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    let mut names = Vec::new();
    for d in &dirs {
        names.push(
            d.file_name()
                .and_then(|n| n.to_str())
                .ok_or(())?
                .to_string(),
        );
    }
    dirs.sort_by(|x, y| x.file_name().cmp(&y.file_name()));
    for d in dirs {
        let name = d.file_name().and_then(|n| n.to_str()).ok_or(())?;
        if !d.is_dir() || (!a.project.is_empty() && !name.contains(&a.project)) {
            continue;
        }
        if a.exclude_remote && name.contains("-remote-") {
            continue;
        }
        let mut files: Vec<_> = std::fs::read_dir(&d)
            .map(|r| r.filter_map(Result::ok).map(|e| e.path()).collect())
            .unwrap_or_default();
        files.retain(|p| {
            p.file_name()
                .is_some_and(|n| n.as_encoded_bytes().ends_with(b".jsonl"))
        });
        for p in &files {
            p.file_name().and_then(|n| n.to_str()).ok_or(())?;
        }
        files.sort_by(|x, y| x.file_name().cmp(&y.file_name()));
        for p in files {
            let Ok(meta) = std::fs::metadata(&p) else {
                continue;
            };
            let Ok(m) = meta.modified() else { continue };
            let since = m.duration_since(std::time::UNIX_EPOCH).map_err(|_| ())?;
            let mtime = since.as_secs() as f64 + f64::from(since.subsec_nanos()) * 1e-9;
            if mtime < cutoff {
                continue;
            }
            let tr = read_transcript(&p)?;
            if tr.reqs.len() > 1 {
                out.push(tr);
            }
        }
    }
    Ok(out)
}

fn human(n: i128) -> String {
    let n = n as f64;
    for (unit, size) in [("G", 1e9), ("M", 1e6), ("K", 1e3)] {
        if n.abs() >= size {
            return format!("{:.1}{unit}", n / size).replace(".0", "");
        }
    }
    format!("{}", n as i128)
}

fn hours(sec: f64) -> String {
    if sec >= 3600.0 {
        format!("{:.1} sa", sec / 3600.0)
    } else {
        format!("{:.0} dk", sec / 60.0)
    }
}

fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

/// Python `f"{x:g}"` (yalnız [`plain_days`] aralığı).
pub(crate) fn fmt_g(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let exp = v.log10().floor() as i32;
    let prec = (5 - exp).max(0) as usize;
    let s = format!("{v:.prec$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn bucket_label(gap: f64) -> &'static str {
    for (upper, label) in GAP_BUCKETS {
        match upper {
            None => return label,
            Some(u) if gap < u as f64 => return label,
            _ => {}
        }
    }
    GAP_BUCKETS[7].1
}

fn pad_l(s: &str, w: usize) -> String {
    format!("{s:<w$}")
}

fn render(trs: &[Transcript], a: &CacheArgs) -> String {
    let ttl = a.ttl as f64;
    let mut total = Tally::default();
    let mut by_model: Vec<(String, Tally)> = Vec::new();
    let mut by_gap: HashMap<&'static str, [i128; 3]> = HashMap::new();
    let mut by_session: Vec<(String, Tally)> = Vec::new();
    for tr in trs {
        let mut ord = tr.reqs.clone();
        ord.sort_by(|x, y| x.t.total_cmp(&y.t));
        let mut sess = Tally::default();
        for w in ord.windows(2) {
            let (prev, cur) = (&w[0], &w[1]);
            let gap = (cur.t - prev.t).max(0.0);
            let cold = gap >= ttl;
            let switched = !cold && cur.model != prev.model;
            let mi = match by_model.iter().position(|(m, _)| *m == cur.model) {
                Some(i) => i,
                None => {
                    by_model.push((cur.model.clone(), Tally::default()));
                    by_model.len() - 1
                }
            };
            for t in [&mut total, &mut by_model[mi].1, &mut sess] {
                t.requests += 1;
                t.read += cur.read;
                if cold {
                    t.cold += 1;
                    t.cold_write += cur.write;
                    t.gaps_cold.push(gap);
                } else if switched {
                    t.switch_write += cur.write;
                } else {
                    t.warm_write += cur.write;
                }
            }
            let row = by_gap.entry(bucket_label(gap)).or_default();
            row[0] += 1;
            row[1] += cur.write;
            row[2] += cur.read;
        }
        by_session.push((tr.name.clone(), sess));
    }
    let mut out: Vec<String> = Vec::new();
    out.push(format!(
        "Prompt cache raporu: son {} gün, {} transkript, {} ana-zincir isteği (alt-ajan satırları ve her dosyanın ilk isteği sayılmaz).",
        fmt_g(a.days),
        trs.len(),
        total.requests
    ));
    out.push(format!(
        "TTL {} sn. SOĞUK UYANIŞ = aynı transkriptte bir önceki gerçek istekten bu yana >= TTL geçmiş istek; yazılan token o anda yeniden yazılan bağlamdır.",
        a.ttl
    ));
    if total.requests == 0 {
        out.push("(hiç istek çifti bulunamadı)".into());
        return out.join("\n");
    }
    let total_write = total.cold_write + total.switch_write + total.warm_write;
    let share = if total_write != 0 {
        100.0 * total.cold_write as f64 / total_write as f64
    } else {
        0.0
    };
    out.push(String::new());
    out.push(format!(
        "{:<22}{:>8}{:>7}{:>17}{:>17}{:>10}",
        "", "istek", "soğuk", "soğukta yazılan", "geçişte yazılan", "okunan"
    ));
    let mut models: Vec<&(String, Tally)> = by_model.iter().collect();
    models.sort_by_key(|kv| std::cmp::Reverse(kv.1.cold_write));
    let all = ("TÜM MODELLER".to_string(), total.clone());
    for (label, t) in std::iter::once(&all).chain(models) {
        let l: String = label.chars().take(21).collect();
        out.push(format!(
            "{}{:>8}{:>7}{:>17}{:>17}{:>10}",
            pad_l(&l, 22),
            t.requests,
            t.cold,
            human(t.cold_write),
            human(t.switch_write),
            human(t.read)
        ));
    }
    out.push(format!(
        "Soğuk uyanışlar yazılan tokenin %{:.0}'ini oluşturuyor (toplam yazma {}).",
        share,
        human(total_write)
    ));
    out.push(String::new());
    out.push(format!(
        "{:<26}{:>8}{:>10}{:>10}",
        "boşluk (önceki istekten)", "istek", "yazılan", "okunan"
    ));
    for (_, label) in GAP_BUCKETS {
        if let Some(r) = by_gap.get(label).filter(|r| r[0] != 0) {
            out.push(format!(
                "{}{:>8}{:>10}{:>10}",
                pad_l(label, 26),
                r[0],
                human(r[1]),
                human(r[2])
            ));
        }
    }
    if !total.gaps_cold.is_empty() {
        let mx = total.gaps_cold.iter().cloned().fold(f64::MIN, f64::max);
        out.push(format!(
            "Soğuk uyanış boşluğu: ortanca {}, en uzun {}.",
            hours(median(&total.gaps_cold)),
            hours(mx)
        ));
    }
    let mut ranked: Vec<&(String, Tally)> = by_session.iter().filter(|kv| kv.1.cold != 0).collect();
    ranked.sort_by_key(|kv| std::cmp::Reverse(kv.1.cold_write));
    let n = ranked.len() as i64;
    // Python dilim `[:top]`: negatif sayı sondan atar
    let keep = if a.top >= 0 {
        a.top.min(n)
    } else {
        (n + a.top).max(0)
    } as usize;
    ranked.truncate(keep);
    if !ranked.is_empty() {
        out.push(String::new());
        out.push(format!(
            "Soğukta en çok yazan oturumlar (ilk {}):",
            ranked.len()
        ));
        out.push(format!(
            "{:<28}{:>7}{:>10}{:>16}",
            "oturum", "soğuk", "yazılan", "ortanca boşluk"
        ));
        for (name, t) in ranked {
            let nm: String = name.chars().take(27).collect();
            out.push(format!(
                "{}{:>7}{:>10}{:>16}",
                pad_l(&nm, 28),
                t.cold,
                human(t.cold_write),
                hours(median(&t.gaps_cold))
            ));
        }
    }
    out.join("\n")
}

/// `projects`: `~/.claude/projects`; `now`: epoch sn. `Err` = Python'a devret.
pub fn run(a: &CacheArgs, projects: &Path, now: f64) -> Result<String, &'static str> {
    let trs = scan(projects, a, now)
        .map_err(|()| "transkript içeriği Rust'ın birebir taklit edemediği biçimde")?;
    Ok(format!("{}\n", render(&trs, a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parsing() {
        let a = parse(&s(&[
            "--days",
            "30",
            "--top",
            "-2",
            "--project",
            "abc",
            "--exclude-remote",
        ]))
        .unwrap();
        assert_eq!(
            (a.days, a.top, a.ttl, a.project.as_str(), a.exclude_remote),
            (30.0, -2, 3600, "abc", true)
        );
        assert!(parse(&s(&[])).is_some());
        for bad in [
            &["--days"][..],
            &["--days", "1e3"],
            &["--days", "inf"],
            &["--days", "0.0001"],
            &["--days=3"],
            &["--ttl", "x"],
            &["--project", "-x"],
            &["x"],
            &["--exclude"],
            &["-h"],
        ] {
            assert_eq!(parse(&s(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn python_number_formats() {
        for (v, want) in [
            (7.0, "7"),
            (0.5, "0.5"),
            (30.0, "30"),
            (1.25, "1.25"),
            (99998.5, "99998.5"),
            (0.001, "0.001"),
            (12.3456789, "12.3457"),
        ] {
            assert_eq!(fmt_g(v), want);
        }
        assert_eq!(human(0), "0");
        assert_eq!(human(999), "999");
        assert_eq!(human(1500), "1.5K");
        assert_eq!(human(2000), "2K");
        assert_eq!(human(100_000), "100K");
        assert_eq!(human(2_340_000_000), "2.3G");
        // `%.0f` yarıya yuvarlama Python (yarım çifte) ile aynı
        assert_eq!(hours(30.0), "0 dk");
        assert_eq!(hours(90.0), "2 dk");
        assert_eq!(hours(150.0), "2 dk");
        assert_eq!(hours(3600.0), "1.0 sa");
        assert_eq!(median(&[1.0, 4.0]), 2.5);
    }

    #[test]
    fn timestamps() {
        assert_eq!(parse_ts("1970-01-01T00:00:01Z"), Ok(Some(1.0)));
        assert_eq!(
            parse_ts("2026-10-09T05:16:41.123Z"),
            Ok(Some(1_791_523_001.123))
        );
        assert_eq!(
            parse_ts("2026-10-09T05:16:41.123456Z"),
            Ok(Some(1_791_523_001.123_456))
        );
        assert_eq!(parse_ts("2026-02-30T00:00:00Z"), Ok(None));
        assert_eq!(parse_ts("2026-10-09T24:00:00Z"), Ok(None));
        assert_eq!(parse_ts("2026-10-09T05:16:41.12Z"), Err(()));
        assert_eq!(parse_ts("2026-10-09 05:16:41Z"), Err(()));
        assert_eq!(parse_ts("2026-10-09T05:16:41+00:00"), Err(()));
    }
}
