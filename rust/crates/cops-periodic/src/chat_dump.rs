//! C7 dilim 12: `chat_dump.stage_dumps` (YEREL kısım) Rust'ta. codex/gemini(agy) `.db` dosyalarından gün/oturum bazlı JSONL döküm,
//! `STAGE_DIR` altına, `dump_stamps` ile artımlı. Python karşılığı: `py/claudeops/chat_dump.py` (`pb_decode`, `dump_codex`, `dump_gemini`,
//! `write_jsonl`, `_db_sources`, `_merge_stage`, `stage_dumps`). Şartname `py/tests/test_chat_dump.py` + `tests/chat_dump.rs` parite testi.
//!
//! KAPSAM DIŞI (Hooks arkasında [`Unsupported`] kalır): `remote_pull`un GERÇEK panel HTTP aktarımı (mantık `chat_pull.rs`ta, aktarım fabrikası `with_transport` ile enjekte). Dilim 13: `raw_to_remote`, `upload_files` (rclone, `with_rclone` ile) ve tgz budama `LocalDump`ta (`tests/chat_remote_steps.rs`).
//! Python dökümü sır MASKELEMEZ (maskeleme `chat_backup.prepare` aşamasında, stage dosyaları yedeklenirken); bu modül de maskelemez.
//!
//! Bilinçli sapmalar (Python'da yol aşırma/çökme olan kenarlar): oturum kimliğinde `/` ya da NUL, ya da yalnız noktalardan oluşan proje
//! dilimi (`.`/`..`) Python'da stage dışına yazabilir; burada oturum hata listesine girer / dilim `bilinmiyor` olur. Python'un `json.loads`unun
//! kabul eden her şeyi `cops_state::json` de kabul eder (`NaN`/`Infinity` dahil); 4300 basamağı aşan protobuf tamsayısı Python gibi db hatasıdır. `str.isprintable` tablosu
//! üretim anındaki Python Unicode sürümündendir (`chat_dump_nonprint.rs`).
use crate::chat_backup_run::{Hooks, PullResult, Sys};
use crate::chat_dump_nonprint::NON_PRINTABLE;
use crate::schedule::Unsupported;
use cops_state::json::{py_float_repr, Json, Map};
use indexmap::IndexMap;
use regex::Regex;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const UNKNOWN: &str = "bilinmiyor";

/// Bir db'nin dökümünü bozan hata (hata listesine girer).
#[derive(Debug)]
enum E {
    Db(String),
}

type R<T> = Result<T, E>;

fn terr(msg: &str) -> E {
    E::Db(format!("TypeError: {msg}"))
}

fn sql_err(e: rusqlite::Error) -> E {
    use rusqlite::ErrorCode as C;
    match &e {
        rusqlite::Error::SqliteFailure(f, m) => {
            let name = match f.code {
                C::NotADatabase | C::DatabaseCorrupt => "DatabaseError",
                _ => "OperationalError",
            };
            let msg = m.clone().unwrap_or_else(|| e.to_string());
            E::Db(format!("{name}: {msg}"))
        }
        _ => E::Db(format!("OperationalError: {e}")),
    }
}

// ---------------------------------------------------------------- protobuf (şemasız)

/// Python'un sınırsız `int`i: 64 bitlik parçalar (küçükten büyüğe), sondaki sıfır parça yok.
type Big = Vec<u64>;

fn big_trim(mut b: Big) -> Big {
    while b.last() == Some(&0) {
        b.pop();
    }
    b
}

fn big_from(n: u64) -> Big {
    big_trim(vec![n])
}

fn big_low3(b: &Big) -> u8 {
    b.first().map_or(0, |x| (*x & 7) as u8)
}

fn big_shr3(b: &Big) -> Big {
    let mut o = Vec::with_capacity(b.len());
    for i in 0..b.len() {
        let hi = b.get(i + 1).map_or(0, |x| x << 61);
        o.push((b[i] >> 3) | hi);
    }
    big_trim(o)
}

fn big_u128(b: &Big) -> Option<u128> {
    match b.len() {
        0 => Some(0),
        1 => Some(u128::from(b[0])),
        2 => Some(u128::from(b[0]) | (u128::from(b[1]) << 64)),
        _ => None,
    }
}

fn big_bits(b: &Big) -> usize {
    b.last().map_or(0, |t| {
        (b.len() - 1) * 64 + (64 - t.leading_zeros() as usize)
    })
}

/// Python `str(int)`; 4300 basamak sınırını aşan değer `ValueError` (Python 3.11+ varsayılanı).
fn big_dec(b: &Big) -> R<String> {
    let limit = || {
        E::Db("ValueError: Exceeds the limit (4300 digits) for integer string conversion".into())
    };
    if big_bits(b) > 14400 {
        return Err(limit());
    }
    let mut cur = b.clone();
    let mut parts: Vec<u64> = Vec::new();
    const D: u64 = 10_000_000_000_000_000_000;
    while !cur.is_empty() {
        let mut rem: u128 = 0;
        for x in cur.iter_mut().rev() {
            let v = (rem << 64) | u128::from(*x);
            *x = (v / u128::from(D)) as u64;
            rem = v % u128::from(D);
        }
        parts.push(rem as u64);
        cur = big_trim(cur);
    }
    let mut out = String::new();
    for (i, p) in parts.iter().rev().enumerate() {
        if i == 0 {
            out.push_str(&p.to_string());
        } else {
            out.push_str(&format!("{p:019}"));
        }
    }
    if out.is_empty() {
        out.push('0');
    }
    if out.len() > 4300 {
        return Err(limit());
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
enum PB {
    Int(Big),
    Str(String),
    List(Vec<(Big, PB)>),
}

fn varint(b: &[u8], mut i: usize) -> Option<(Big, usize)> {
    let mut n: Big = Vec::new();
    let mut s: usize = 0;
    loop {
        let &c = b.get(i)?;
        i += 1;
        let chunk = u64::from(c & 0x7F);
        if chunk != 0 {
            let (limb, off) = (s / 64, s % 64);
            if n.len() <= limb + 1 {
                n.resize(limb + 2, 0);
            }
            n[limb] |= chunk << off;
            if off > 57 {
                n[limb + 1] |= chunk >> (64 - off);
            }
        }
        s += 7;
        if c & 0x80 == 0 {
            return Some((big_trim(n), i));
        }
    }
}

/// Python `pb_decode`: çözülemezse `None`.
fn pb_decode(b: &[u8], depth: u32) -> R<Option<Vec<(Big, PB)>>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let Some((key, ni)) = varint(b, i) else {
            return Ok(None);
        };
        i = ni;
        let (f, wt) = (big_shr3(&key), big_low3(&key));
        if f.is_empty() {
            return Ok(None);
        }
        let v = match wt {
            0 => {
                let Some((v, ni)) = varint(b, i) else {
                    return Ok(None);
                };
                i = ni;
                PB::Int(v)
            }
            2 => {
                let Some((ln, ni)) = varint(b, i) else {
                    return Ok(None);
                };
                i = ni;
                let Some(ln) = big_u128(&ln).and_then(|x| usize::try_from(x).ok()) else {
                    return Ok(None);
                };
                if ln > b.len() - i {
                    return Ok(None);
                }
                let raw = &b[i..i + ln];
                i += ln;
                bytes_val(raw, depth)?
            }
            1 | 5 => {
                let n = if wt == 1 { 8 } else { 4 };
                if i + n > b.len() {
                    return Ok(None);
                }
                let mut v: u64 = 0;
                for (k, byte) in b[i..i + n].iter().enumerate() {
                    v |= u64::from(*byte) << (8 * k);
                }
                i += n;
                PB::Int(big_from(v))
            }
            _ => return Ok(None),
        };
        out.push((f, v));
    }
    Ok(Some(out))
}

/// Python `str.isprintable` (tek karakter).
fn is_printable(c: char) -> bool {
    let u = c as u32;
    NON_PRINTABLE
        .binary_search_by(|&(a, z)| {
            if u < a {
                std::cmp::Ordering::Greater
            } else if u > z {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_err()
}

fn bytes_val(raw: &[u8], depth: u32) -> R<PB> {
    if let Ok(t) = std::str::from_utf8(raw) {
        if !t.is_empty()
            && t.chars()
                .all(|c| is_printable(c) || matches!(c, '\n' | '\r' | '\t'))
        {
            return Ok(PB::Str(t.to_string()));
        }
    }
    if depth < 8 && !raw.is_empty() {
        if let Some(sub) = pb_decode(raw, depth + 1)? {
            if !sub.is_empty() {
                return Ok(PB::List(sub));
            }
        }
    }
    let mut h = String::from("hex:");
    for b in &raw[..raw.len().min(64)] {
        h.push_str(&format!("{b:02x}"));
    }
    if raw.len() > 64 {
        h.push('…');
    }
    Ok(PB::Str(h))
}

fn first_ts(x: &[(Big, PB)]) -> Option<u64> {
    for (_f, v) in x {
        if let PB::Int(b) = v {
            if let Some(n) = big_u128(b).filter(|n| (1_420_070_400..=2_051_222_400).contains(n)) {
                return Some(n as u64);
            }
        }
        if let PB::List(l) = v {
            if let Some(r) = first_ts(l) {
                return Some(r);
            }
        }
    }
    None
}

// ---------------------------------------------------------------- JSON yazımı (json.dumps ensure_ascii=False)

#[derive(Debug, Clone)]
enum J {
    Null,
    /// Python sayı metni (int ya da float repr).
    Num(String),
    Str(String),
    /// Hazır JSON metni (`Json::to_compact`).
    Raw(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

fn dump_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

impl J {
    fn dump(&self, out: &mut String) {
        match self {
            J::Null => out.push_str("null"),
            J::Num(n) | J::Raw(n) => out.push_str(n),
            J::Str(s) => dump_str(out, s),
            J::Arr(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    x.dump(out);
                }
                out.push(']');
            }
            J::Obj(o) => {
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    dump_str(out, k);
                    out.push_str(": ");
                    v.dump(out);
                }
                out.push('}');
            }
        }
    }
    fn text(&self) -> String {
        let mut s = String::new();
        self.dump(&mut s);
        s
    }
}

fn pbj(v: &PB) -> R<J> {
    Ok(match v {
        PB::Int(n) => J::Num(big_dec(n)?),
        PB::Str(s) => J::Str(s.clone()),
        PB::List(l) => jsonable(l)?,
    })
}

/// Python `_jsonable`: `[(alan, değer)]` -> `{str(alan): değer | [değerler]}` (ilk görünme sırası).
fn jsonable(l: &[(Big, PB)]) -> R<J> {
    let mut keys: Vec<String> = Vec::new();
    let mut vals: Vec<Vec<J>> = Vec::new();
    for (f, v) in l {
        let k = big_dec(f)?;
        let j = pbj(v)?;
        match keys.iter().position(|x| *x == k) {
            Some(i) => vals[i].push(j),
            None => {
                keys.push(k);
                vals.push(vec![j]);
            }
        }
    }
    Ok(J::Obj(
        keys.into_iter()
            .zip(vals)
            .map(|(k, mut v)| (k, if v.len() == 1 { v.remove(0) } else { J::Arr(v) }))
            .collect(),
    ))
}

// ---------------------------------------------------------------- SQLite (salt okunur)

/// Python `ro_sqlite_uri` (`urllib.parse.quote`: güvenli = `/` + `A-Za-z0-9_.-~`).
fn ro_uri(path: &str) -> String {
    let mut q = String::new();
    for b in path.as_bytes() {
        let c = *b;
        if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-' | b'~' | b'/') {
            q.push(c as char);
        } else {
            q.push_str(&format!("%{c:02X}"));
        }
    }
    let prefix = if q.starts_with("//") { "//" } else { "" };
    format!("file:{prefix}{q}?mode=ro")
}

fn open_ro(path: &str) -> R<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(ro_uri(path), flags).map_err(sql_err)
}

#[derive(Debug, Clone, PartialEq)]
enum V {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

fn val(r: ValueRef<'_>) -> R<V> {
    Ok(match r {
        ValueRef::Null => V::Null,
        ValueRef::Integer(i) => V::Int(i),
        ValueRef::Real(f) => V::Real(f),
        ValueRef::Text(t) => V::Text(
            String::from_utf8(t.to_vec())
                .map_err(|_| E::Db("OperationalError: Could not decode to UTF-8".into()))?,
        ),
        ValueRef::Blob(b) => V::Blob(b.to_vec()),
    })
}

fn truthy(v: &V) -> bool {
    match v {
        V::Null => false,
        V::Int(i) => *i != 0,
        V::Real(f) => *f != 0.0,
        V::Text(t) => !t.is_empty(),
        V::Blob(b) => !b.is_empty(),
    }
}

fn vj(v: &V) -> R<J> {
    Ok(match v {
        V::Null => J::Null,
        V::Int(i) => J::Num(i.to_string()),
        V::Real(f) => J::Num(py_float_repr(*f)),
        V::Text(t) => J::Str(t.clone()),
        V::Blob(_) => return Err(terr("Object of type bytes is not JSON serializable")),
    })
}

/// Python `str(v)` (özet `last_modified` için).
fn vstr(v: &V) -> R<String> {
    Ok(match v {
        V::Null => "None".into(),
        V::Int(i) => i.to_string(),
        V::Real(f) => py_float_repr(*f),
        V::Text(t) => t.clone(),
        V::Blob(_) => return Err(terr("bytes")),
    })
}

fn key_of(v: &V) -> String {
    match v {
        V::Text(t) => format!("t{t}"),
        V::Int(i) => format!("i{i}"),
        V::Null => "n".into(),
        other => format!("x{other:?}"),
    }
}

fn rows<T>(c: &Connection, sql: &str, n: usize, mut f: impl FnMut(Vec<V>) -> R<T>) -> R<Vec<T>> {
    let mut st = c.prepare(sql).map_err(sql_err)?;
    let mut q = st.query([]).map_err(sql_err)?;
    let mut out = Vec::new();
    while let Some(r) = q.next().map_err(sql_err)? {
        let mut v = Vec::with_capacity(n);
        for i in 0..n {
            v.push(val(r.get_ref(i).map_err(sql_err)?)?);
        }
        out.push(f(v)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------- gün hesabı

fn local_ymd(t: i64) -> Option<(i64, u32, u32)> {
    // SAFETY: localtime_r yalnız yerel yığın yapısına yazar.
    unsafe {
        let tt = t as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&tt, &mut tm).is_null() {
            return None;
        }
        Some((
            tm.tm_year as i64 + 1900,
            (tm.tm_mon + 1) as u32,
            tm.tm_mday as u32,
        ))
    }
}

/// Python `_valid_day(datetime.fromtimestamp(ts).strftime("%F"))` (ts saniye).
fn day_ts(ts: f64) -> String {
    if !ts.is_finite() {
        return UNKNOWN.into();
    }
    let mut t = ts.floor();
    if ((ts - t) * 1e6).round_ties_even() >= 1e6 {
        t += 1.0;
    }
    if !(-62135596800.0..=253402300799.0).contains(&t) {
        return UNKNOWN.into();
    }
    match local_ymd(t as i64) {
        Some((y, m, d)) if (2015..=2040).contains(&y) => format!("{y:04}-{m:02}-{d:02}"),
        _ => UNKNOWN.into(),
    }
}

fn day_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(\d{4})-(1[0-2]|0[1-9]|[1-9])-(3[01]|[12]\d|0[1-9]|[1-9]| [1-9])$")
            .expect("regex")
    })
}

fn parse_day(d: &str) -> Option<(i64, u32, u32)> {
    let c = day_re().captures(d)?;
    let y: i64 = c[1].parse().ok()?;
    let m: u32 = c[2].parse().ok()?;
    let dd: u32 = c[3].trim().parse().ok()?;
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if leap {
                29
            } else {
                28
            }
        }
    };
    if y < 1 || dd > dim {
        return None;
    }
    Some((y, m, dd))
}

/// Python `_valid_day`: geçerli `YYYY-MM-DD` ve yıl 2015..2040 ise girdi aynen, değilse `bilinmiyor`.
pub fn valid_day(d: &str) -> String {
    match parse_day(d) {
        Some((y, _, _)) if (2015..=2040).contains(&y) => d.to_string(),
        _ => UNKNOWN.into(),
    }
}

// ---------------------------------------------------------------- JSONL yazıcı

struct Sink {
    root: PathBuf,
    cli: String,
    written: IndexMap<String, ()>,
    handles: HashMap<String, std::io::BufWriter<File>>,
    cur: Option<String>,
}

fn slug(proj: &str) -> String {
    let mut s = String::new();
    let mut bad = false;
    for c in proj.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            s.push(c);
            bad = false;
        } else if !bad {
            s.push('-');
            bad = true;
        }
    }
    let s = s.trim_matches('-').to_string();
    if s.is_empty() || s.chars().all(|c| c == '.') {
        UNKNOWN.into()
    } else {
        s
    }
}

impl Sink {
    fn new(root: &Path, cli: &str) -> Sink {
        Sink {
            root: root.to_path_buf(),
            cli: cli.into(),
            written: IndexMap::new(),
            handles: HashMap::new(),
            cur: None,
        }
    }
    fn close_all(&mut self) {
        for h in self.handles.values_mut() {
            let _ = h.flush();
        }
        self.handles.clear();
    }
    fn push(&mut self, proj: &str, day: &str, sess: &str, row: &J) -> R<()> {
        if self.cur.as_deref() != Some(sess) {
            self.close_all();
            self.cur = Some(sess.to_string());
        }
        if sess.contains('/') || sess.contains('\0') {
            return Err(E::Db("ValueError: unsafe session id".into()));
        }
        let rel = format!("{}/{}/{}/{}.jsonl", self.cli, slug(proj), day, sess);
        if !self.handles.contains_key(&rel) {
            let p = self.root.join(&rel);
            std::fs::create_dir_all(p.parent().unwrap_or(&self.root)).map_err(io_err)?;
            let append = self.written.contains_key(&rel);
            let f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .append(append)
                .truncate(!append)
                .open(&p)
                .map_err(io_err)?;
            self.handles.insert(rel.clone(), std::io::BufWriter::new(f));
            self.written.insert(rel.clone(), ());
        }
        let mut line = row.text();
        line.push('\n');
        self.handles
            .get_mut(&rel)
            .expect("handle")
            .write_all(line.as_bytes())
            .map_err(io_err)
    }
    fn finish(mut self) -> R<Vec<String>> {
        for h in self.handles.values_mut() {
            h.flush().map_err(io_err)?;
        }
        self.handles.clear();
        Ok(self.written.into_keys().collect())
    }
}

fn io_err(e: std::io::Error) -> E {
    let n = if e.kind() == std::io::ErrorKind::PermissionDenied {
        "PermissionError"
    } else {
        "OSError"
    };
    E::Db(format!("{n}: {}", e.kind()))
}

// ---------------------------------------------------------------- codex

fn dump_codex(th: &str, st: &str, sink: &mut Sink) -> R<()> {
    let stc = open_ro(st)?;
    let mut meta: HashMap<String, (V, V)> = HashMap::new();
    for (k, c, t) in rows(&stc, "select id,cwd,title from threads", 3, |v| {
        Ok((v[0].clone(), v[1].clone(), v[2].clone()))
    })? {
        meta.insert(key_of(&k), (c, t));
    }
    let c = open_ro(th)?;
    let mut st2 = c
        .prepare("select thread_id,turn_id,item_id,rollout_ordinal,created_at_ms,item_json,item_type from thread_items order by thread_id,rollout_ordinal")
        .map_err(sql_err)?;
    let mut q = st2.query([]).map_err(sql_err)?;
    while let Some(r) = q.next().map_err(sql_err)? {
        let mut v = Vec::with_capacity(7);
        for i in 0..7 {
            v.push(val(r.get_ref(i).map_err(sql_err)?)?);
        }
        let (tid, turn, iid, ordn, ms, js, typ) = (&v[0], &v[1], &v[2], &v[3], &v[4], &v[5], &v[6]);
        let (cwd, title) = meta
            .get(&key_of(tid))
            .cloned()
            .unwrap_or((V::Text(UNKNOWN.into()), V::Text(String::new())));
        // Python `json.loads(js)`: str/bytes kabul; ayrıştırılamayan str olduğu gibi, bytes ise sonradan `TypeError` (json.dumps).
        let item = match js {
            V::Text(t) => match Json::parse(t) {
                Ok(j) => J::Raw(j.to_compact()),
                Err(_) => J::Str(t.clone()),
            },
            V::Blob(b) => match std::str::from_utf8(b)
                .ok()
                .and_then(|t| Json::parse(t).ok())
            {
                Some(j) => J::Raw(j.to_compact()),
                None => return Err(terr("Object of type bytes is not JSON serializable")),
            },
            V::Null => {
                return Err(terr(
                    "the JSON object must be str, bytes or bytearray, not NoneType",
                ))
            }
            V::Int(_) => {
                return Err(terr(
                    "the JSON object must be str, bytes or bytearray, not int",
                ))
            }
            V::Real(_) => {
                return Err(terr(
                    "the JSON object must be str, bytes or bytearray, not float",
                ))
            }
        };
        let proj = if truthy(&cwd) {
            match &cwd {
                V::Text(t) => t.clone(),
                _ => return Err(terr("expected string or bytes-like object")),
            }
        } else {
            UNKNOWN.to_string()
        };
        let day = if truthy(ms) {
            match ms {
                V::Int(i) => day_ts(*i as f64 / 1000.0),
                V::Real(f) => day_ts(f / 1000.0),
                _ => return Err(terr("unsupported operand type(s) for /")),
            }
        } else {
            UNKNOWN.into()
        };
        let V::Text(sess) = tid else {
            return Err(terr("can only concatenate str"));
        };
        let row = J::Obj(vec![
            ("ordinal".into(), vj(ordn)?),
            ("ts_ms".into(), vj(ms)?),
            ("turn".into(), vj(turn)?),
            ("item".into(), vj(iid)?),
            ("type".into(), vj(typ)?),
            ("title".into(), vj(&title)?),
            ("cwd".into(), vj(&cwd)?),
            ("data".into(), item),
        ]);
        sink.push(&proj, &day, sess, &row)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- gemini / agy

fn cwd_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#""11": "\\n.(/(?:home|tmp|root)/[^"\\]+)""#).expect("regex"))
}

fn blob_opt(v: &V) -> R<Option<&[u8]>> {
    match v {
        V::Null => Ok(None),
        V::Blob(b) if b.is_empty() => Ok(None),
        V::Blob(b) => Ok(Some(b)),
        _ => Err(terr("unsupported operand type(s) for &")),
    }
}

fn gemini_cwd(c: &Connection) -> R<String> {
    let pls = rows(
        c,
        "select step_payload from steps where step_payload is not null order by idx limit 15",
        1,
        |v| Ok(v[0].clone()),
    )?;
    for pl in pls {
        let Some(b) = blob_opt(&pl)? else { continue };
        if let Some(d) = pb_decode(b, 0)? {
            if !d.is_empty() {
                if let Some(m) = cwd_re().captures(&jsonable(&d)?.text()) {
                    return Ok(m[1].to_string());
                }
            }
        }
    }
    Ok(UNKNOWN.into())
}

struct Summary {
    project: String,
    title: V,
    last_modified: V,
}

/// Python `_summary` (önbelleksiz; geçici hata = o ana dek okunan satırlar).
fn summary(db: &str) -> Option<Summary> {
    let sdb = Path::new(db)
        .parent()?
        .parent()?
        .join("conversation_summaries.db");
    let fname = Path::new(db).file_name()?.to_string_lossy().into_owned();
    let want: String = fname
        .chars()
        .take(fname.chars().count().saturating_sub(3))
        .collect();
    let mut found: Option<Summary> = None;
    let Ok(sc) = open_ro(&sdb.to_string_lossy()) else {
        return None;
    };
    let Ok(mut st) = sc.prepare("select conversation_id,title,workspace_uris,last_modified_time from conversation_summaries") else { return None };
    let Ok(mut q) = st.query([]) else { return None };
    while let Ok(Some(r)) = q.next() {
        let mut v = Vec::new();
        for i in 0..4 {
            match r.get_ref(i).map_err(sql_err).and_then(val) {
                Ok(x) => v.push(x),
                Err(_) => return found,
            }
        }
        let V::Text(cid) = &v[0] else { continue };
        let uris = match &v[2] {
            V::Text(t) if !t.is_empty() => t.clone(),
            _ => "[]".into(),
        };
        let u = first_uri(&uris);
        let project = u.strip_prefix("file://").map(str::to_string).unwrap_or(u);
        let title = if truthy(&v[1]) {
            v[1].clone()
        } else {
            V::Text(String::new())
        };
        if *cid == want {
            found = Some(Summary {
                project,
                title,
                last_modified: v[3].clone(),
            });
        }
    }
    found
}

/// `next(iter(json.loads(uris or "[]") or []), "")`, str değilse `""`.
fn first_uri(uris: &str) -> String {
    match Json::parse(uris) {
        Ok(Json::Array(a)) => match a.into_iter().next() {
            Some(Json::Str(s)) => s,
            _ => String::new(),
        },
        Ok(Json::Object(m)) => m.into_iter().next().map(|(k, _)| k).unwrap_or_default(),
        Ok(Json::Str(s)) => s.chars().next().map(String::from).unwrap_or_default(),
        _ => String::new(),
    }
}

fn dump_gemini(db: &str, sink: &mut Sink) -> R<()> {
    let sess = Path::new(db)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sess: String = {
        let n = sess.chars().count();
        sess.chars().take(n.saturating_sub(3)).collect()
    };
    let c = open_ro(db)?;
    let summ = summary(db);
    let proj = match &summ {
        Some(s) if !s.project.is_empty() => s.project.clone(),
        _ => gemini_cwd(&c)?,
    };
    let mut sday = UNKNOWN.to_string();
    for md0 in rows(&c, "select metadata from steps order by idx", 1, |v| {
        Ok(v[0].clone())
    })? {
        let d0 = match blob_opt(&md0)? {
            None => UNKNOWN.to_string(),
            Some(b) => match pb_decode(b, 0)?.and_then(|d| first_ts(&d)) {
                Some(t) => day_ts(t as f64),
                None => UNKNOWN.to_string(),
            },
        };
        if d0 != UNKNOWN {
            sday = d0;
            break;
        }
    }
    if sday == UNKNOWN {
        if let Some(s) = &summ {
            let lm = if truthy(&s.last_modified) {
                vstr(&s.last_modified)?
            } else {
                String::new()
            };
            let head: String = lm.chars().take(10).collect();
            sday = valid_day(&head);
        }
    }
    if let Some(s) = &summ {
        let row = J::Obj(vec![(
            "summary".into(),
            J::Obj(vec![
                ("title".into(), vj(&s.title)?),
                ("workspace".into(), J::Str(s.project.clone())),
                ("last_modified".into(), vj(&s.last_modified)?),
            ]),
        )]);
        sink.push(&proj, &sday, &sess, &row)?;
    }
    let steps = rows(
        &c,
        "select idx,step_type,status,metadata,step_payload,render_info from steps order by idx",
        6,
        Ok,
    )?;
    for v in steps {
        let mdd = match blob_opt(&v[3])? {
            Some(b) => pb_decode(b, 0)?,
            None => None,
        };
        let ts = mdd.as_deref().and_then(first_ts);
        let pl = blob_opt(&v[4])?;
        let mut pld = match pl {
            Some(b) => pb_decode(b, 0)?,
            None => None,
        };
        if let (Some(p), Some(m)) = (pld.as_mut(), mdd.as_ref()) {
            if !p.is_empty() && !m.is_empty() {
                p.retain(|(f, x)| !(*f == big_from(5) && matches!(x, PB::List(l) if l == m)));
            }
        }
        let payload = match &pld {
            Some(p) if !p.is_empty() => jsonable(p)?,
            _ => match pl {
                Some(b) => J::Str(
                    b.iter()
                        .map(|x| format!("{x:02x}"))
                        .collect::<String>()
                        .chars()
                        .take(200)
                        .collect(),
                ),
                None => J::Null,
            },
        };
        let metadata = match &mdd {
            Some(m) if !m.is_empty() => jsonable(m)?,
            _ => J::Null,
        };
        let row = J::Obj(vec![
            ("idx".into(), vj(&v[0])?),
            ("step_type".into(), vj(&v[1])?),
            ("status".into(), vj(&v[2])?),
            ("ts".into(), ts.map_or(J::Null, |t| J::Num(t.to_string()))),
            ("metadata".into(), metadata),
            ("payload".into(), payload),
        ]);
        let d = ts.map_or_else(|| UNKNOWN.to_string(), |t| day_ts(t as f64));
        sink.push(&proj, if d == UNKNOWN { &sday } else { &d }, &sess, &row)?;
    }
    for v in rows(
        &c,
        "select idx,data,size from gen_metadata order by idx",
        3,
        Ok,
    )? {
        let d = match blob_opt(&v[1])? {
            Some(b) => pb_decode(b, 0)?,
            None => None,
        };
        let data = match &d {
            Some(x) if !x.is_empty() => jsonable(x)?,
            _ => J::Null,
        };
        let row = J::Obj(vec![
            ("gen_metadata_idx".into(), vj(&v[0])?),
            ("data".into(), data),
        ]);
        sink.push(&proj, &sday, &sess, &row)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- kaynak keşfi (`_db_sources`)

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbSource {
    /// `codex` | `gemini`.
    pub cli: String,
    pub sub: String,
    pub path: String,
}

fn join(a: &str, b: &str) -> String {
    Path::new(a).join(b).to_string_lossy().into_owned()
}

/// `os.listdir` (okunamazsa boş); glob `*` joker adı gizli (`.` ile başlayan) dosyaları eşleştirmez.
fn names(dir: &str) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn visible(n: &str) -> bool {
    !n.starts_with('.')
}

fn lexists(p: &str) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// `glob(base/*/conversations/*.db)` (sıralı).
fn glob_conv(base: &str) -> Vec<String> {
    let mut out = Vec::new();
    for sub in names(base).into_iter().filter(|n| visible(n)) {
        let conv = join(&join(base, &sub), "conversations");
        if !lexists(&conv) {
            continue;
        }
        for f in names(&conv)
            .into_iter()
            .filter(|n| visible(n) && n.ends_with(".db"))
        {
            out.push(join(&conv, &f));
        }
    }
    out.sort();
    out
}

fn host_slug(s: &str) -> String {
    slug_keep(s)
}

/// `re.sub(r"[^A-Za-z0-9._-]+", "-", s)` (kenar `-` kırpılmaz).
fn slug_keep(s: &str) -> String {
    let mut o = String::new();
    let mut bad = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            o.push(c);
            bad = false;
        } else if !bad {
            o.push('-');
            bad = true;
        }
    }
    o
}

fn base_name(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn parent_name(p: &str, up: usize) -> String {
    let mut q = Path::new(p);
    for _ in 0..up {
        q = q.parent().unwrap_or(q);
    }
    base_name(&q.to_string_lossy())
}

/// `glob(mir/*/extract)` (sıralı).
fn glob_extracts(mir: &str) -> Vec<String> {
    let mut v: Vec<String> = names(mir)
        .into_iter()
        .filter(|n| visible(n))
        .map(|n| join(&join(mir, &n), "extract"))
        .filter(|p| lexists(p))
        .collect();
    v.sort();
    v
}

pub fn db_sources(home: &str, mirror: &str, reviewer: &str) -> Vec<DbSource> {
    let mut out: Vec<DbSource> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let src = |cli: &str, sub: &str, p: &str| DbSource {
        cli: cli.into(),
        sub: sub.into(),
        path: p.into(),
    };
    for base in [join(home, ".gemini"), join(mirror, "gemini")] {
        for p in glob_conv(&base) {
            let key = (parent_name(&p, 2), base_name(&p));
            if seen.insert(key.clone()) {
                out.push(src("gemini", &key.0, &p));
            }
        }
    }
    for base in [reviewer.to_string(), join(&join(mirror, "reviewer"), "agy")] {
        let mut ps: Vec<String> = Vec::new();
        for h in names(&base)
            .into_iter()
            .filter(|n| n.starts_with("agy_home"))
        {
            let gem = join(&join(&base, &h), ".gemini");
            if lexists(&gem) {
                ps.extend(glob_conv(&gem));
            }
        }
        ps.sort();
        for p in ps {
            // p = base/agy_home*/.gemini/<alt>/conversations/<f>.db
            let alt = format!("reviewer-{}-{}", parent_name(&p, 4), parent_name(&p, 2));
            if seen.insert((alt.clone(), base_name(&p))) {
                out.push(src("gemini", &alt, &p));
            }
        }
    }
    for ex in glob_extracts(mirror) {
        let rh = host_slug(&parent_name(&ex, 1));
        for p in glob_conv(&join(&ex, ".gemini")) {
            out.push(src("gemini", &format!("{rh}-{}", parent_name(&p, 2)), &p));
        }
    }
    for base in [join(home, ".codex"), join(mirror, "codex")] {
        let (th, st) = (
            join(&base, "thread_history_1.sqlite"),
            join(&base, "state_5.sqlite"),
        );
        if Path::new(&th).exists() && Path::new(&st).exists() {
            out.push(src("codex", "", &th));
            break;
        }
    }
    for ex in glob_extracts(mirror) {
        let rh = host_slug(&parent_name(&ex, 1));
        let (th, st) = (
            join(&join(&ex, ".codex"), "thread_history_1.sqlite"),
            join(&join(&ex, ".codex"), "state_5.sqlite"),
        );
        if Path::new(&th).exists() && Path::new(&st).exists() {
            out.push(src("codex", &rh, &th));
        }
    }
    out
}

/// Python `db_sig`: ana dosya + `-wal`.
pub fn db_sig(p: &str) -> std::io::Result<String> {
    use std::os::unix::fs::MetadataExt;
    let s = std::fs::metadata(p)?;
    let mut sig = format!("{}:{}", s.len(), s.mtime());
    if let Ok(w) = std::fs::metadata(format!("{p}-wal")) {
        sig.push_str(&format!(":w{}:{}", w.len(), w.mtime()));
    }
    Ok(sig)
}

// ---------------------------------------------------------------- stage birleştirme

fn same_bytes(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (ma, mb) = (std::fs::metadata(a)?, std::fs::metadata(b)?);
    if ma.len() != mb.len() {
        return Ok(false);
    }
    let (mut fa, mut fb) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = fa.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        fb.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

fn local_noon(day: &str) -> Option<f64> {
    let (y, m, d) = parse_day(day)?;
    // SAFETY: mktime yalnız yerel yığın yapısını okur/yazar.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = (y - 1900) as i32;
        tm.tm_mon = (m - 1) as i32;
        tm.tm_mday = d as i32;
        tm.tm_hour = 12;
        tm.tm_isdst = -1;
        let t = libc::mktime(&mut tm);
        if t == -1 {
            None
        } else {
            Some(t as f64)
        }
    }
}

fn mtime_f(p: &Path) -> std::io::Result<f64> {
    let m = std::fs::metadata(p)?.modified()?;
    Ok(match m.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    })
}

fn set_mtime(p: &Path, t: f64) -> std::io::Result<()> {
    let st = if t >= 0.0 {
        UNIX_EPOCH + Duration::from_secs_f64(t)
    } else {
        UNIX_EPOCH - Duration::from_secs_f64(-t)
    };
    File::options().write(true).open(p)?.set_modified(st)
}

/// Python `_merge_stage`: içerik aynıysa eski dosya (mtime dahil) korunur; farklıysa mtime = max(içerik günü öğlen, eski + 1 sn).
fn merge_stage(tmp: &Path, stage: &Path, rels: &[String]) -> std::io::Result<()> {
    for rel in rels {
        let (new, old) = (tmp.join(rel), stage.join(rel));
        let day = rel.rsplit('/').nth(1).unwrap_or("");
        let mut t = match valid_day(day) {
            d if d != UNKNOWN => local_noon(day).unwrap_or(mtime_f(&new)?),
            _ => mtime_f(&new)?,
        };
        if old.exists() {
            if same_bytes(&old, &new)? {
                continue;
            }
            t = t.max(mtime_f(&old)? + 1.0);
        }
        if let Some(p) = old.parent() {
            std::fs::create_dir_all(p)?;
        }
        set_mtime(&new, t)?;
        std::fs::rename(&new, &old)?;
    }
    Ok(())
}

fn mkdtemp(parent: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    loop {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = parent.join(format!(".stage-new-{}-{nanos:x}-{n}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Python `stage_dumps(stage, stamps, home)`: değişen db'leri `stage/<cli>/...` altına JSONL döker; `stamps` yerinde güncellenir.
/// Dönüş `{dumped, skipped, errors, files}`. Hata db başına yutulur; stage/tmp dizini kurulamazsa (Python'da istisna) [`Unsupported`] (`stamps` o noktaya dek güncellenmiş olabilir, çağıran sonucu atarsa yazılmaz).
pub fn stage_dumps(
    stage: &str,
    stamps: &mut IndexMap<String, String>,
    home: &str,
    mirror: &str,
    reviewer: &str,
) -> Result<Json, Unsupported> {
    let (mut dumped, mut skipped, mut files) = (0i64, 0i64, 0i64);
    let mut errors: Vec<String> = Vec::new();
    for s in db_sources(home, mirror, reviewer) {
        let p = &s.path;
        if std::fs::metadata(p).is_err() {
            continue;
        }
        let Ok(sig) = db_sig(p) else { continue };
        if stamps.get(p) == Some(&sig) {
            skipped += 1;
            continue;
        }
        std::fs::create_dir_all(stage).map_err(|_| Unsupported)?;
        let abs = std::path::absolute(stage).map_err(|_| Unsupported)?;
        let tmp = mkdtemp(abs.parent().unwrap_or(Path::new("/"))).map_err(|_| Unsupported)?;
        let res: R<Vec<String>> = (|| {
            let rels = if s.cli == "codex" {
                let cli = if s.sub.is_empty() {
                    "codex".to_string()
                } else {
                    format!("codex/{}", s.sub)
                };
                let mut sink = Sink::new(&tmp, &cli);
                let st = join(
                    &Path::new(p)
                        .parent()
                        .map(|x| x.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    "state_5.sqlite",
                );
                dump_codex(p, &st, &mut sink)?;
                sink.finish()?
            } else {
                let mut sink = Sink::new(&tmp, &format!("gemini/{}", s.sub));
                dump_gemini(p, &mut sink)?;
                sink.finish()?
            };
            merge_stage(&tmp, Path::new(stage), &rels).map_err(io_err)?;
            Ok(rels)
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        match res {
            Ok(rels) => {
                stamps.insert(p.clone(), sig);
                dumped += 1;
                files += rels.len() as i64;
            }
            Err(E::Db(m)) => errors.push(format!("{p}: {m}").chars().take(200).collect()),
        }
    }
    let mut m = Map::new();
    m.insert("dumped".into(), Json::Int(dumped));
    m.insert("skipped".into(), Json::Int(skipped));
    m.insert(
        "errors".into(),
        Json::Array(errors.into_iter().map(Json::Str).collect()),
    );
    m.insert("files".into(), Json::Int(files));
    Ok(Json::Object(m))
}

// ---------------------------------------------------------------- Hooks bağı

/// `chat_backup` için yerel döküm köprüsü: [`Hooks::stage_dumps`] gerçek, diğer adımlar (`remote_pull`, `raw_to_remote`, `upload_files`,
/// tgz ingest/budama) varsayılan: [`Unsupported`] (tgz yoksa ingest/budama boş). Bu yüzden `raw_remote` ayarı ya da uzak arşiv varken iş hâlâ
/// `Unsupported` verebilir.
pub struct LocalDump {
    pub home: String,
    /// `None` = `stage` yolundan türet (`<durum dizini>/backups/chat-dump`); Python `_mirror_root`/`REVIEWER_ROOT` gerçek ev kuralı.
    pub claudeops_dir: Option<String>,
    pub mirror: Option<String>,
    pub reviewer: Option<String>,
    /// rclone adımları (`raw_to_remote`, `upload_files`) için süreç kapısı + `socket.gethostname()`; `None` = bu adımlar [`Unsupported`].
    pub rclone: Option<(Box<dyn Sys + Send + Sync>, String)>,
    /// `remote_pull` için aktarım fabrikası `(host, shell oturumu) -> Transport`; `None` = [`Unsupported`] (gerçek panel HTTP aktarımı yok).
    pub transport: Option<TransportFactory>,
}

/// `(host, shell oturumu)` -> uzak shell aktarımı (bkz. [`crate::chat_pull::Transport`]).
pub type TransportFactory =
    Box<dyn Fn(&str, &str) -> Box<dyn crate::chat_pull::Transport> + Send + Sync>;

impl LocalDump {
    /// rclone çağrıları `sys` üzerinden (testte sahte, canlıda `RealSys`); `hostname` uzak yolun host dilimi.
    pub fn with_rclone(mut self, sys: Box<dyn Sys + Send + Sync>, hostname: &str) -> Self {
        self.rclone = Some((sys, hostname.into()));
        self
    }
    pub fn with_transport(mut self, f: TransportFactory) -> Self {
        self.transport = Some(f);
        self
    }
    pub fn with_claudeops_dir(mut self, dir: &str) -> Self {
        self.claudeops_dir = Some(dir.into());
        self
    }
    /// Gerçek ev: ayna `<durum dizini>/backups/chat-mirror`, reviewer `<durum dizini>/steward/stewards/reviewer`; dizin `stage`den türetilir.
    pub fn for_home(home: &str) -> Self {
        LocalDump {
            home: home.into(),
            claudeops_dir: None,
            mirror: None,
            reviewer: None,
            rclone: None,
            transport: None,
        }
    }
    pub fn with_roots(home: &str, mirror: &str, reviewer: &str) -> Self {
        LocalDump {
            home: home.into(),
            claudeops_dir: None,
            mirror: Some(mirror.into()),
            reviewer: Some(reviewer.into()),
            rclone: None,
            transport: None,
        }
    }
    fn roots(&self, stage: &str) -> Result<(String, String), Unsupported> {
        if let (Some(m), Some(r)) = (&self.mirror, &self.reviewer) {
            return Ok((m.clone(), r.clone()));
        }
        let dir = match &self.claudeops_dir {
            Some(d) => d.clone(),
            None => {
                let p = Path::new(stage);
                if !p.ends_with("backups/chat-dump") {
                    return Err(Unsupported);
                }
                p.parent()
                    .and_then(Path::parent)
                    .ok_or(Unsupported)?
                    .to_string_lossy()
                    .into_owned()
            }
        };
        Ok((
            join(&join(&dir, "backups"), "chat-mirror"),
            join(&join(&join(&dir, "steward"), "stewards"), "reviewer"),
        ))
    }
}

impl Hooks for LocalDump {
    fn stage_dumps(
        &self,
        stage: &str,
        stamps: &mut IndexMap<String, String>,
    ) -> Result<Json, Unsupported> {
        let (m, r) = self.roots(stage)?;
        stage_dumps(stage, stamps, &self.home, &m, &r)
    }

    /// Python `raw_to_remote` (rclone copy --update, iş başına hata birikir). rclone kapısı yoksa [`Unsupported`].
    fn raw_to_remote(&self, remote: &str) -> Result<String, Unsupported> {
        let (sys, host) = self.rclone.as_ref().ok_or(Unsupported)?;
        let (mir, rev) = self.roots("")?;
        let gem: [&str; 4] = [
            "*/conversations/*.db",
            "*/conversations/*.db-wal",
            "*/conversation_summaries.db",
            "*/conversation_summaries.db-wal",
        ];
        let cdx: [&str; 2] = ["*.sqlite", "*.sqlite-wal"];
        let mut jobs: Vec<(String, String, Vec<&str>)> = vec![
            (join(&self.home, ".gemini"), "gemini".into(), gem.to_vec()),
            (join(&mir, "gemini"), "gemini".into(), gem.to_vec()),
            (join(&self.home, ".codex"), "codex".into(), cdx.to_vec()),
            (join(&mir, "codex"), "codex".into(), cdx.to_vec()),
        ];
        for ex in glob_extracts(&mir) {
            let rh = host_slug(&parent_name(&ex, 1));
            jobs.push((join(&ex, ".gemini"), format!("{rh}/gemini"), gem.to_vec()));
            jobs.push((join(&ex, ".codex"), format!("{rh}/codex"), cdx.to_vec()));
        }
        for base in [rev, join(&mir, "reviewer/agy")] {
            let mut gds: Vec<String> = names(&base)
                .into_iter()
                .filter(|n| visible(n) && n.starts_with("agy_home"))
                .map(|n| join(&join(&base, &n), ".gemini"))
                .filter(|p| lexists(p))
                .collect();
            gds.sort();
            for gd in gds {
                jobs.push((
                    gd.clone(),
                    format!("reviewer/{}/gemini", parent_name(&gd, 1)),
                    gem.to_vec(),
                ));
            }
        }
        for base in [join(&self.home, ".copilot"), join(&mir, "copilot")] {
            jobs.push((
                base,
                "copilot".into(),
                vec!["/session-store.db", "/session-store.db-wal"],
            ));
        }
        let mut errs: Vec<String> = Vec::new();
        for (src, name, inc) in jobs {
            if !Path::new(&src).is_dir() {
                continue;
            }
            let mut cmd: Vec<String> = ["rclone", "copy", "--update", "--transfers", "4"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            cmd.push(src);
            cmd.push(format!(
                "{}/{}/{}",
                remote.trim_end_matches('/'),
                host,
                name
            ));
            for i in inc {
                cmd.push("--include".into());
                cmd.push(i.into());
            }
            let (rc, out) = sys.run(&cmd, None, &[], 10800, true);
            if let Some(e) = rclone_err(rc, &out) {
                errs.push(format!("{name}: {e}"));
            }
        }
        Ok(errs.join("; "))
    }

    /// Python `chat_remote.pull(PanelTransport(host, sess), host, day, dest)`: `dest` arşivin yerel yolu. Aktarım fabrikası yoksa [`Unsupported`].
    fn remote_pull(
        &self,
        host: &str,
        session: &str,
        day: &str,
        dest: &str,
    ) -> Result<PullResult, Unsupported> {
        let f = self.transport.as_ref().ok_or(Unsupported)?;
        let tx = f(host, session);
        let t0 = std::time::Instant::now();
        Ok(crate::chat_pull::pull(
            tx.as_ref(),
            host,
            day,
            dest,
            None,
            3600.0,
            15.0,
            &|s| std::thread::sleep(Duration::from_secs_f64(s)),
            &|| t0.elapsed().as_secs_f64(),
        ))
    }

    /// Python `ingest_remote_archives` (tgz -> `extract/`, güvensiz veri; bkz. [`crate::chat_ingest`]).
    fn ingest_remote_archives(&self, mirror: &str) -> Result<IndexMap<String, Json>, Unsupported> {
        Ok(crate::chat_ingest::ingest_remote_archives(mirror))
    }

    /// Python `prune_remote_archives`: host başına en yeni `keep` tgz kalır; yalnız en yeni arşiv doğrulanmışsa (`extract/.done` damgası) silinir.
    fn prune_remote_archives(
        &self,
        mirror: &str,
        keep: i64,
        apply: bool,
    ) -> Result<Vec<(String, u64)>, Unsupported> {
        let keep = keep.max(1) as usize;
        let mut out = Vec::new();
        let mut hosts: Vec<String> = names(mirror).into_iter().filter(|n| visible(n)).collect();
        hosts.sort();
        for h in hosts {
            let hd = join(mirror, &h);
            let mut tgzs: Vec<(std::time::SystemTime, String)> = names(&hd)
                .into_iter()
                .filter(|n| visible(n) && n.ends_with(".tgz"))
                .filter_map(|n| {
                    let p = join(&hd, &n);
                    std::fs::metadata(&p)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .map(|t| (t, p))
                })
                .collect();
            tgzs.sort();
            if tgzs.len() <= keep {
                continue;
            }
            let newest = &tgzs[tgzs.len() - 1].1;
            let Some(stamp) = arch_stamp(newest) else {
                continue;
            };
            match std::fs::read_to_string(join(&join(&hd, "extract"), ".done")) {
                Ok(d) if d == stamp => {}
                _ => continue,
            }
            for (_, old) in &tgzs[..tgzs.len() - keep] {
                let Ok(m) = std::fs::metadata(old) else {
                    continue;
                };
                out.push((old.clone(), m.len()));
                if apply {
                    let _ = std::fs::remove_file(old);
                }
            }
        }
        Ok(out)
    }

    /// Python `upload_files`: `<remote>/<host>/repo-disi/<dest>` (rclone copyto); canlı SQLite `-wal`deki yazımlarla ([`db_snapshot`]).
    fn upload_files(
        &self,
        remote: &str,
        files: &[(String, String)],
    ) -> Result<IndexMap<String, String>, Unsupported> {
        let (sys, host) = self.rclone.as_ref().ok_or(Unsupported)?;
        let base = format!("{}/{}/repo-disi", remote.trim_end_matches('/'), host);
        let mut bad = IndexMap::new();
        for (src, dest) in files {
            let Ok(td) = mkdtemp(&std::env::temp_dir()).map(TmpDir) else {
                bad.insert(src.clone(), "OSError".into());
                continue;
            };
            let send = match db_snapshot(src, &td.0.join("db").to_string_lossy()) {
                Ok(p) => p,
                Err(e) => {
                    bad.insert(src.clone(), e.chars().take(150).collect());
                    continue;
                }
            };
            let cmd: Vec<String> = vec![
                "rclone".into(),
                "copyto".into(),
                send,
                format!("{base}/{dest}"),
            ];
            let (rc, out) = sys.run(&cmd, None, &[], 3600, true);
            if let Some(e) = rclone_err(rc, &out) {
                bad.insert(src.clone(), e);
            }
        }
        Ok(bad)
    }
}

/// Silinince içiyle birlikte giden geçici dizin.
struct TmpDir(PathBuf);
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Python `_db_snapshot`: yüklenecek dosya; SQLite ise `-wal` dahil tutarlı kopya (`out`), değilse `src`. Kopya alınamaz ve yanında dolu
/// `-wal`/`-journal` varsa hata (yalnız ana dosya eksik yedek olurdu).
fn db_snapshot(src: &str, out: &str) -> Result<String, String> {
    let mut head = Vec::new();
    let read = File::open(src).and_then(|f| f.take(20).read_to_end(&mut head));
    if read.is_err() || !head.starts_with(b"SQLite format 3\0") {
        return Ok(src.into());
    }
    let wal = format!("{src}-wal");
    if head.get(18..20) == Some(&[2u8, 2][..]) && !Path::new(&wal).exists() {
        return Ok(src.into()); // WAL kipi, açık tutan yok: ana dosya tam; açmak yanına -shm bırakır
    }
    let Err(E::Db(e)) = backup_db(src, out) else {
        return Ok(out.into());
    };
    let nonempty = |p: &str| std::fs::metadata(p).is_ok_and(|m| m.len() > 0);
    if nonempty(&wal) || nonempty(&format!("{src}-journal")) {
        Err(e)
    } else {
        Ok(src.into())
    }
}

/// Python `sqlite3.Connection.backup(pages=-1, sleep=0.25)`: tek adım; meşgul/kilitliyse bekleyip yeniden (burada SINIRLI: 30 sn).
fn backup_db(src: &str, out: &str) -> R<()> {
    use rusqlite::backup::{Backup, StepResult};
    let a = open_ro(src)?;
    let mut b = Connection::open(out).map_err(sql_err)?;
    let bk = Backup::new(&a, &mut b).map_err(sql_err)?;
    for _ in 0..120 {
        if bk.step(-1).map_err(sql_err)? == StepResult::Done {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(E::Db("OperationalError: database is locked".into()))
}

/// Python `_arch_stamp`: `ad:boyut:mtime_ns`.
pub(crate) fn arch_stamp(tgz: &str) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(tgz).ok()?;
    let ns = m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128;
    Some(format!("{}:{}:{}", base_name(tgz), m.len(), ns))
}

/// Python `rc=<kod> <stderr son 150 karakter>`; başlatılamaz/zaman aşımı (`127`, boş) = `OSError`.
fn rclone_err(rc: i32, out: &str) -> Option<String> {
    match rc {
        0 => None,
        127 if out.is_empty() => Some("OSError".into()),
        _ => {
            let n = out.chars().count();
            let tail: String = out.chars().skip(n.saturating_sub(150)).collect();
            Some(format!("rc={rc} {tail}"))
        }
    }
}
