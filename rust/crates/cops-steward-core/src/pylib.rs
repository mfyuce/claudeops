//! Python standart kütüphanesi uyumu (C8a jobs2), Python 3.10.12 davranışıyla. Hepsi SAF:
//!
//! - `json`: C tarayıcısının kuralları (`raw_decode`, `loads`; katı denetim karakteri, `\uXXXX` vekil çiftleri, sayı
//!   geri izlemesi, tam sayı basamak sınırı, yinelenen anahtarda ilk konum + son değer).
//! - `urllib.parse.urlsplit` (+ `hostname`, kullanıcı bilgisi): 3.10 güvenlik yamaları dahil (baştaki C0/boşluk kırpma,
//!   `\t\r\n` silme, köşeli parantezli netloc denetimi, NFKC netloc denetimi).
//! - `ipaddress` IPv4/IPv6 metin doğrulaması (yalnız kabul/ret).
//! - `difflib.SequenceMatcher(None, a, b).ratio()` (`autojunk=True`).
//! - `hashlib.sha256` (ayrı bağımlılık eklenmesin diye burada).

use crate::cards::BadValue;
use serde_json::{Map, Number, Value};
use std::collections::HashMap;

// ── json ─────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// JSON çözümleme hatası.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonError {
    /// Python'da `ValueError` (`JSONDecodeError`, tam sayı basamak sınırı): çağıran yakalar.
    Invalid,
    /// Python'da `RecursionError` (iç içe derinlik; çağıran YAKALAMAZ). Python'un sınırı çağrı derinliğine bağlıdır
    /// (yaklaşık 1000); burada `JSON_MAX_DEPTH`. Arası taşınmadı.
    Recursion,
}

/// Çözülen değer. `lossy`: Python'da geçerli ama `serde_json::Value`nun tutamadığı değer SONUÇTA kaldı (NaN/sonsuz,
/// i64/u64 dışı tam sayı, eşi olmayan vekil; yerlerinde `null`/U+FFFD durur). Yinelenen anahtarla ezilen değer sayılmaz.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub value: Value,
    /// Bittiği BAYT konumu (Python'da kod noktası; dilimleme aynı yere düşer).
    pub end: usize,
    pub lossy: bool,
}

/// `Recursion` sınırı (bu kadar iç içe kap kabul edilir).
pub const JSON_MAX_DEPTH: usize = 512;
/// `sys.get_int_max_str_digits()` (3.10.7+ varsayılanı): daha uzun tam sayı yazımı `ValueError`.
pub const INT_MAX_STR_DIGITS: usize = 4300;

/// Değer, bitiş konumu, sonuçta kalan tutulamayan değer sayısı.
type Scan<T> = Result<(T, usize, u32), JsonError>;

struct Scanner<'a> {
    s: &'a [u8],
    depth: usize,
}

impl Scanner<'_> {
    fn at(&self, i: usize) -> Option<u8> {
        self.s.get(i).copied()
    }

    fn digit(&self, i: usize) -> bool {
        self.at(i).is_some_and(|b| b.is_ascii_digit())
    }

    fn has(&self, i: usize, lit: &str) -> bool {
        self.s.get(i..).is_some_and(|t| t.starts_with(lit.as_bytes()))
    }

    /// `[ \t\n\r]*`
    fn skip_ws(&self, mut i: usize) -> usize {
        while matches!(self.at(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            i += 1;
        }
        i
    }

    /// `scan_once(s, i)`
    fn value(&mut self, i: usize) -> Scan<Value> {
        match self.at(i) {
            Some(b'"') => {
                let (s, end, bad) = self.string(i + 1)?;
                Ok((Value::String(s), end, bad))
            }
            Some(b'{') => self.nested(i, true),
            Some(b'[') => self.nested(i, false),
            Some(b'n') if self.has(i, "null") => Ok((Value::Null, i + 4, 0)),
            Some(b't') if self.has(i, "true") => Ok((Value::Bool(true), i + 4, 0)),
            Some(b'f') if self.has(i, "false") => Ok((Value::Bool(false), i + 5, 0)),
            Some(b'N') if self.has(i, "NaN") => Ok((Value::Null, i + 3, 1)),
            Some(b'I') if self.has(i, "Infinity") => Ok((Value::Null, i + 8, 1)),
            Some(b'-') if self.has(i, "-Infinity") => Ok((Value::Null, i + 9, 1)),
            _ => self.number(i),
        }
    }

    /// `_parse_object` / `_parse_array`. Anahtarı tutulamayan öge nesneyi kalıcı kirletir (Python'da o anahtar silinmez);
    /// değeri tutulamayan öge aynı anahtarla ezilirse kir kalkar.
    fn nested(&mut self, open: usize, object: bool) -> Scan<Value> {
        if self.depth >= JSON_MAX_DEPTH {
            return Err(JsonError::Recursion);
        }
        self.depth += 1;
        let close = if object { b'}' } else { b']' };
        let (mut map, mut list) = (Map::new(), Vec::new());
        let (mut sticky, mut entry_bad) = (0u32, HashMap::<String, u32>::new());
        let mut i = self.skip_ws(open + 1);
        if self.at(i) != Some(close) {
            loop {
                if object {
                    if self.at(i) != Some(b'"') {
                        return Err(JsonError::Invalid);
                    }
                    let (key, next, key_bad) = self.string(i + 1)?;
                    i = self.skip_ws(next);
                    if self.at(i) != Some(b':') {
                        return Err(JsonError::Invalid);
                    }
                    let at = self.skip_ws(i + 1);
                    let (v, next, bad) = self.value(at)?;
                    sticky += key_bad;
                    entry_bad.insert(key.clone(), bad);
                    map.insert(key, v);
                    i = next;
                } else {
                    let (v, next, bad) = self.value(i)?;
                    sticky += bad;
                    list.push(v);
                    i = next;
                }
                i = self.skip_ws(i);
                if self.at(i) == Some(close) {
                    break;
                }
                if self.at(i) != Some(b',') {
                    return Err(JsonError::Invalid);
                }
                i = self.skip_ws(i + 1);
            }
        }
        self.depth -= 1;
        let bad = sticky + entry_bad.values().sum::<u32>();
        Ok((if object { Value::Object(map) } else { Value::Array(list) }, i + 1, bad))
    }

    fn hex4(&self, i: usize) -> Result<u32, JsonError> {
        let mut c = 0;
        for k in i..i + 4 {
            let d = self.at(k).and_then(|b| char::from(b).to_digit(16)).ok_or(JsonError::Invalid)?;
            c = (c << 4) | d;
        }
        Ok(c)
    }

    /// `scanstring(s, i, strict=True)`; `i` açılış tırnağından sonra. Kaçışsız denetim karakteri hata; yüksek vekili
    /// hemen ardından düşük vekil izlerse birleşir, yoksa eşsiz vekil kalır (tutulamaz, yerine U+FFFD).
    fn string(&mut self, mut i: usize) -> Scan<String> {
        let mut out = String::new();
        let mut bad = 0;
        loop {
            let start = i;
            while let Some(b) = self.at(i) {
                if b == b'"' || b == b'\\' {
                    break;
                }
                if b <= 0x1f {
                    return Err(JsonError::Invalid);
                }
                i += 1;
            }
            let chunk = self.s.get(start..i).ok_or(JsonError::Invalid)?;
            out.push_str(std::str::from_utf8(chunk).map_err(|_| JsonError::Invalid)?);
            match self.at(i) {
                Some(b'"') => return Ok((out, i + 1, bad)),
                Some(_) => {} // ters bölü
                None => return Err(JsonError::Invalid),
            }
            let esc = self.at(i + 1).ok_or(JsonError::Invalid)?;
            if esc != b'u' {
                out.push(match esc {
                    b'"' => '"',
                    b'\\' => '\\',
                    b'/' => '/',
                    b'b' => '\u{8}',
                    b'f' => '\u{c}',
                    b'n' => '\n',
                    b'r' => '\r',
                    b't' => '\t',
                    _ => return Err(JsonError::Invalid),
                });
                i += 2;
                continue;
            }
            let mut c = self.hex4(i + 2)?;
            let mut end = i + 6;
            if (0xd800..0xdc00).contains(&c)
                && end + 6 < self.s.len()
                && self.at(end) == Some(b'\\')
                && self.at(end + 1) == Some(b'u')
            {
                let low = self.hex4(end + 2)?;
                if (0xdc00..0xe000).contains(&low) {
                    c = 0x10000 + ((c - 0xd800) << 10) + (low - 0xdc00);
                    end += 6;
                }
            }
            match char::from_u32(c) {
                Some(ch) => out.push(ch),
                None => {
                    bad = 1;
                    out.push('\u{fffd}');
                }
            }
            i = end;
        }
    }

    /// `_match_number`: `-?(0|[1-9]\d*)`, ardından rakamlı `.` kesri ve (rakam gelirse) üs; yoksa geri izler.
    fn number(&mut self, start: usize) -> Scan<Value> {
        let mut i = start;
        if self.at(i) == Some(b'-') {
            i += 1;
        }
        match self.at(i) {
            Some(b'1'..=b'9') => {
                i += 1;
                while self.digit(i) {
                    i += 1;
                }
            }
            Some(b'0') => i += 1,
            _ => return Err(JsonError::Invalid),
        }
        let mut float = false;
        if self.at(i) == Some(b'.') && self.digit(i + 1) {
            float = true;
            i += 2;
            while self.digit(i) {
                i += 1;
            }
        }
        if matches!(self.at(i), Some(b'e' | b'E')) {
            let e = i;
            i += 1;
            if matches!(self.at(i), Some(b'-' | b'+')) {
                i += 1;
            }
            while self.digit(i) {
                i += 1;
            }
            if self.digit(i - 1) {
                float = true;
            } else {
                i = e;
            }
        }
        let s = self.s;
        let text = s.get(start..i).and_then(|t| std::str::from_utf8(t).ok()).ok_or(JsonError::Invalid)?;
        let v = if float {
            let f: f64 = text.parse().map_err(|_| JsonError::Invalid)?;
            Number::from_f64(f).map(Value::Number)
        } else {
            if text.trim_start_matches('-').len() > INT_MAX_STR_DIGITS {
                return Err(JsonError::Invalid);
            }
            text.parse::<i64>().map(Value::from).or_else(|_| text.parse::<u64>().map(Value::from)).ok()
        };
        Ok(match v {
            Some(v) => (v, i, 0),
            None => (Value::Null, i, 1),
        })
    }
}

/// `json.JSONDecoder().raw_decode(s)` (konum 0; baştaki boşluk atlanmaz).
pub fn json_raw_decode(s: &str) -> Result<Decoded, JsonError> {
    let mut sc = Scanner { s: s.as_bytes(), depth: 0 };
    let (value, end, bad) = sc.value(0)?;
    Ok(Decoded { value, end, lossy: bad > 0 })
}

/// `json.loads(s)` (str): baştaki BOM hata; baştaki/sondaki `[ \t\n\r]` dışında fazla metin hata.
pub fn json_loads(s: &str) -> Result<Decoded, JsonError> {
    if s.starts_with('\u{feff}') {
        return Err(JsonError::Invalid);
    }
    let mut sc = Scanner { s: s.as_bytes(), depth: 0 };
    let start = sc.skip_ws(0);
    let (value, end, bad) = sc.value(start)?;
    if sc.skip_ws(end) != s.len() {
        return Err(JsonError::Invalid);
    }
    Ok(Decoded { value, end: s.len(), lossy: bad > 0 })
}

// ── urllib.parse ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// `urlsplit(url)` sonucu (`allow_fragments=True`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitUrl {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

/// Taşınan `urlsplit` köşeli parantez denetimi: `_check_bracketed_netloc` (CVE-2024-11168 + CVE-2025-0938 yamalı
/// 3.10). Üretici yüklü Python'unkini `consts2`ye yazar; tutmazsa parite testi söyler.
pub const URLSPLIT_VARIANT: &str = "bracketed_netloc";

/// NFKC açılımı `/?#@:` karakterlerinden birini içeren (kendisi o karakter olmayan) kod noktaları, sıralı. Python 3.10
/// (Unicode 13) tablosu; üretici `consts2`de tüm kod noktalarını tarayıp doğrular.
pub const NFKC_URL_DELIMS: &[u32] = &[
    0x2047, 0x2048, 0x2049, 0x2100, 0x2101, 0x2105, 0x2106, 0x2a74, 0xfe13, 0xfe16, 0xfe55, 0xfe56, 0xfe5f, 0xfe6b,
    0xff03, 0xff0f, 0xff1a, 0xff1f, 0xff20,
];

/// Şemanın ilk karakteri ASCII harf olmak ZORUNDA mı. Python 3.10.12 `urlsplit`: HAYIR (`i > 0` ve tüm karakterler
/// `scheme_chars`ta yeter; `1a://h` şeması `1a`); ilk-harf denetimi (`url[0].isascii() and url[0].isalpha()`) daha
/// yeni sürümlerde. Üretici yüklü Python'unkini `consts2`ye yazar, `_urlsplit` vektörleri davranışı sınar.
pub const URLSPLIT_SCHEME_FIRST_ALPHA: bool = false;

const SCHEME_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+-.";

fn url_error(msg: impl Into<String>) -> BadValue {
    BadValue(msg.into())
}

/// `urllib.parse.urlsplit(url)`: baştaki C0 denetim karakterleri ve boşluk kırpılır, `\t\r\n` her yerden silinir; ilk
/// `:`ten önceki boş olmayan parça yalnız `scheme_chars`tan oluşuyorsa şemadır (ilk karakter harf olmak zorunda değil);
/// `//` sonrası `/?#`e dek netloc; köşeli parantez ve NFKC denetimleri `ValueError` (`BadValue`).
pub fn urlsplit(url: &str) -> Result<SplitUrl, BadValue> {
    let url: String =
        url.trim_start_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let mut out = SplitUrl::default();
    let mut rest = url.as_str();
    if let Some((head, tail)) = rest.split_once(':') {
        if !head.is_empty() && head.chars().all(|c| SCHEME_CHARS.contains(c)) {
            out.scheme = head.to_ascii_lowercase();
            rest = tail;
        }
    }
    if let Some(after) = rest.strip_prefix("//") {
        let delim = after.find(['/', '?', '#']).unwrap_or(after.len());
        out.netloc = after.get(..delim).unwrap_or(after).to_string();
        rest = after.get(delim..).unwrap_or("");
        let (open, close) = (out.netloc.contains('['), out.netloc.contains(']'));
        if open != close {
            return Err(url_error("Invalid IPv6 URL"));
        }
        if open {
            check_bracketed_netloc(&out.netloc)?;
        }
    }
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    check_netloc(&out.netloc)?;
    out.path = path.to_string();
    out.query = query.to_string();
    out.fragment = fragment.to_string();
    Ok(out)
}

/// `SplitResult.hostname` dolu mu (küçük harfe çevirmek boşluğu değiştirmez).
pub fn has_hostname(netloc: &str) -> bool {
    !raw_hostname(netloc).is_empty()
}

/// `SplitResult.hostname` (`None` = boş dizge): küçük harf, `%` sonrası (IPv6 bölge kimliği) olduğu gibi.
pub fn hostname(netloc: &str) -> String {
    let host = raw_hostname(netloc);
    match host.find('%') {
        Some(i) => host[..i].to_lowercase() + &host[i..],
        None => host.to_lowercase(),
    }
}

/// `_hostinfo`nun host parçası.
fn raw_hostname(netloc: &str) -> &str {
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = match hostinfo.split_once('[') {
        Some((_, bracketed)) => bracketed.split_once(']').map_or(bracketed, |(h, _)| h),
        None => hostinfo.split_once(':').map_or(hostinfo, |(h, _)| h),
    };
    host
}

/// `(SplitResult.username, SplitResult.password)`: `@` yoksa ikisi de `None`; `:` yoksa parola `None`.
pub fn userinfo(netloc: &str) -> (Option<&str>, Option<&str>) {
    match netloc.rsplit_once('@') {
        None => (None, None),
        Some((info, _)) => match info.split_once(':') {
            Some((user, password)) => (Some(user), Some(password)),
            None => (Some(info), None),
        },
    }
}

/// `_check_bracketed_netloc`: son `@`ten sonrası; `[` varsa önünde bir şey olmamalı ve `]`ten sonra yalnız `:port`;
/// `[` yoksa `:`ten önceki kısım. Bulunan host `_check_bracketed_host`tan geçmeli.
fn check_bracketed_netloc(netloc: &str) -> Result<(), BadValue> {
    let host_port = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = match host_port.split_once('[') {
        Some((before, bracketed)) => {
            if !before.is_empty() {
                return Err(url_error("Invalid IPv6 URL"));
            }
            let (host, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
            if !port.is_empty() && !port.starts_with(':') {
                return Err(url_error("Invalid IPv6 URL"));
            }
            host
        }
        None => host_port.split_once(':').map_or(host_port, |(h, _)| h),
    };
    check_bracketed_host(host)
}

/// `_check_bracketed_host`: `v` ile başlıyorsa `\Av[a-fA-F0-9]+\..+\Z`, değilse `ipaddress.ip_address` IPv6 olmalı.
fn check_bracketed_host(host: &str) -> Result<(), BadValue> {
    if let Some(rest) = host.strip_prefix('v') {
        let hex = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
        let tail = rest.get(hex..).unwrap_or("");
        let ok = hex > 0 && tail.strip_prefix('.').is_some_and(|t| !t.is_empty() && !t.contains('\n'));
        return if ok { Ok(()) } else { Err(url_error("IPvFuture address is invalid")) };
    }
    if ipv4_int(host).is_some() {
        return Err(url_error("An IPv4 address cannot be in brackets"));
    }
    if ipv6_ok(host) {
        Ok(())
    } else {
        Err(url_error(format!("{host:?} does not appear to be an IPv4 or IPv6 address")))
    }
}

/// `_checknetloc`: ASCII olmayan netloc'ta NFKC açılımı `/?#@:` üreten karakter `ValueError`.
fn check_netloc(netloc: &str) -> Result<(), BadValue> {
    if netloc.is_ascii() || !netloc.chars().any(|c| NFKC_URL_DELIMS.binary_search(&u32::from(c)).is_ok()) {
        return Ok(());
    }
    Err(url_error(format!("netloc '{netloc}' contains invalid characters under NFKC normalization")))
}

// ── ipaddress ────────────────────────────────────────────────────────────────────────────────────────────────────────

/// `IPv4Address(s)`: dört nokta ayrımlı ASCII onluk sekizli (en çok 3 hane, baştaki sıfır yalnız `0`, en çok 255).
fn ipv4_int(s: &str) -> Option<u32> {
    if s.contains('/') {
        return None;
    }
    let octets: Vec<&str> = s.split('.').collect();
    if octets.len() != 4 {
        return None;
    }
    let mut n: u32 = 0;
    for o in octets {
        let digits = !o.is_empty() && o.bytes().all(|b| b.is_ascii_digit());
        if !digits || o.len() > 3 || (o != "0" && o.starts_with('0')) {
            return None;
        }
        let v: u32 = o.parse().ok()?;
        if v > 255 {
            return None;
        }
        n = (n << 8) | v;
    }
    Some(n)
}

/// `IPv6Address(s)` kabul eder mi: `%kapsam` (boş olmayan, `%` içermeyen), sonda IPv4 kuyruğu, en çok bir `::`, en çok 4
/// haneli ASCII onaltılık parçalar.
fn ipv6_ok(s: &str) -> bool {
    if s.contains('/') {
        return false;
    }
    let addr = match s.split_once('%') {
        None => s,
        Some((addr, scope)) => {
            if scope.is_empty() || scope.contains('%') {
                return false;
            }
            addr
        }
    };
    if addr.is_empty() {
        return false;
    }
    let mut parts: Vec<String> = addr.split(':').map(str::to_string).collect();
    if parts.len() < 3 {
        return false;
    }
    if parts.last().is_some_and(|p| p.contains('.')) {
        let Some(n) = parts.pop().as_deref().and_then(ipv4_int) else {
            return false;
        };
        parts.push(format!("{:x}", n >> 16));
        parts.push(format!("{:x}", n & 0xffff));
    }
    if parts.len() > 9 {
        return false;
    }
    let last = parts.len() - 1;
    let empty = |i: usize| parts.get(i).is_none_or(String::is_empty);
    let mut skip = None;
    for i in 1..last {
        if empty(i) {
            if skip.is_some() {
                return false;
            }
            skip = Some(i);
        }
    }
    let (hi, lo) = match skip {
        Some(k) => {
            let (mut hi, mut lo) = (k, last - k);
            if empty(0) {
                hi -= 1;
                if hi > 0 {
                    return false;
                }
            }
            if empty(last) {
                lo -= 1;
                if lo > 0 {
                    return false;
                }
            }
            if hi + lo > 7 {
                return false;
            }
            (hi, lo)
        }
        None => {
            if parts.len() != 8 || empty(0) || empty(last) {
                return false;
            }
            (8, 0)
        }
    };
    let hextet = |p: &String| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_hexdigit());
    parts.iter().take(hi).all(hextet) && parts.iter().skip(parts.len() - lo).all(hextet)
}

// ── difflib ──────────────────────────────────────────────────────────────────────────────────────────────────────────

/// `difflib.SequenceMatcher(None, a, b).ratio()`: `2 * eşleşen / (len(a) + len(b))`, ikisi de boşsa 1. `autojunk`: `b`
/// en az 200 öğeyse yüzde birden sık (`len // 100 + 1`den çok) geçen öğeler tarama tablosundan çıkar (en uzun
/// eşleşmenin uçlarına yine eklenebilir).
pub fn seq_ratio(a: &[char], b: &[char]) -> f64 {
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    for (j, &c) in b.iter().enumerate() {
        b2j.entry(c).or_default().push(j);
    }
    if b.len() >= 200 {
        let ntest = b.len() / 100 + 1;
        b2j.retain(|_, idx| idx.len() <= ntest);
    }
    let mut matches = 0;
    let mut queue = vec![(0, a.len(), 0, b.len())];
    while let Some(span) = queue.pop() {
        let (alo, ahi, blo, bhi) = span;
        let (i, j, k) = longest_match(a, b, &b2j, span);
        if k > 0 {
            matches += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    2.0 * matches as f64 / total as f64
}

/// `find_longest_match(alo, ahi, blo, bhi)` (çöp yok): (i, j, uzunluk).
fn longest_match(
    a: &[char],
    b: &[char],
    b2j: &HashMap<char, Vec<usize>>,
    (alo, ahi, blo, bhi): (usize, usize, usize, usize),
) -> (usize, usize, usize) {
    let (mut besti, mut bestj, mut size) = (alo, blo, 0);
    let mut j2len: HashMap<usize, usize> = HashMap::new();
    for (i, c) in a.iter().enumerate().take(ahi).skip(alo) {
        let mut next = HashMap::new();
        for &j in b2j.get(c).map_or(&[][..], Vec::as_slice) {
            if j < blo {
                continue;
            }
            if j >= bhi {
                break;
            }
            let k = j.checked_sub(1).and_then(|p| j2len.get(&p)).copied().unwrap_or(0) + 1;
            next.insert(j, k);
            if k > size {
                (besti, bestj, size) = (i + 1 - k, j + 1 - k, k);
            }
        }
        j2len = next;
    }
    let same = |i: usize, j: usize| a.get(i).is_some() && a.get(i) == b.get(j);
    while besti > alo && bestj > blo && same(besti - 1, bestj - 1) {
        (besti, bestj, size) = (besti - 1, bestj - 1, size + 1);
    }
    while besti + size < ahi && bestj + size < bhi && same(besti + size, bestj + size) {
        size += 1;
    }
    (besti, bestj, size)
}

// ── hashlib ──────────────────────────────────────────────────────────────────────────────────────────────────────────

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
    0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
    0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
    0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];

const H0: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];

/// `hashlib.sha256(data).hexdigest()`
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = H0;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&(data.len() as u64).wrapping_mul(8).to_be_bytes());
    // dolgu sonrası uzunluk 64'ün katı: artık parça yok
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (slot, b) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*b);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for (&k, &word) in SHA256_K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(k).wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let two_blocks = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(sha256_hex(two_blocks), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    }

    #[test]
    fn json_like_python_scanner() {
        let ok = |s: &str| json_loads(s).map(|d| (d.value, d.lossy));
        assert_eq!(ok(" [1, 2.5, -0, \"\\u00e9\\ud83d\\ude00\"] "), Ok((json!([1, 2.5, 0, "é😀"]), false)));
        assert_eq!(ok("{\"a\": 1, \"b\": 2, \"a\": 3}").map(|(v, _)| v.to_string()), Ok(r#"{"a":3,"b":2}"#.into()));
        assert_eq!(ok("[NaN]").map(|(_, l)| l), Ok(true));
        assert_eq!(ok("[NaN, x]"), Err(JsonError::Invalid)); // Python da önce sonuna dek okur: ValueError
        assert_eq!(ok("{\"a\": NaN, \"a\": 1}"), Ok((json!({"a": 1}), false))); // ezilen değer sonuçta yok
        assert_eq!(ok("{\"\\ud800\": 1, \"\\ud800\": 2}").map(|(_, l)| l), Ok(true));
        assert_eq!(ok("1e5").map(|(v, _)| v), Ok(json!(100000.0)));
        for bad in ["", "[1,]", "{\"a\":1,}", "01", "1.", "\u{feff}{}", "\"a\nb\"", "{}x", "[-]", "\"\\x\""] {
            assert_eq!(ok(bad), Err(JsonError::Invalid), "{bad:?}");
        }
        assert_eq!(ok(&"[".repeat(JSON_MAX_DEPTH + 1)), Err(JsonError::Recursion));
        assert!(ok(&format!("{}{}", "[".repeat(JSON_MAX_DEPTH), "]".repeat(JSON_MAX_DEPTH))).is_ok());
        assert_eq!(ok(&"9".repeat(INT_MAX_STR_DIGITS + 1)), Err(JsonError::Invalid));
        // `raw_decode`: bitiş BAYT konumu, ardındaki metin serbest
        let d = json_raw_decode("{\"ç\": \"é\"} kalan").expect("çözüm");
        assert_eq!(d.end, "{\"ç\": \"é\"}".len());
        assert_eq!(json_raw_decode("1e+x").map(|d| (d.value, d.end)), Ok((json!(1), 1)));
        // üs geri izlenir
    }

    #[test]
    fn urlsplit_like_python() {
        let u = urlsplit(" \u{1}HTTP://u:p@[::1]:80/a/?q#f").expect("urlsplit");
        assert_eq!((u.scheme.as_str(), u.netloc.as_str(), u.path.as_str()), ("http", "u:p@[::1]:80", "/a/"));
        assert_eq!((u.query.as_str(), u.fragment.as_str()), ("q", "f"));
        assert_eq!(userinfo("u:p@h"), (Some("u"), Some("p")));
        assert!(!has_hostname("u@:80"));
        assert!(urlsplit("http://[1.2.3.4]/").is_err());
        assert!(urlsplit("http://a[::1]/").is_err());
        assert!(urlsplit("http://[v1.x]/").is_ok());
        assert!(urlsplit("http://ex\u{2100}m/").is_err());
        // Python 3.10.12: şema rakam ya da `+-.` ile başlayabilir; boş baş (`:x`) şema değildir
        assert_eq!(urlsplit("1a://h").map(|u| (u.scheme, u.netloc)), Ok(("1a".to_string(), "h".to_string())));
        assert_eq!(urlsplit("+A.b-:x").map(|u| (u.scheme, u.path)), Ok(("+a.b-".to_string(), "x".to_string())));
        assert_eq!(urlsplit(":x").map(|u| (u.scheme, u.path)), Ok((String::new(), ":x".to_string())));
        assert_eq!(urlsplit("a_b:x").map(|u| u.scheme), Ok(String::new()));
        for good in ["::", "::1", "1::", "1:2:3:4:5:6:7:8", "::ffff:1.2.3.4", "fe80::1%eth0", "1:2:3:4:5:6::"] {
            assert!(ipv6_ok(good), "{good}");
        }
        for bad in ["1:2", ":::", "1::2::3", ":1::2", "1::2:", "12345::", "::1.2.3.04", "fe80::1%"] {
            assert!(!ipv6_ok(bad), "{bad}");
        }
        assert!(!ipv6_ok("1:2:3:4:5:6:7"));
    }

    #[test]
    fn seq_ratio_like_difflib() {
        let r = |a: &str, b: &str| seq_ratio(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>());
        assert_eq!(r("", ""), 1.0);
        assert_eq!(r("abcd", "bcde"), 0.75);
        assert_eq!(r("abc", ""), 0.0);
        // autojunk: `x` 250 öğede yüzde birden sık, taramada yok; eşleşme uçtan genişleyerek 3
        assert_eq!(r("xxx", &"x".repeat(250)), 6.0 / 253.0);
    }
}
