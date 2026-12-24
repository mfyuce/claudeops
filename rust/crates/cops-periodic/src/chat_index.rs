//! C7 dilim 9b: Python `chat_index.py` (repo başına `INDEX.jsonl` + `INDEX.md`) birebir. Yalnız dosyanın başı (64 KB) ve sonu (16 KB) okunur.
//! Bulunamayan alan boş kalır. Python'un `json.loads`unun kabul edip Rust ayrıştırıcısının bilmediği `NaN`/`Infinity` satırı [`Unsupported`].
use crate::schedule::Unsupported;
use cops_state::json::{py_float_repr as float_repr, Json, Map};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

type R<T> = Result<T, Unsupported>;

const HEAD: u64 = 64 * 1024;
const TAIL: u64 = 16 * 1024;

/// `INDEX.jsonl` satırı (alan sırası Python ile aynı).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: String,
    pub cli: String,
    pub host: String,
    pub project: String,
    pub cwd: String,
    pub session: String,
    pub title: String,
    pub first: String,
    pub last: String,
    pub bytes: u64,
    pub path: String,
}

impl Row {
    fn to_json(&self) -> Json {
        let mut m = Map::new();
        for (k, v) in [
            ("kind", &self.kind),
            ("cli", &self.cli),
            ("host", &self.host),
            ("project", &self.project),
            ("cwd", &self.cwd),
            ("session", &self.session),
            ("title", &self.title),
            ("first", &self.first),
            ("last", &self.last),
        ] {
            m.insert(k.to_string(), Json::Str(v.clone()));
        }
        m.insert("bytes".into(), Json::Int(self.bytes as i64));
        m.insert("path".into(), Json::Str(self.path.clone()));
        Json::Object(m)
    }
}

/// Python `bytes.splitlines()` (yalnız `\n`, `\r`, `\r\n`).
fn splitlines(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut start = 0;
    while i < b.len() {
        if b[i] == b'\n' || b[i] == b'\r' {
            out.push(&b[start..i]);
            if b[i] == b'\r' && i + 1 < b.len() && b[i + 1] == b'\n' {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    if start < b.len() {
        out.push(&b[start..]);
    }
    out
}

fn rsplit1_first(b: &[u8], sep: u8) -> &[u8] {
    match b.iter().rposition(|c| *c == sep) {
        Some(i) => &b[..i],
        None => b,
    }
}

fn split1_last(b: &[u8], sep: u8) -> &[u8] {
    match b.iter().position(|c| *c == sep) {
        Some(i) => &b[i + 1..],
        None => b,
    }
}

/// Python `_lines`: başın ve sonun tam satırları (JSON nesnesi olanlar). Okuma hatası `Err(io)`; o ana dek toplananlar `out`ta.
fn lines(path: &Path, size: u64, out: &mut Vec<Map>) -> R<std::io::Result<()>> {
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return Ok(Err(e)),
    };
    let mut head = Vec::new();
    if let Err(e) = (&mut f).take(HEAD).read_to_end(&mut head) {
        return Ok(Err(e));
    }
    let mut tail = Vec::new();
    if size > HEAD {
        let pos = HEAD.max(size.saturating_sub(TAIL));
        if let Err(e) = f
            .seek(SeekFrom::Start(pos))
            .and_then(|_| f.read_to_end(&mut tail))
        {
            return Ok(Err(e));
        }
    }
    let mut chunks: Vec<&[u8]> = vec![if size > HEAD {
        rsplit1_first(&head, b'\n')
    } else {
        &head
    }];
    if !tail.is_empty() {
        chunks.push(split1_last(&tail, b'\n'));
    }
    for ch in chunks {
        for ln in splitlines(ch) {
            let Ok(s) = std::str::from_utf8(ln) else {
                continue;
            };
            match Json::parse(s) {
                Ok(Json::Object(m)) => out.push(m),
                Ok(_) => {}
                Err(_) => {
                    if s.contains("NaN") || s.contains("Infinity") {
                        return Err(Unsupported);
                    }
                }
            }
        }
    }
    Ok(Ok(()))
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

fn text_of(v: &Json) -> String {
    match v {
        Json::Str(s) => s.clone(),
        Json::Object(m) => {
            let c = m
                .get("content")
                .filter(|x| x.truthy())
                .or_else(|| m.get("text").filter(|x| x.truthy()));
            match c {
                Some(x) => text_of(x),
                None => String::new(),
            }
        }
        Json::Array(a) => a
            .iter()
            .filter(|x| matches!(x, Json::Str(_) | Json::Object(_)))
            .map(text_of)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn local_hms(t: i64) -> Option<String> {
    // SAFETY: localtime_r yalnız yerel yığın yapısına yazar.
    unsafe {
        let tt = t as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&tt, &mut tm).is_null() {
            return None;
        }
        let y = tm.tm_year as i64 + 1900;
        if !(1..=9999).contains(&y) {
            return None;
        }
        Some(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            y,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        ))
    }
}

/// Dilimli ISO damganın epoch saniyesi (`YYYY-MM-DD?HH:MM[:SS[.kesir]](Z|±HH:MM)`). Dilimsiz ya da tanınmayan
/// biçim `None`: çağıran ilk 19 karakteri aynen verir (Python'da dilimsiz damga da aynı çıkar).
fn zoned_epoch(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        part.iter().try_fold(0i64, |v, c| {
            c.is_ascii_digit().then(|| v * 10 + i64::from(c - b'0'))
        })
    };
    let sep = |at: usize, c: u8| (b.get(at) == Some(&c)).then_some(());
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    sep(4, b'-')?;
    sep(7, b'-')?;
    let (h, mi) = (num(11, 2)?, num(14, 2)?);
    sep(13, b':')?;
    let (mut at, mut sec) = (16, 0);
    if b.get(at) == Some(&b':') {
        sec = num(17, 2)?;
        at = 19;
        if b.get(at) == Some(&b'.') {
            at += 1;
            while b.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
        }
    }
    let offset = match b.get(at..)? {
        b"Z" => 0,
        z @ [sign @ (b'+' | b'-'), ..] if z.len() == 6 && z[3] == b':' => {
            let v = num(at + 1, 2)? * 3600 + num(at + 4, 2)? * 60;
            if *sign == b'-' {
                -v
            } else {
                v
            }
        }
        _ => return None,
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days_in = match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + i64::from(leap),
        _ => return None,
    };
    if y < 1 || d < 1 || d > days_in || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    // gün sayısı (Howard Hinnant, `days_from_civil`)
    let yy = y - i64::from(mo <= 2);
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * ((mo + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60 + sec - offset)
}

/// Python `_iso`.
fn iso(v: &Json) -> R<String> {
    let num = match v {
        Json::Int(i) => Some(*i as f64),
        Json::Float(f) => Some(*f),
        Json::Bool(b) => Some(f64::from(u8::from(*b))),
        Json::BigInt(_) => return Err(Unsupported),
        _ => None,
    };
    if let Some(mut x) = num {
        if x.is_nan() || x <= 0.0 {
            return Ok(String::new());
        }
        if x > 1e11 {
            x /= 1000.0;
        }
        if !x.is_finite() {
            return Ok(String::new());
        }
        let mut t = x.floor();
        let us = ((x - t) * 1e6).round_ties_even();
        if us >= 1e6 {
            t += 1.0;
        }
        if !(-62135596800.0..=253402300799.0).contains(&t) {
            return Ok(String::new());
        }
        return Ok(local_hms(t as i64).unwrap_or_default());
    }
    if let Json::Str(s) = v {
        let n = s.chars().count();
        if n >= 10 {
            let first4: Vec<char> = s.chars().take(4).collect();
            if first4.iter().any(|c| !c.is_ascii() && c.is_numeric()) {
                return Err(Unsupported);
            }
            if first4.iter().all(|c| c.is_ascii_digit()) {
                // dilimli damga (`...Z` = UTC, `+03:00`) sayısal yolla aynı biçime (yerel saat) çevrilir
                if let Some(t) = (n > 10).then(|| zoned_epoch(s)).flatten() {
                    if let Some(local) = local_hms(t) {
                        return Ok(local);
                    }
                }
                return Ok(s.chars().take(19).collect());
            }
        }
    }
    Ok(String::new())
}

fn valid_day(d: &str) -> String {
    let b = d.as_bytes();
    let ok = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    if ok {
        d.to_string()
    } else {
        String::new()
    }
}

struct Class {
    kind: &'static str,
    cli: String,
    host: Option<String>,
    project: String,
    session: String,
    day: String,
}

fn stem(s: &str) -> String {
    // os.path.splitext: son noktadan sonrası (baştaki noktalar uzantı sayılmaz)
    let base_start = s.rfind('/').map_or(0, |i| i + 1);
    let base = &s[base_start..];
    let lead = base.len() - base.trim_start_matches('.').len();
    match base[lead..].rfind('.') {
        Some(i) => s[..base_start + lead + i].to_string(),
        None => s.to_string(),
    }
}

/// Python `classify`.
fn classify(rel: &str) -> Option<Class> {
    let norm = rel.replace('\\', "/");
    let p: Vec<&str> = norm.split('/').collect();
    let last = p[p.len() - 1];
    let cls = |kind, cli: &str, host: Option<&str>, project: &str, session: String, day: &str| {
        Some(Class {
            kind,
            cli: cli.to_string(),
            host: host.map(str::to_string),
            project: project.to_string(),
            session,
            day: day.to_string(),
        })
    };
    if p[0] == "memory" && p.len() >= 5 {
        return cls("memory", p[2], Some(p[1]), p[3], p[4..].join("/"), "");
    }
    if p[0] != "local" || p.len() < 3 {
        return None;
    }
    let area = p[1];
    if area == "gemini-brain" || area == "gemini-brain-hosts" {
        return None;
    }
    if area == "claude-reviewer-projects" {
        return cls(
            "chat",
            "claude-reviewer",
            None,
            if p.len() > 3 { p[2] } else { "" },
            stem(last),
            "",
        );
    }
    if area == "copilot-sessions" && p.len() >= 4 {
        return cls("chat", "copilot", None, "", p[2].to_string(), "");
    }
    // ^(claude|codex)-(.+)-(projects|sessions)$
    for cli in ["claude", "codex"] {
        if let Some(rest) = area.strip_prefix(&format!("{cli}-")) {
            for suf in ["projects", "sessions"] {
                if let Some(h) = rest.strip_suffix(&format!("-{suf}")) {
                    if !h.is_empty() {
                        let proj = if suf == "projects" && p.len() > 3 {
                            p[2]
                        } else {
                            ""
                        };
                        return cls("chat", cli, Some(h), proj, stem(last), "");
                    }
                }
            }
        }
    }
    if area == "claude-ucli" {
        return cls("chat", "claude-ucli", None, p[2], stem(last), "");
    }
    if area == "claude-projects" {
        return cls("chat", "claude", None, p[2], stem(last), "");
    }
    if area == "codex-dump" && p.len() >= 6 {
        return cls("chat", "codex", Some(p[2]), p[3], stem(last), p[4]);
    }
    if area == "codex-dump" && p.len() >= 5 {
        return cls("chat", "codex", None, p[2], stem(last), p[3]);
    }
    if area == "gemini-dump" && p.len() >= 6 {
        return cls(
            "chat",
            &format!("gemini/{}", p[2]),
            None,
            p[3],
            stem(last),
            p[4],
        );
    }
    if area == "codex-sessions" {
        return cls("chat", "codex", None, "", stem(last), "");
    }
    cls("other", area, None, "", stem(last), "")
}

fn py_str(v: &Json) -> R<String> {
    Ok(match v {
        Json::Str(s) => s.clone(),
        Json::Int(i) => i.to_string(),
        Json::Bool(b) => if *b { "True" } else { "False" }.into(),
        Json::Float(f) => float_repr(*f),
        _ => return Err(Unsupported),
    })
}

fn first_truthy<'a>(c: &[Option<&'a Json>]) -> Option<&'a Json> {
    c.iter().flatten().copied().find(|x| x.truthy())
}

/// Python `entry`.
pub fn entry(repo: &str, rel: &str, host: &str) -> R<Option<Row>> {
    let Some(c) = classify(rel) else {
        return Ok(None);
    };
    let full = Path::new(repo).join(rel);
    let Ok(md) = std::fs::metadata(&full) else {
        return Ok(None);
    };
    let size = md.len();
    let day = valid_day(&c.day);
    let mut e = Row {
        kind: c.kind.to_string(),
        cli: c.cli.clone(),
        host: c.host.clone().unwrap_or_else(|| host.to_string()),
        project: c.project.clone(),
        cwd: String::new(),
        session: c.session.clone(),
        title: String::new(),
        first: day.clone(),
        last: day,
        bytes: size,
        path: rel.to_string(),
    };
    if c.kind != "chat" || !rel.ends_with(".jsonl") {
        return Ok(Some(e));
    }
    let (mut first, mut last) = (String::new(), String::new());
    let mut ds: Vec<Map> = Vec::new();
    let _ = lines(&full, size, &mut ds)?;
    let empty = Map::new();
    for d in &ds {
        let tsv = first_truthy(&[d.get("timestamp"), d.get("ts")]).or_else(|| d.get("ts_ms"));
        let ts = match tsv {
            Some(v) => iso(v)?,
            None => String::new(),
        };
        if !ts.is_empty() {
            first = if !first.is_empty() && first <= ts {
                first
            } else {
                ts.clone()
            };
            last = if last >= ts { last } else { ts };
        }
        let pl = match d.get("payload") {
            Some(Json::Object(m)) => m,
            _ => &empty,
        };
        let sm = match d.get("summary") {
            Some(Json::Object(m)) => m,
            _ => &empty,
        };
        if let Some(cwd) = first_truthy(&[d.get("cwd"), pl.get("cwd"), sm.get("workspace")]) {
            if e.cwd.is_empty() {
                e.cwd = py_str(cwd)?;
            }
        }
        let summ_str = match d.get("summary") {
            Some(s @ Json::Str(_)) => Some(s),
            _ => None,
        };
        let t = first_truthy(&[
            d.get("customTitle"),
            d.get("title"),
            sm.get("title"),
            summ_str,
            pl.get("title"),
        ]);
        if let Some(Json::Str(t)) = t {
            if e.title.is_empty() {
                e.title = t.chars().take(100).collect();
            }
        }
        if e.title.is_empty() && d.get("type").and_then(Json::as_str) == Some("user") {
            let tx = py_strip(&text_of(d.get("message").unwrap_or(&Json::Null))).replace('\n', " ");
            if !tx.is_empty() && !tx.starts_with('<') {
                e.title = tx.chars().take(100).collect();
            }
        }
    }
    if !first.is_empty() {
        e.first = first;
    }
    if !last.is_empty() {
        e.last = last;
    }
    Ok(Some(e))
}

/// Python `build` (kararlı sıralama: kind, cli, project, first, session).
pub fn build(repo: &str, files: &[String], host: &str) -> R<Vec<Row>> {
    let mut out = Vec::new();
    for r in files {
        if let Some(x) = entry(repo, r, host)? {
            out.push(x);
        }
    }
    out.sort_by(|a, b| {
        (&a.kind, &a.cli, &a.project, &a.first, &a.session)
            .cmp(&(&b.kind, &b.cli, &b.project, &b.first, &b.session))
    });
    Ok(out)
}

/// Python `render_md`.
pub fn render_md(entries: &[Row], name: &str) -> String {
    struct Agg {
        n: usize,
        first: String,
        last: String,
        bytes: u64,
    }
    let mut agg: BTreeMap<(String, String, String), Agg> = BTreeMap::new();
    for e in entries {
        let a = agg
            .entry((e.kind.clone(), e.cli.clone(), e.project.clone()))
            .or_insert(Agg {
                n: 0,
                first: String::new(),
                last: String::new(),
                bytes: 0,
            });
        a.n += 1;
        a.bytes += e.bytes;
        if !e.first.is_empty() && (a.first.is_empty() || e.first < a.first) {
            a.first = e.first.clone();
        }
        if !e.last.is_empty() && e.last > a.last {
            a.last = e.last.clone();
        }
    }
    let mut lines = vec![
        format!("# {name} INDEX"),
        String::new(),
        format!("{} dosya; ayrıntı: INDEX.jsonl (alanlar: kind, cli, host, project, cwd, session, title, first, last, bytes, path).", entries.len()),
        String::new(),
    ];
    for kind in ["chat", "memory", "other"] {
        let rows: Vec<_> = agg.iter().filter(|(k, _)| k.0 == kind).collect();
        if rows.is_empty() {
            continue;
        }
        lines.push(format!("## {kind}"));
        lines.push(String::new());
        lines.push("| cli | proje | dosya | ilk | son | KB |".into());
        lines.push("|---|---|---:|---|---|---:|".into());
        for ((_k, cli, proj), v) in rows {
            let f: String = v.first.chars().take(10).collect();
            let l: String = v.last.chars().take(10).collect();
            lines.push(format!(
                "| {cli} | {} | {} | {} | {} | {} |",
                if proj.is_empty() { "-" } else { proj },
                v.n,
                if f.is_empty() { "?" } else { &f },
                if l.is_empty() { "?" } else { &l },
                v.bytes / 1024
            ));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

/// Python `write_index`: `INDEX.jsonl` + `INDEX.md` yazar; dönüş göreli yollar.
pub fn write_index(repo: &str, files: &[String], host: &str) -> R<std::io::Result<Vec<String>>> {
    let ents = build(repo, files, host)?;
    let mut jl = String::new();
    for e in &ents {
        jl.push_str(&e.to_json().to_compact());
        jl.push('\n');
    }
    let name = Path::new(repo.trim_end_matches('/'))
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    let md = render_md(&ents, &name);
    let r = std::fs::write(Path::new(repo).join("INDEX.jsonl"), jl)
        .and_then(|_| std::fs::write(Path::new(repo).join("INDEX.md"), md));
    Ok(r.map(|_| vec!["INDEX.jsonl".to_string(), "INDEX.md".to_string()]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stem_cases() {
        assert_eq!(stem("a.jsonl"), "a");
        assert_eq!(stem(".hidden"), ".hidden");
        assert_eq!(stem("a.b.c"), "a.b");
        assert_eq!(stem("noext"), "noext");
    }

    #[test]
    fn splitlines_cases() {
        let v: Vec<&[u8]> = splitlines(b"a\r\nb\rc\n");
        assert_eq!(v, vec![&b"a"[..], b"b", b"c"]);
    }

    #[test]
    fn valid_day_cases() {
        assert_eq!(valid_day("2026-12-11"), "2026-12-11");
        assert_eq!(valid_day("bilinmiyor"), "");
    }
}

#[cfg(test)]
mod zoned_tests {
    use super::zoned_epoch;

    #[test]
    fn zoned_stamps_only() {
        assert_eq!(zoned_epoch("2023-11-20T09:00:00.123Z"), Some(1_700_470_800));
        assert_eq!(
            zoned_epoch("2023-11-20T12:00:00+03:00"),
            Some(1_700_470_800)
        );
        assert_eq!(zoned_epoch("2023-11-20 09:00Z"), Some(1_700_470_800));
        assert_eq!(zoned_epoch("2023-11-20T09:00:00"), None);
        assert_eq!(zoned_epoch("2023-02-29T00:00:00Z"), None);
    }
}
