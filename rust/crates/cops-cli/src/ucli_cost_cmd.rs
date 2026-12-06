//! `cops ucli-cost` (CLI-1): ucli harcama özeti + hız (Python `commands/ucli_cost_cmd.py` + `ucli_cost.rate_by_session` /
//! `per_session_usd`). Yalnız okur. Fiyat/satır mantığı `cops-review-core` (Python `review._scan_usage` eşi).
//!
//! Python'a devir (hiçbir şey yazılmaz): tanınmayan/belirsiz argüman (`--window=5`, kısaltma, üstel/negatif sayı, `%g`
//! sınırı dışı değer); UTF-8 olmayan dosya adı; çözülemeyen durum dizini; günlük taramasında okuma hatası.

use cops_review_core::report::usage_cost_usd;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Atlanan bozuk kayıt görüldü mü: Python bunu `diag.log`a yazar; Rust yazmaz, komut Python'a devredilir.
static BAD_SEEN: AtomicBool = AtomicBool::new(false);

fn bad_sink(_what: &str, _key: &str) {
    BAD_SEEN.store(true, Ordering::SeqCst);
}

/// `ucli_cost.CACHE_1H_WRITE_MULT`: komut çarpanı AYARDAN okumaz, sabit 1,6 kullanır.
const WRITE_MULT: f64 = 1.6;

#[derive(Debug, Clone, PartialEq)]
pub struct CostArgs {
    pub json: bool,
    pub window: f64,
    pub by_session: bool,
}

/// `None` = Python'a.
pub fn parse(args: &[String]) -> Option<CostArgs> {
    let mut a = CostArgs {
        json: false,
        window: 60.0,
        by_session: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => a.json = true,
            "--by-session" => a.by_session = true,
            "--window" => {
                i += 1;
                a.window = crate::cache_cmd::plain_days(args.get(i)?)?;
            }
            _ => return None,
        }
        i += 1;
    }
    Some(a)
}

extern "C" {
    fn tzset();
}

/// Python `ucli_cost._day_start_ms`: yerel günün başı (ms).
fn day_start_ms(now: f64) -> Option<f64> {
    // SAFETY: `tm` sıfırlanmış, işaretçiler yığındaki yerelleri gösterir.
    unsafe {
        tzset();
        let t = now as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        tm.tm_hour = 0;
        tm.tm_min = 0;
        tm.tm_sec = 0;
        tm.tm_wday = 0;
        tm.tm_yday = 0;
        tm.tm_isdst = -1;
        let s = libc::mktime(&mut tm);
        (s != -1).then_some(s as f64 * 1000.0)
    }
}

/// `os.path.getmtime` (float saniye; Python `sec + nsec * 1e-9`).
fn mtime(p: &Path) -> Option<f64> {
    let m = fs::metadata(p).ok()?;
    Some(m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9)
}

/// `ucli_cost._logs` + eşik: `(ad, usd)` listdir sırasıyla, aynı ad toplanır. `Err` = devret.
fn scan(
    dirs: &[PathBuf],
    since_ms: f64,
    rate_window: Option<f64>,
) -> Result<Vec<(String, f64)>, &'static str> {
    let mut out: Vec<(String, f64)> = Vec::new();
    for d in dirs {
        let Ok(rd) = fs::read_dir(d) else { continue };
        for ent in rd {
            let Ok(ent) = ent else {
                return Err("dizin okunamadı");
            };
            let Some(n) = ent.file_name().to_str().map(str::to_string) else {
                return Err("UTF-8 olmayan ad");
            };
            let Some(name) = n.strip_suffix(".jsonl") else {
                continue;
            };
            let path = d.join(&n);
            match mtime(&path) {
                Some(m) if m * 1000.0 >= since_ms => {}
                _ => continue,
            }
            let p = path.to_str().ok_or("UTF-8 olmayan yol")?;
            let usd = usage_cost_usd(p, "", since_ms, WRITE_MULT).map_err(|_| "tarama hatası")?;
            let val = match rate_window {
                Some(win) => {
                    if usd > 0.0 {
                        usd * 60.0 / win
                    } else {
                        continue;
                    }
                }
                None => usd,
            };
            match out.iter_mut().find(|(k, _)| k == name) {
                Some((_, v)) => *v += val,
                None => out.push((name.to_string(), val)),
            }
        }
    }
    Ok(out)
}

/// Python `round(x, 4)` (ondalık gösterim üzerinden; sonlu değer).
fn round4(x: f64) -> f64 {
    format!("{x:.4}").parse().unwrap_or(x)
}

/// Python `repr(float)` (yalnız `0.0001 <= |x| < 1e15` ya da 0).
fn py_float(x: f64) -> Result<String, &'static str> {
    if !x.is_finite() || x.abs() >= 1e15 || (x != 0.0 && x.abs() < 1e-4) {
        return Err("float biçimi Rust'ın sınırı dışında");
    }
    Ok(format!("{x:?}"))
}

/// `round(sum(d.values()), 4)`: boş sözlükte `sum` int 0 döner (JSON `0`, `0.0` değil).
fn sum_repr(d: &[(String, f64)], total: f64) -> Result<String, &'static str> {
    if d.is_empty() {
        Ok("0".into())
    } else {
        py_float(round4(total))
    }
}

fn jstr(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn dict(items: &[(String, f64)]) -> Result<String, &'static str> {
    let mut parts = Vec::new();
    for (k, v) in items {
        parts.push(format!("{}: {}", jstr(k), py_float(round4(*v))?));
    }
    Ok(format!("{{{}}}", parts.join(", ")))
}

/// `dirs`: okunacak günlük dizinleri (sırayla); `now`: epoch sn. `Err` = Python'a devret.
pub fn run(a: &CostArgs, dirs: &[PathBuf], now: f64) -> Result<String, &'static str> {
    cops_review_core::badrec::set_sink(bad_sink);
    let out = render(a, dirs, now)?;
    if BAD_SEEN.load(Ordering::SeqCst) {
        return Err("bozuk kayıt: günlüğe Python yazar");
    }
    Ok(out)
}

fn render(a: &CostArgs, dirs: &[PathBuf], now: f64) -> Result<String, &'static str> {
    let rates: Vec<(String, f64)> = if a.window <= 0.0 {
        Vec::new()
    } else {
        scan(dirs, now * 1000.0 - a.window * 60_000.0, Some(a.window))?
    };
    let total = rates.iter().fold(0.0, |s, (_, v)| s + v);
    let today = scan(dirs, day_start_ms(now).ok_or("yerel gün")?, None)?;
    let today_total = today.iter().fold(0.0, |s, (_, v)| s + v);
    let rate_of = |n: &str| rates.iter().find(|(k, _)| k == n).map_or(0.0, |(_, v)| *v);
    let today_of = |n: &str| today.iter().find(|(k, _)| k == n).map_or(0.0, |(_, v)| *v);
    if a.json {
        let by: Vec<(String, f64)> = rates.clone();
        return Ok(format!(
            "{{\"window_min\": {}, \"rate_usd_per_hour\": {}, \"today_usd\": {}, \"by_session\": {}, \"today_by_session\": {}}}\n",
            py_float(a.window)?,
            sum_repr(&rates, total)?,
            sum_repr(&today, today_total)?,
            dict(&by)?,
            dict(&today)?
        ));
    }
    if !total.is_finite() || !today_total.is_finite() {
        return Err("sonlu olmayan toplam");
    }
    let mut out = format!(
        "  bugün toplam: ${today_total:.2}\n  hız (son {} dk): ${total:.2}/saat\n",
        crate::cache_cmd::fmt_g(a.window)
    );
    if a.by_session {
        let mut names: Vec<&str> = rates
            .iter()
            .map(|(k, _)| k.as_str())
            .chain(today.iter().map(|(k, _)| k.as_str()))
            .collect();
        names.sort_unstable();
        names.dedup();
        names.sort_by(|x, y| {
            rate_of(y)
                .total_cmp(&rate_of(x))
                .then(today_of(y).total_cmp(&today_of(x)))
                .then_with(|| x.cmp(y))
        });
        out += &format!("    {:<24} {:>10} {:>9}\n", "oturum", "bugün USD", "USD/sa");
        for n in names {
            out += &format!("    {n:<24} {:>10.2} {:>9.2}\n", today_of(n), rate_of(n));
        }
    }
    Ok(out)
}

/// Okunacak dizinler (`ucli_cost.read_dirs(USAGE_DIR)`): ortak dizin; durum dizini ondan farklıysa onun eşi de.
pub fn read_dirs(home: &str, claudeops_dir: &str) -> Option<Vec<PathBuf>> {
    let shared = PathBuf::from(crate::pyenv::join(
        &crate::pyenv::join(home, ".claude"),
        "claudeops",
    ));
    let base = shared.join("ucli_usage");
    let (a, b) = (
        fs::canonicalize(&shared).ok()?,
        fs::canonicalize(claudeops_dir).ok()?,
    );
    if a == b {
        Some(vec![base])
    } else {
        Some(vec![base, Path::new(claudeops_dir).join("ucli_usage")])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parse_forms() {
        assert_eq!(
            parse(&[]),
            Some(CostArgs {
                json: false,
                window: 60.0,
                by_session: false
            })
        );
        let a = parse(&s(&["--json", "--window", "15", "--by-session"])).unwrap();
        assert!(a.json && a.by_session && a.window == 15.0);
        for bad in [
            &["--window"][..],
            &["--window=5"],
            &["--win", "5"],
            &["--window", "-5"],
            &["--window", "1e2"],
            &["--window", "nan"],
            &["x"],
            &["-h"],
        ] {
            assert_eq!(parse(&s(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn rounding_and_repr() {
        assert_eq!(round4(0.03125), 0.0312);
        assert_eq!(round4(0.09375), 0.0938);
        assert_eq!(py_float(3.0).unwrap(), "3.0");
        assert_eq!(py_float(0.0001).unwrap(), "0.0001");
        assert!(py_float(0.00001).is_err());
    }
}
