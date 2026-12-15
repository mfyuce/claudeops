//! B3 (docs/rs-stew.md): `steward_quota.ZoneInfo(ad)` karşılığı. `cops_steward_core::quota` `claude -p /usage` metnindeki sıfırlanma saatini
//! (`Resets Dec 18, 1pm (Europe/Istanbul)`) çözmek için dilim ister ve "tzdata okumak G/Ç'dir; dilimi çağıran verir" der: bu modül `TZif`
//! (RFC 8536, sürüm 2+, 64 bit blok) dosyalarını okuyan [`TzifZone`] ve [`ZoneRoots`] (py `zoneinfo.TZPATH`) ile bunu verir.
//!
//! Python `zoneinfo` ile aynı kurallar: son geçişten ÖNCEKİ anlar geçiş dizisinden (ilk geçişten öncesi = ilk DST olmayan `ttinfo`, yoksa ilki);
//! son geçişten SONRAKİ anlar altbilgideki POSIX TZ kuralından (`EST5EDT,M3.2.0,M11.1.0` vb., `Mm.w.d`/`Jn`/`n` tarihleri, ±saat), kural yoksa son
//! `ttinfo`. Kuralda yıl, py `get_trans_info_fromutc`taki gibi UTC anının yılıdır. Python'un `tzdata` PyPI paketine geri düşüşü YOK (yalnız
//! sistem dizinleri). Ad güvenliği: boş, NUL, mutlak yol, `.`/`..` bileşeni ya da `[A-Za-z0-9_+-./]` dışı karakter = bulunamadı (`None`).
use cops_steward_core::quota::Zone;
use std::path::PathBuf;

/// py `zoneinfo.TZPATH` varsayılanı.
pub const DEFAULT_ROOTS: [&str; 4] = [
    "/usr/share/zoneinfo",
    "/usr/lib/zoneinfo",
    "/usr/share/lib/zoneinfo",
    "/etc/zoneinfo",
];

/// Dilim dosyası kökleri (sırayla aranır).
#[derive(Debug, Clone)]
pub struct ZoneRoots(pub Vec<PathBuf>);

impl Default for ZoneRoots {
    fn default() -> Self {
        ZoneRoots(DEFAULT_ROOTS.iter().map(PathBuf::from).collect())
    }
}

fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_+-./".contains(c))
        && name
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

impl ZoneRoots {
    /// py `ZoneInfo(ad)`: bulunamaz ya da bozuksa `None` (quota.rs: "dilim yüklenemezse `None`").
    pub fn load(&self, name: &str) -> Option<TzifZone> {
        if !name_ok(name) {
            return None;
        }
        for root in &self.0 {
            let path = root.join(name);
            if path.is_file() {
                return std::fs::read(&path).ok().and_then(|b| TzifZone::parse(&b));
            }
        }
        None
    }

    /// `quota::ZoneOf` için kapanış: `&|ad| roots.zone_of(ad)`.
    pub fn zone_of(&self, name: &str) -> Option<Box<dyn Zone>> {
        self.load(name).map(|z| Box::new(z) as Box<dyn Zone>)
    }
}

#[derive(Debug, Clone)]
struct Rule {
    std_off: i64,
    dst: Option<DstRule>,
}

#[derive(Debug, Clone)]
struct DstRule {
    off: i64,
    start: Date,
    end: Date,
}

#[derive(Debug, Clone, Copy)]
enum Day {
    /// `Mm.w.d`
    Month { m: u32, w: u32, d: u32 },
    /// `Jn` (1..=365, şubat 29 sayılmaz)
    Julian(u32),
    /// `n` (0..=365, artık gün dahil)
    Ordinal(u32),
}

#[derive(Debug, Clone, Copy)]
struct Date {
    day: Day,
    /// yerel saniye (varsayılan 02:00, negatif/24+ olabilir)
    secs: i64,
}

/// Bir TZif dilimi.
#[derive(Debug, Clone)]
pub struct TzifZone {
    trans: Vec<i64>,
    idx: Vec<u8>,
    /// (utoff, isdst)
    types: Vec<(i64, bool)>,
    before: i64,
    rule: Option<Rule>,
}

fn be_i32(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from(i32::from_be_bytes(
        b.get(at..at + 4)?.try_into().ok()?,
    )))
}

fn be_i64(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

struct Header {
    version: u8,
    isutcnt: usize,
    isstdcnt: usize,
    leapcnt: usize,
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
}

fn header(b: &[u8], at: usize) -> Option<Header> {
    if b.get(at..at + 4)? != b"TZif" {
        return None;
    }
    let n = |i: usize| be_i32(b, at + 20 + 4 * i).and_then(|v| usize::try_from(v).ok());
    Some(Header {
        version: *b.get(at + 4)?,
        isutcnt: n(0)?,
        isstdcnt: n(1)?,
        leapcnt: n(2)?,
        timecnt: n(3)?,
        typecnt: n(4)?,
        charcnt: n(5)?,
    })
}

impl TzifZone {
    /// TZif baytları -> dilim. Sürüm 1 (yalnız 32 bit) dosyası da kabul edilir (altbilgi yok). Bozuk = `None`.
    pub fn parse(b: &[u8]) -> Option<TzifZone> {
        let h1 = header(b, 0)?;
        let v1_len = h1.timecnt * 5
            + h1.typecnt * 6
            + h1.charcnt
            + h1.leapcnt * 8
            + h1.isstdcnt
            + h1.isutcnt;
        let (h, start, tsize, footer_at) = if h1.version >= b'2' {
            let at = 44 + v1_len;
            let h2 = header(b, at)?;
            let len = h2.timecnt * 9
                + h2.typecnt * 6
                + h2.charcnt
                + h2.leapcnt * 12
                + h2.isstdcnt
                + h2.isutcnt;
            (h2, at + 44, 8usize, Some(at + 44 + len))
        } else {
            (h1, 44, 4usize, None)
        };
        let mut trans = Vec::with_capacity(h.timecnt);
        for i in 0..h.timecnt {
            trans.push(if tsize == 8 {
                be_i64(b, start + i * 8)?
            } else {
                be_i32(b, start + i * 4)?
            });
        }
        let idx_at = start + h.timecnt * tsize;
        let idx: Vec<u8> = b.get(idx_at..idx_at + h.timecnt)?.to_vec();
        let ty_at = idx_at + h.timecnt;
        let mut types = Vec::with_capacity(h.typecnt);
        for i in 0..h.typecnt {
            let o = ty_at + i * 6;
            types.push((be_i32(b, o)?, *b.get(o + 4)? != 0));
        }
        if types.is_empty() || idx.iter().any(|&i| usize::from(i) >= types.len()) {
            return None;
        }
        let before = types.iter().find(|t| !t.1).map_or(types[0].0, |t| t.0);
        let rule = footer_at.and_then(|f| {
            let rest = b.get(f..)?;
            let rest = rest.strip_prefix(b"\n")?;
            let end = rest.iter().position(|&c| c == b'\n')?;
            let text = std::str::from_utf8(&rest[..end]).ok()?;
            (!text.is_empty()).then(|| parse_posix(text)).flatten()
        });
        Some(TzifZone {
            trans,
            idx,
            types,
            before,
            rule,
        })
    }
}

impl Zone for TzifZone {
    fn utcoffset(&self, ts: i64) -> i64 {
        // py: bisect_right(trans_list_utc, ts)
        let i = self.trans.partition_point(|&t| t <= ts);
        if i == 0 {
            return self.before;
        }
        if i == self.trans.len() {
            if let Some(r) = &self.rule {
                return r.offset_at(ts);
            }
        }
        self.types[usize::from(self.idx[i - 1])].0
    }
}

// ── POSIX TZ ───────────────────────────────────────────────────────────────────────────────────────────────────────────

fn take_name(s: &str) -> Option<&str> {
    if let Some(r) = s.strip_prefix('<') {
        let end = r.find('>')?;
        return (end >= 3).then(|| &r[end + 1..]);
    }
    let n = s.chars().take_while(char::is_ascii_alphabetic).count();
    (n >= 3).then(|| &s[n..])
}

/// `[+-]hh[:mm[:ss]]` -> (saniye, kalan).
fn take_time(s: &str) -> Option<(i64, &str)> {
    let (sign, s) = match s.as_bytes().first()? {
        b'-' => (-1, &s[1..]),
        b'+' => (1, &s[1..]),
        _ => (1, s),
    };
    let mut parts = [0i64; 3];
    let mut rest = s;
    for (i, p) in parts.iter_mut().enumerate() {
        let n = rest.chars().take_while(char::is_ascii_digit).count();
        if n == 0 || n > 3 {
            return None;
        }
        *p = rest[..n].parse().ok()?;
        rest = &rest[n..];
        if i < 2 {
            match rest.strip_prefix(':') {
                Some(r) => rest = r,
                None => break,
            }
        }
    }
    Some((sign * (parts[0] * 3600 + parts[1] * 60 + parts[2]), rest))
}

fn take_date(s: &str) -> Option<(Date, &str)> {
    let (day, rest) = if let Some(r) = s.strip_prefix('M') {
        let mut it = r.splitn(3, '.');
        let m: u32 = it.next()?.parse().ok()?;
        let w: u32 = it.next()?.parse().ok()?;
        let tail = it.next()?;
        let n = tail.chars().take_while(char::is_ascii_digit).count();
        let d: u32 = tail[..n].parse().ok()?;
        if !(1..=12).contains(&m) || !(1..=5).contains(&w) || d > 6 {
            return None;
        }
        (Day::Month { m, w, d }, &tail[n..])
    } else if let Some(r) = s.strip_prefix('J') {
        let n = r.chars().take_while(char::is_ascii_digit).count();
        let v: u32 = r[..n].parse().ok()?;
        if !(1..=365).contains(&v) {
            return None;
        }
        (Day::Julian(v), &r[n..])
    } else {
        let n = s.chars().take_while(char::is_ascii_digit).count();
        let v: u32 = s[..n].parse().ok()?;
        if v > 365 {
            return None;
        }
        (Day::Ordinal(v), &s[n..])
    };
    let (secs, rest) = match rest.strip_prefix('/') {
        Some(r) => take_time(r)?,
        None => (7200, rest),
    };
    Some((Date { day, secs }, rest))
}

fn parse_posix(text: &str) -> Option<Rule> {
    let rest = take_name(text)?;
    let (std_posix, rest) = take_time(rest)?;
    let std_off = -std_posix;
    if rest.is_empty() {
        return Some(Rule { std_off, dst: None });
    }
    let rest = take_name(rest)?;
    let (off, rest) = if rest.starts_with(',') || rest.is_empty() {
        (std_off + 3600, rest)
    } else {
        let (v, r) = take_time(rest)?;
        (-v, r)
    };
    let rest = rest.strip_prefix(',')?;
    let (start, rest) = take_date(rest)?;
    let rest = rest.strip_prefix(',')?;
    let (end, rest) = take_date(rest)?;
    rest.is_empty().then_some(Rule {
        std_off,
        dst: Some(DstRule { off, start, end }),
    })
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// 1970-01-01'den yıl başına gün sayısı (proleptik Gregoryen).
fn days_before_year(y: i64) -> i64 {
    let y1 = y - 1;
    (y1 * 365 + y1 / 4 - y1 / 100 + y1 / 400) - 719_162
}

fn days_in_month(y: i64, m: u32) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
    }
}

fn days_before_month(y: i64, m: u32) -> i64 {
    (1..m).map(|k| days_in_month(y, k)).sum()
}

impl Date {
    /// Yılın bu tarihinin yerel duvar saniyesi (1970 epoch'una göre, UTC gibi sayılmış).
    fn local_epoch(&self, y: i64) -> i64 {
        let year0 = days_before_year(y);
        let days = match self.day {
            Day::Month { m, w, d } => {
                let first = year0 + days_before_month(y, m);
                // 1970-01-01 Perşembe (pazar = 0 -> 4)
                let wd_first = (first + 4).rem_euclid(7);
                let mut dom = 1 + (i64::from(d) - wd_first).rem_euclid(7) + i64::from(w - 1) * 7;
                if dom > days_in_month(y, m) {
                    dom -= 7;
                }
                first + dom - 1
            }
            Day::Julian(n) => {
                let leap_skip = i64::from(is_leap(y) && n >= 60);
                year0 + i64::from(n) - 1 + leap_skip
            }
            Day::Ordinal(n) => year0 + i64::from(n),
        };
        days * 86400 + self.secs
    }
}

fn utc_year(ts: i64) -> i64 {
    // epoch gününden yıl: 400 yıllık döngü yaklaşımı yerine doğrudan ara
    let days = ts.div_euclid(86400);
    let mut y = 1970 + days.div_euclid(366);
    while days_before_year(y + 1) <= days {
        y += 1;
    }
    while days_before_year(y) > days {
        y -= 1;
    }
    y
}

impl Rule {
    fn offset_at(&self, ts: i64) -> i64 {
        let Some(d) = &self.dst else {
            return self.std_off;
        };
        let year = utc_year(ts);
        let start = d.start.local_epoch(year) - self.std_off;
        let end = d.end.local_epoch(year) - d.off;
        let is_dst = if start < end {
            start <= ts && ts < end
        } else {
            !(end <= ts && ts < start)
        };
        if is_dst {
            d.off
        } else {
            self.std_off
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_rules() {
        let r = parse_posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        // 2026-07-01 12:00 UTC yaz saati (-4), 2026-01-15 kış (-5)
        assert_eq!(r.offset_at(1_782_907_200), -4 * 3600);
        assert_eq!(r.offset_at(1_768_478_400), -5 * 3600);
        let r = parse_posix("<+03>-3").unwrap();
        assert_eq!(r.offset_at(1_782_907_200), 3 * 3600);
        let r = parse_posix("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(r.offset_at(1_768_478_400), 11 * 3600); // ocak: güney yazı
        assert_eq!(r.offset_at(1_782_907_200), 10 * 3600);
        assert!(parse_posix("bozuk").is_none());
    }

    #[test]
    fn names_are_confined() {
        assert!(!name_ok("../etc/passwd"));
        assert!(!name_ok("/etc/passwd"));
        assert!(!name_ok("a//b"));
        assert!(!name_ok(""));
        assert!(!name_ok("Europe/İstanbul"));
        assert!(name_ok("Europe/Istanbul"));
        assert!(name_ok("Etc/GMT+3"));
    }
}
