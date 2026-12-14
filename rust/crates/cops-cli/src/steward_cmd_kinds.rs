//! `cops steward jobs kinds [--service S] [--kind K]` (Python `commands/steward.py` `_cmd_jobs_kinds` +
//! `steward_jobs.{request_json,parse_kinds,closest_kinds,format_kinds}`). SALT OKUR: tek `GET <url>/api/jobs/kinds`, hiçbir belge yazılmaz.
//!
//! Ağ kuralları (CLAUDE.md "Loopback'e kimlik bilgisi gönderen Rust bağlantısı"): yalnız düz `http://` + loopback ana bilgisayar
//! (`127.0.0.1`, `localhost`, `[::1]`) Rust'ta yürür; [`cops_loopback::Client`] token'ı yalnız dosyadan, bağlantıdan sonra
//! `upstream_guard` dinleyiciyi doğruladıktan SONRA gönderir (argv/ortam/günlüğe girmez); yönlendirme İZLENMEZ (3xx hata). Kasıtlı fark:
//! dinleyici başka hesabınsa Rust token göndermeden `hata: <ad>: dinleyici doğrulanamadı: ...` der (Python gönderirdi).
//! Başlık farkları (Host/Accept/User-Agent) yalnız sunucu tarafında görünür.
//!
//! Python'a devir (`Err`, argv aynen; istek öncesi devirlerde HİÇ bayt gitmez, sonrakiler aynı salt-okuma GET'in yinelenmesidir):
//! loopback-dışı/https/ayrıştırılamayan url, token dosyası okunamaz ya da Rust'ın kabul etmediği, bağlantı kurulamadı, zaman aşımı/protokol
//! hatası, gövde 4 MiB üstü ya da Rust'ın (serde) çözemediği JSON (`NaN`, dev sayı, tek başına vekil kod), alan türü `format_kinds`ın
//! Python'da çökeceği ya da Rust'ın biçimlemediği biçimde (ör. `params` nesne değil).
use crate::steward_cmd_b as b;
use cops_loopback::{Client, Error};
use cops_state::{Json, StateDocs};
use cops_steward_core::pyc;
use serde_json::{Map, Value};
use std::net::{SocketAddr, ToSocketAddrs};
use std::time::Duration;

const DELEGATE: &str = "jobs kinds: Rust'ın yürütmediği biçim";
const KINDS_PATH: &str = "/api/jobs/kinds";
/// `steward_jobs.HTTP_TIMEOUT`.
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
/// `request_json`: `resp.read(4 * 1024 * 1024)`.
const READ_CAP: usize = 4 * 1024 * 1024;
/// `steward_jobs.MAX_FILES`.
const MAX_FILES: usize = 50;

pub(crate) struct Svc {
    pub url: String,
    pub token_file: String,
}

/// `load_services()` + `default_service()`: `Ok(Err(metin))` = Python'un bastığı hata (çıkış 1).
fn pick_service(
    docs: &StateDocs,
    want: &str,
) -> Result<Result<(String, Svc), String>, &'static str> {
    let path = docs.dir().join("steward").join("services.json");
    let d = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => b::doc(docs, &path).ok_or(DELEGATE)?,
        Ok(_) => return Err(DELEGATE),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(DELEGATE),
    };
    let mut svcs: Vec<(String, cops_state::Map)> = match d {
        Some(Json::Object(m)) => m
            .into_iter()
            .filter(|(k, _)| b::valid_name(k))
            .filter_map(|(k, v)| match v {
                Json::Object(o) => Some((k, o)),
                _ => None,
            })
            .collect(),
        _ => vec![],
    };
    let name = if !want.is_empty() {
        want.to_string()
    } else if svcs.iter().any(|(n, _)| n == "varaka") {
        "varaka".to_string()
    } else if svcs.len() == 1 {
        svcs[0].0.clone()
    } else {
        String::new()
    };
    let Some(pos) = svcs.iter().position(|(n, _)| *n == name) else {
        let hint = if name.is_empty() {
            String::new()
        } else {
            format!(" ({name})")
        };
        return Ok(Err(format!(
            "hata: kayıtlı servis yok{hint}; insan ekler: py/cops steward service add"
        )));
    };
    let (_, rec) = svcs.swap_remove(pos);
    let url = match rec.get("url") {
        Some(Json::Str(s)) => s.clone(),
        _ => return Err(DELEGATE),
    };
    let token_file = match rec.get("auth") {
        Some(Json::Object(a)) => match a.get("token_file") {
            Some(Json::Str(s)) => s.clone(),
            _ => return Err(DELEGATE),
        },
        _ => return Err(DELEGATE),
    };
    if token_file.is_empty() {
        return Err(DELEGATE);
    }
    let token_file = if token_file == "~" || token_file.starts_with("~/") {
        let h = std::env::var("HOME")
            .ok()
            .filter(|h| !h.is_empty())
            .ok_or(DELEGATE)?;
        format!("{}{}", h.trim_end_matches('/'), &token_file[1..])
    } else if token_file.starts_with('~') {
        return Err(DELEGATE);
    } else {
        token_file
    };
    Ok(Ok((name, Svc { url, token_file })))
}

/// `http://HOST[:PORT][/yol]` (HOST loopback; kullanıcı bilgisi/sorgu/parça YOK, yol yalnız güvenli karakter): adaylar + yol öneki.
fn parse_url(url: &str) -> Option<(Vec<SocketAddr>, String)> {
    let rest = url.strip_prefix("http://")?;
    let (auth, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if !path
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'.' | b'_' | b'~' | b'-'))
    {
        return None;
    }
    let (host, port) = if let Some(r) = auth.strip_prefix('[') {
        let (h, p) = r.split_once(']')?;
        (h, p.strip_prefix(':').map(str::to_string))
    } else {
        match auth.split_once(':') {
            Some((h, p)) => (h, Some(p.to_string())),
            None => (auth, None),
        }
    };
    let port: u16 = match port {
        None => 80,
        Some(p) if !p.is_empty() && p.len() <= 5 && p.bytes().all(|c| c.is_ascii_digit()) => {
            p.parse().ok().filter(|p| *p != 0)?
        }
        Some(_) => return None,
    };
    if !matches!(host, "127.0.0.1" | "localhost" | "::1") {
        return None;
    }
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .ok()?
        .filter(|a| a.ip().to_canonical().is_loopback())
        .collect();
    (!addrs.is_empty()).then_some((addrs, path.to_string()))
}

// ---- parse_kinds / format_kinds (SAF) ---------------------------------------------------------------------------------

type Row = Map<String, Value>;

/// `parse_kinds(body)`.
fn parse_kinds(body: &Value) -> Vec<Row> {
    let items = match body {
        Value::Object(m) => m.get("kinds").unwrap_or(body),
        other => other,
    };
    let with_name = |x: &Row, n: String| {
        let mut r = x.clone();
        r.insert("name".into(), Value::String(n));
        r
    };
    match items {
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| match v {
                Value::Object(o) => with_name(o, k.clone()),
                _ => {
                    let mut r = Row::new();
                    r.insert("name".into(), Value::String(k.clone()));
                    r
                }
            })
            .collect(),
        Value::Array(a) => {
            let mut out = Vec::new();
            for x in a {
                match x {
                    Value::Object(o) => {
                        let pick = [o.get("kind"), o.get("name")]
                            .into_iter()
                            .flatten()
                            .find(|v| pyc::truthy(v));
                        if let Some(v) = pick {
                            out.push(with_name(o, pyc::str_of(v)));
                        }
                    }
                    Value::String(s) if !s.is_empty() => {
                        let mut r = Row::new();
                        r.insert("name".into(), Value::String(s.clone()));
                        out.push(r);
                    }
                    _ => {}
                }
            }
            out
        }
        _ => vec![],
    }
}

fn pad(s: &str, n: usize) -> String {
    let mut o = s.to_string();
    for _ in s.chars().count()..n {
        o.push(' ');
    }
    o
}

fn name_of(r: &Row) -> &str {
    r.get("name").and_then(Value::as_str).unwrap_or("")
}

/// `difflib.SequenceMatcher(None, a, b).ratio()` (isjunk yok, `autojunk` b < 200 karakterde devre dışı: çağıran sınırlar).
fn ratio(a: &[char], b: &[char]) -> f64 {
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    let mut b2j: std::collections::HashMap<char, Vec<usize>> = std::collections::HashMap::new();
    for (j, c) in b.iter().enumerate() {
        b2j.entry(*c).or_default().push(j);
    }
    let longest = |alo: usize, ahi: usize, blo: usize, bhi: usize| -> (usize, usize, usize) {
        let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0usize);
        let mut j2len: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        for (i, c) in a.iter().enumerate().take(ahi).skip(alo) {
            let mut newj2len: std::collections::HashMap<usize, usize> =
                std::collections::HashMap::new();
            if let Some(js) = b2j.get(c) {
                for &j in js {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let k = j2len.get(&j.wrapping_sub(1)).copied().unwrap_or(0) + 1;
                    newj2len.insert(j, k);
                    if k > bestsize {
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                }
            }
            j2len = newj2len;
        }
        (besti, bestj, bestsize)
    };
    let mut matches = 0usize;
    let mut queue = vec![(0usize, a.len(), 0usize, b.len())];
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = longest(alo, ahi, blo, bhi);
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

/// `closest_kinds(kind, names, 3)`; `None` = 200+ karakterli ad (difflib `autojunk` devreye girer: Python'a).
fn closest_kinds(kind: &str, names: &[&str]) -> Option<Vec<String>> {
    let low_full = pyc::lower(kind);
    let low = low_full.trim_matches('`');
    let mut uniq: Vec<&str> = names.iter().copied().filter(|x| !x.is_empty()).collect();
    uniq.sort_unstable();
    uniq.dedup();
    let lowers: Vec<(String, &str)> = uniq.iter().map(|x| (pyc::lower(x), *x)).collect();
    if lowers.iter().any(|(l, _)| l.chars().count() >= 200) {
        return None;
    }
    let (mut sub, mut rest): (Vec<&str>, Vec<(&str, f64)>) = (vec![], vec![]);
    let low_chars: Vec<char> = low.chars().collect();
    for (l, x) in &lowers {
        if !low.is_empty() && (l.contains(low) || low.contains(l.as_str())) {
            sub.push(x);
        } else {
            let lc: Vec<char> = l.chars().collect();
            rest.push((x, ratio(&low_chars, &lc)));
        }
    }
    rest.sort_by(|p, q| {
        (-p.1)
            .partial_cmp(&(-q.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Some(
        sub.into_iter()
            .chain(rest.into_iter().map(|(x, _)| x))
            .take(3)
            .map(str::to_string)
            .collect(),
    )
}

fn file_rule_text() -> String {
    format!("dosyalar proje dizini İÇİNDE olmalı (dışı, symlink dahil, reddedilir), en çok {MAX_FILES} dosya")
}

/// `dict(r.get("params") or {})`: yanlış-benzeri = boş; nesne = kopya; başka (Python'da `dict(...)` ya çöker ya başka biçimde açar) = devir.
fn params_of(r: &Row) -> Result<Row, &'static str> {
    match r.get("params") {
        None => Ok(Row::new()),
        Some(Value::Object(o)) => Ok(o.clone()),
        Some(v) if !pyc::truthy(v) => Ok(Row::new()),
        Some(_) => Err(DELEGATE),
    }
}

fn truthy_key(r: &Row, k: &str) -> bool {
    r.get(k).is_some_and(pyc::truthy)
}

/// `format_kinds(service, rows, kind)`.
fn format_kinds(service: &str, rows: &[Row], kind: &str) -> Result<String, &'static str> {
    if !kind.is_empty() {
        let Some(r) = rows.iter().find(|x| name_of(x) == kind) else {
            let names: Vec<&str> = rows.iter().map(name_of).collect();
            let sug = closest_kinds(kind, &names).ok_or(DELEGATE)?;
            let tail = if sug.is_empty() {
                String::new()
            } else {
                format!(" (en yakın: {})", sug.join(", "))
            };
            return Ok(format!("hata: {service}: tür yok: {kind}{tail}"));
        };
        let mut params = params_of(r)?;
        let limits = params.shift_remove("limits");
        let avail = r.get("available").is_none_or(pyc::truthy);
        let reason = match r.get("unavailable_reason") {
            Some(v) if pyc::truthy(v) => pyc::str_of(v),
            _ => "?".to_string(),
        };
        let mut lines = vec![format!(
            "{service}/{kind}: {}{}{}",
            if truthy_key(r, "writes") {
                "yazar"
            } else {
                "salt okur"
            },
            if truthy_key(r, "idempotent") {
                ", tekrar çalıştırılabilir"
            } else {
                ""
            },
            if avail {
                String::new()
            } else {
                format!("  [KULLANILAMAZ: {reason}]")
            }
        )];
        if truthy_key(r, "requires") {
            let req: Vec<String> = match &r["requires"] {
                Value::Array(a) => a.iter().map(pyc::str_of).collect(),
                Value::String(s) => s.chars().map(String::from).collect(),
                Value::Object(o) => o.keys().cloned().collect(),
                _ => return Err(DELEGATE),
            };
            lines.push(format!("  gerektirir: {}", req.join(", ")));
        }
        for (k, v) in &params {
            lines.push(format!("  param {k}: {}", pyc::str_of(v)));
        }
        if let Some(Value::Object(l)) = &limits {
            for (k, v) in l {
                lines.push(format!("  limit {k}: {}", pyc::str_of(v)));
            }
        }
        lines.push(format!("  {}", file_rule_text()));
        return Ok(lines.join("\n"));
    }
    let mut lines = vec![
        format!("{service}: {} iş türü ({})", rows.len(), file_rule_text()),
        format!(
            "{} {} {} PARAMETRELER",
            pad("TÜR", 22),
            pad("YAZAR", 6),
            pad("HAZIR", 6)
        ),
    ];
    for r in rows {
        let ps: Vec<String> = params_of(r)?
            .keys()
            .filter(|k| *k != "limits")
            .cloned()
            .collect();
        lines.push(format!(
            "{} {} {} {}",
            pad(name_of(r), 22),
            pad(
                if truthy_key(r, "writes") {
                    "evet"
                } else {
                    "hayır"
                },
                6
            ),
            pad(
                if r.get("available").is_none_or(pyc::truthy) {
                    "evet"
                } else {
                    "hayır"
                },
                6
            ),
            ps.join(", ")
        ));
    }
    lines.push("ayrıntı: py/cops steward jobs kinds --kind TÜR".into());
    Ok(lines.join("\n"))
}

/// Gövde → JSON (`_parse_json`): boş = `{}`; çözülemeyen ya da Rust'ın Python ile aynı okuyamayacağı = devir.
fn parse_body(raw: &[u8]) -> Result<Value, &'static str> {
    if raw.len() > READ_CAP {
        return Err(DELEGATE);
    }
    if raw.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    // 18 basamaktan uzun sayı dizisi: serde f64'e düşer, Python tam sayıyı korur
    let mut run = 0usize;
    for c in raw {
        run = if c.is_ascii_digit() { run + 1 } else { 0 };
        if run > 18 {
            return Err(DELEGATE);
        }
    }
    serde_json::from_slice(raw).map_err(|_| DELEGATE)
}

/// `_cmd_jobs_kinds`: `Ok((stdout, çıkış kodu))`.
pub fn run(docs: &StateDocs, service: &str, kind: &str) -> Result<(String, i32), &'static str> {
    let (name, svc) = match pick_service(docs, service)? {
        Ok(p) => p,
        Err(text) => return Ok((format!("{text}\n"), 1)),
    };
    let (addrs, prefix) = parse_url(&svc.url).ok_or(DELEGATE)?;
    let path = format!("{prefix}{KINDS_PATH}");
    let mut resp = None;
    for addr in addrs {
        let mut c = Client::new(addr, &svc.token_file);
        c.timeout = HTTP_TIMEOUT;
        match c.request("GET", &path, None) {
            Ok(r) => {
                resp = Some(r);
                break;
            }
            Err(Error::Refused(m)) => {
                return Ok((format!("hata: {name}: dinleyici doğrulanamadı: {m}\n"), 1))
            }
            // token okunamadı/kabul edilmedi, bağlanılamadı, zaman aşımı, protokol: Python'a (aynı çıktıyı o üretir)
            Err(Error::Io(m)) if m.starts_with("bağlanılamadı") => continue,
            Err(_) => return Err(DELEGATE),
        }
    }
    let resp = resp.ok_or(DELEGATE)?;
    let err = |t: String| Ok((format!("hata: {name}: {t}\n"), 1));
    match resp.status {
        401 | 403 => return err(format!("HTTP {} (kimlik/yetki)", resp.status)),
        500..=u16::MAX => return err(format!("HTTP {}", resp.status)),
        300..=399 => {
            return err(format!("HTTP {} yönlendirme (izlenmez)", resp.status));
        }
        200 => {}
        s => return err(format!("HTTP {s}")),
    }
    let body = parse_body(&resp.body)?;
    let rows = parse_kinds(&body);
    Ok((format!("{}\n", format_kinds(&name, &rows, kind)?), 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn url_rules() {
        assert!(parse_url("http://127.0.0.1:8080").is_some());
        assert_eq!(parse_url("http://127.0.0.1:8080/x/y").unwrap().1, "/x/y");
        assert!(parse_url("http://[::1]:9/").is_some());
        assert!(parse_url("https://127.0.0.1:8080").is_none());
        assert!(parse_url("http://example.com").is_none());
        assert!(parse_url("http://u:p@127.0.0.1").is_none());
        assert!(parse_url("http://127.0.0.1:8080/a?b=1").is_none());
        assert!(parse_url("http://127.0.0.1:0").is_none());
        assert!(parse_url("http://127.0.0.1:99999").is_none());
    }

    #[test]
    fn kinds_parse_shapes() {
        let rows = parse_kinds(&json!({"kinds": {"a": {"name": "x", "writes": true}, "b": 3}}));
        assert_eq!(rows.len(), 2);
        assert_eq!(name_of(&rows[0]), "a");
        let rows = parse_kinds(&json!([{"kind": "k1"}, {"name": "n2"}, "s3", "", 5, {"x": 1}]));
        assert_eq!(
            rows.iter().map(name_of).collect::<Vec<_>>(),
            ["k1", "n2", "s3"]
        );
        assert!(parse_kinds(&json!("x")).is_empty());
    }

    #[test]
    fn difflib_ratio_matches_known_values() {
        let c = |s: &str| s.chars().collect::<Vec<_>>();
        // Python: SequenceMatcher(None, "abcd", "bcde").ratio() == 0.75
        assert_eq!(ratio(&c("abcd"), &c("bcde")), 0.75);
        assert_eq!(ratio(&c(""), &c("")), 1.0);
        assert_eq!(ratio(&c("embed"), &c("embed")), 1.0);
    }
}
