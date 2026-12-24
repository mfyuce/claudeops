//! Dış iş kuyruğu (varaka) istemcisinin saf kararları, C8a ikinci yarı: `py/claudeops/steward_jobs.py`nin hızlı yol
//! ayrıştırıcısı (`STEWARD-JOB` gövdesinden doğrudan gönderilebilir istek), `.sql` dosyası okuması, iş türü kataloğu
//! (ayrıştırma, en yakın tür, tablo), servis adresi doğrulaması, çok parçalı yüklemenin dosya adı, yanıt gövdesi çözümü
//! ve tekilleştirme anahtarı.
//!
//! SAF: dosya içeriği, dosya özetleri (sha256) ve yanıt baytları parametreyle gelir. Python standart kütüphanesinin
//! karşılıkları (`json`, `urllib.parse`, `ipaddress`, `difflib`, `hashlib.sha256`) `crate::pylib`te. Python'un geçerli
//! saydığı ama `serde_json::Value`nun tutamadığı JSON değeri SONUÇTA kalırsa (NaN/sonsuz, i64/u64 dışı tam sayı, eşi
//! olmayan vekil) ve Python'da `RecursionError` veren derinlikte `BadValue` döner (taşınmadı). G/Ç yapanlar
//! (`token_file_warning`, `resolve_local_files`, `default_service`, `load_services`, `file_sha256`, `MultipartBody`,
//! HTTP, `submit_job`) burada yok.

use crate::cards::BadValue;
use crate::jobs::{first_truthy, text_or, MAX_FILES};
use crate::prompts::{bad, items_of};
use crate::pyc;
use crate::pylib::{self, Decoded, JsonError};
use crate::recovery::{doc, truthy_at};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::LazyLock;

type Doc = Map<String, Value>;

/// Beyin turu beklenmeden gönderilebilen türler (sıralı; Python'da `frozenset`).
///
/// py: steward_jobs.JOB_AUTO_KINDS
pub const JOB_AUTO_KINDS: [&str; 4] = ["embed", "import_registry", "import_shamela", "sql_readonly"];
/// py: steward_jobs.KINDS_HINT
pub const KINDS_HINT: &str = "tür listesi: py/cops steward jobs kinds [--kind TÜR]";
/// Çitli sorgu (`re.S | re.I`).
///
/// py: steward_jobs._SQL_FENCE_RE
pub const SQL_FENCE_RE: &str = r"^```(?:sql)?\s*(.*?)\s*```$";
/// SELECT/WITH ile başlayan sorgu (`re.I`).
///
/// py: steward_jobs._SQL_START_RE
pub const SQL_START_RE: &str = r"^\s*(select|with)\b";
/// `parse_auto_request`: `.sql` dosyası jetonu (satır içi desen, `re.I`).
pub const SQL_FILE_RE: &str = r"\.sql$";
/// `parse_auto_request`: uzantılı (dosya sayılan) jeton (satır içi desen).
pub const FILE_TOKEN_RE: &str = r"\.[A-Za-z0-9]{1,6}$";
/// `_safe_filename`: `_` ile değiştirilen karakterler (satır içi desen).
pub const UNSAFE_FILENAME_RE: &str = r#"[\x00-\x1f\x7f"\\]"#;

/// Python'da geçerli, Rust'ta tutulamayan JSON değeri sonuçta kaldı (bkz. modül belgesi).
const LOSSY: &str = "JSON değeri Rust'ta tutulamıyor (NaN/sonsuz, i64/u64 dışı tam sayı ya da eşi olmayan vekil)";
const RECURSION: &str = "JSON iç içe derinliği sınırı aştı (Python RecursionError)";

type Re = LazyLock<Option<Regex>>;

// `\s` `pyc::py_pattern` ile Python tanımına çevrilir. `re.I`: Python'da `i`/`İ`/`ı` denk (girdi `pyc::ci_input`tan
// geçer), `s`/`ſ` Rust `(?i)`de de denk. Python `$` sondaki tek `\n`den önce de eşleşir: girdiler kırpılmış ya da
// boşluksuz jeton olduğundan fark doğmaz.
static SQL_FENCE: Re = LazyLock::new(|| Regex::new(&pyc::py_pattern(&format!("(?si){SQL_FENCE_RE}"))).ok());
static SQL_START: LazyLock<Option<fancy_regex::Regex>> =
    LazyLock::new(|| pyc::py_regex(&format!("(?i){SQL_START_RE}")));
static SQL_FILE: Re = LazyLock::new(|| Regex::new(&format!("(?i){SQL_FILE_RE}")).ok());
static FILE_TOKEN: Re = LazyLock::new(|| Regex::new(FILE_TOKEN_RE).ok());

fn found(re: &Re, s: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(s))
}

/// `_SQL_START_RE.match(s)`
fn starts_sql(s: &str) -> bool {
    pyc::is_match(&SQL_START, &pyc::ci_input(s))
}

/// `JsonError` -> `Ok(None)` (Python `ValueError` yakalanır) ya da `BadValue` (`RecursionError` yakalanmaz).
fn decoded(r: Result<Decoded, JsonError>) -> Result<Option<Decoded>, BadValue> {
    match r {
        Ok(d) => Ok(Some(d)),
        Err(JsonError::Invalid) => Ok(None),
        Err(JsonError::Recursion) => Err(BadValue(RECURSION.into())),
    }
}

/// NP-6 iletisi (Python `ValueError` metni).
pub const REMOTE_HTTP_ERROR: &str = "uzak servis https:// olmalı (http yalnız loopback ya da özel ağ IP'si)";

/// `localhost`, loopback ya da yerel ağ IP literali (DNS adı değil: rebinding yok). `host` = `SplitResult.hostname`.
///
/// py: steward_jobs._local_host
pub fn local_host(host: &str) -> bool {
    if host == "localhost" {
        return true;
    }
    // Python `ipaddress` IPv6 bölge kimliğini (`%eth0`) kabul eder ve ağ üyeliğinde yok sayar
    let ip = match host.split_once('%') {
        Some((addr, zone)) if !zone.is_empty() && !zone.contains('%') => addr.parse::<Ipv6Addr>().map(IpAddr::V6).ok(),
        Some(_) => None,
        None => host.parse::<IpAddr>().ok(),
    };
    let ip = match ip {
        Some(IpAddr::V6(v6)) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        Some(v4) => v4,
        None => return false,
    };
    match ip {
        IpAddr::V4(a) => a.is_loopback() || a.is_private(),
        IpAddr::V6(a) => a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// Kök adres doğrulaması: http/https, host var, kullanıcı bilgisi/sorgu/parça YOK. Düzeltilmiş adres (şema küçük harf,
/// sondaki `/` atılmış) ya da `BadValue` (Python'da `ValueError`; `urlsplit`in kendi denetimleri dahil).
///
/// py: steward_jobs.validate_url
pub fn validate_url(url: &str) -> Result<String, BadValue> {
    let u = pylib::urlsplit(pyc::strip(url))?;
    if !matches!(u.scheme.as_str(), "http" | "https") || !pylib::has_hostname(&u.netloc) {
        return Err(BadValue("url http:// ya da https:// ile başlamalı ve host içermeli".into()));
    }
    let (user, password) = pylib::userinfo(&u.netloc);
    let set = |x: Option<&str>| x.is_some_and(|s| !s.is_empty());
    if set(user) || set(password) || !u.query.is_empty() || !u.fragment.is_empty() {
        return Err(BadValue("url kullanıcı bilgisi/sorgu/parça içeremez (token DOSYASI kullanın)".into()));
    }
    // NP-6: token genel ağa şifresiz çıkmasın
    if u.scheme == "http" && !local_host(&pylib::hostname(&u.netloc)) {
        return Err(BadValue(REMOTE_HTTP_ERROR.into()));
    }
    // `urlunsplit((scheme, netloc, path.rstrip("/"), "", ""))`: netloc burada hep dolu
    let path = u.path.trim_end_matches('/');
    let slash = if path.is_empty() || path.starts_with('/') { "" } else { "/" };
    Ok(format!("{}://{}{slash}{path}", u.scheme, u.netloc))
}

/// Çok parçalı yüklemenin `filename`i: son `/`ten sonrası, denetim karakterleri/`"`/`\` -> `_`, en çok 255 karakter;
/// boşsa `file`.
///
/// py: steward_jobs._safe_filename
pub fn safe_filename(name: &str) -> String {
    let name = if name.is_empty() { "file" } else { name };
    let base = name.rsplit('/').next().unwrap_or(name);
    let clean: String =
        base.chars().map(|c| if c <= '\u{1f}' || c == '\u{7f}' || c == '"' || c == '\\' { '_' } else { c }).collect();
    match pyc::head(&clean, 255) {
        "" => "file".to_string(),
        cut => cut.to_string(),
    }
}

/// Yanıt gövdesi: boşsa, UTF-8 değilse ya da JSON değilse `{}`; değilse çözülen değer (her JSON türü).
///
/// py: steward_jobs._parse_json
pub fn parse_json(raw: &[u8]) -> Result<Value, BadValue> {
    let empty = || Value::Object(Map::new());
    if raw.is_empty() {
        return Ok(empty());
    }
    let Ok(text) = std::str::from_utf8(raw) else {
        return Ok(empty());
    };
    match decoded(pylib::json_loads(text))? {
        None => Ok(empty()),
        Some(d) if d.lossy => Err(BadValue(LOSSY.into())),
        Some(d) => Ok(d.value),
    }
}

/// Kimlik + proje + istek (tür, parametre, spec, dosya sha256'ları) özeti: `cops:<kimlik>:<proje>:` + sıralı-sıkı
/// JSON'un sha256'sının ilk 32 hanesi. Aynı istek aynı anahtar, farklı istek farklı anahtar.
///
/// py: steward_jobs.make_idempotency_key
pub fn make_idempotency_key(
    sid: &str,
    project: &str,
    kind: &str,
    params: &Value,
    spec_text: &str,
    file_shas: &[String],
) -> String {
    let mut files = file_shas.to_vec();
    files.sort();
    let canon = json!({
        "sid": sid, "project": project, "kind": kind, "params": params, "spec": spec_text, "files": files
    });
    let digest = pylib::sha256_hex(pyc::json_dumps_canonical(&canon).as_bytes());
    format!("cops:{sid}:{project}:{}", pyc::head(&digest, 32))
}

/// `STEWARD-JOB` gövdesinden (`<tür> ...`) doğrudan gönderilebilir istek `{kind, params, files, spec_text}`
/// (`.sql` dosyası biçiminde ek `sql_file`); çıkarılamıyorsa `None`. Tür `auto_kinds` içinde olmalı; params yalnız
/// gövdedeki İLK JSON nesnesi ya da `sql_readonly`de SELECT/WITH ile başlayan (çitli olabilen) metin; `/` ya da
/// `.uzantı` içeren jetonlar dosya, kalanı spec. JSON sonucu tutulamazsa ya da Python'da `RecursionError` ise `BadValue`.
///
/// py: steward_jobs.parse_auto_request
pub fn parse_auto_request(body: &str, auto_kinds: &[&str]) -> Result<Option<Doc>, BadValue> {
    let toks = pyc::split_ws_max(pyc::strip(body), 1);
    let kind = toks.first().map(|t| pyc::strip_chars(t, "`").to_lowercase()).unwrap_or_default();
    if !auto_kinds.contains(&kind.as_str()) {
        return Ok(None);
    }
    let mut rest = toks.get(1).copied().unwrap_or("").to_string();
    let mut params: Option<(Doc, bool)> = None;
    if let Some(i) = rest.find('{') {
        let tail = rest.get(i..).unwrap_or("");
        let Some(d) = decoded(pylib::json_raw_decode(tail))? else {
            return Ok(None);
        };
        let Value::Object(obj) = d.value else {
            return Ok(None);
        };
        let after = tail.get(d.end..).unwrap_or("");
        rest = pyc::strip(&format!("{} {after}", rest.get(..i).unwrap_or(""))).to_string();
        params = Some((obj, d.lossy));
    } else if kind == "sql_readonly" {
        let first = pyc::split_ws_max(&rest, 1);
        if let Some(head) = first.first() {
            let file = pyc::strip_chars(head, "`,;");
            if found(&SQL_FILE, file) && !starts_sql(&rest) {
                // sorgu projedeki .sql dosyasında: içeriği okuyup doğrulamak çağıranın işi
                let spec = pyc::head(first.get(1).copied().unwrap_or(""), 2000);
                return Ok(Some(doc(json!({
                    "kind": kind, "params": {}, "files": [], "spec_text": spec, "sql_file": file
                }))));
            }
        }
        let fenced = SQL_FENCE.as_ref().and_then(|re| re.captures(pyc::strip(&rest))).and_then(|c| c.get(1));
        let text = fenced.map_or(rest.as_str(), |m| m.as_str());
        let q = pyc::strip(pyc::strip(text).trim_end_matches(';'));
        if !starts_sql(q) {
            return Ok(None);
        }
        return Ok(Some(doc(json!({"kind": kind, "params": {"sql": q}, "files": [], "spec_text": ""}))));
    }
    let Some((params, lossy)) = params else {
        return Ok(None);
    };
    let (mut files, mut note) = (Vec::new(), Vec::new());
    for t in pyc::split_ws(&rest) {
        let t2 = pyc::strip_chars(t, "`,;");
        if t2.contains('/') || found(&FILE_TOKEN, t2) {
            files.push(t2);
        } else {
            note.push(t);
        }
    }
    if kind == "sql_readonly" && !params.contains_key("sql") {
        return Ok(None);
    }
    if lossy {
        return Err(BadValue(LOSSY.into()));
    }
    let spec = note.join(" ");
    Ok(Some(doc(json!({"kind": kind, "params": params, "files": files, "spec_text": pyc::head(&spec, 2000)}))))
}

/// `.sql` dosya içeriğinden tek SELECT/WITH sorgusu: baştaki boş ve `--` yorum satırları atılır, sondaki `;`ler
/// kırpılır. Boşsa, `limit` baytı aşıyorsa ya da SELECT/WITH ile başlamıyorsa `None`.
///
/// py: steward_jobs.sql_from_file_text
pub fn sql_from_file_text(text: &str, limit: i64) -> Option<String> {
    if text.is_empty() || i64::try_from(text.len()).unwrap_or(i64::MAX) > limit {
        return None;
    }
    let lines = pyc::splitlines(text);
    let skip = lines.iter().take_while(|ln| pyc::strip(ln).is_empty() || pyc::lstrip(ln).starts_with("--")).count();
    let joined = lines.get(skip..).unwrap_or(&[]).join("\n");
    let q = pyc::strip(pyc::strip(&joined).trim_end_matches(';'));
    starts_sql(q).then(|| q.to_string())
}

/// `GET /api/jobs/kinds` gövdesi -> `[{name, ...}]`: `{"kinds": ...}` ya da doğrudan; sözlük biçimi `{ad: kayıt}`,
/// liste biçimi kayıt (`kind` ya da `name` dolu) ya da dolu dizge. `name` her zaman `str()`; var olan `name` yerinde
/// ezilir.
///
/// py: steward_jobs.parse_kinds
pub fn parse_kinds(body: &Value) -> Vec<Doc> {
    let items = match body {
        Value::Object(o) => o.get("kinds").unwrap_or(body),
        other => other,
    };
    let named = |d: &Doc, name: String| {
        let mut d = d.clone();
        d.insert("name".into(), Value::String(name));
        d
    };
    match items {
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| match v {
                Value::Object(d) => named(d, k.clone()),
                _ => doc(json!({"name": k})),
            })
            .collect(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| match x {
                Value::Object(d) => first_truthy([d.get("kind"), d.get("name")]).map(|n| named(d, pyc::str_of(n))),
                Value::String(s) if !s.is_empty() => Some(doc(json!({"name": s}))),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Python `seq[:n]`in bitişi.
fn slice_end(len: usize, n: i64) -> usize {
    match usize::try_from(n) {
        Ok(n) => n.min(len),
        Err(_) => len.saturating_sub(usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX)),
    }
}

/// Geçersiz türe en yakın en çok `n` (Python dilimi: eksi `n` sondan keser) tür: önce alt dize eşleşenler (ad sırasıyla),
/// sonra kalanlar `difflib` benzerliğine göre azalan (eşitlikte ad sırası). Adlar `str()`, boş/yanlış değerler atılır,
/// tekrarlar birleşir.
///
/// py: steward_jobs.closest_kinds
pub fn closest_kinds(kind: &str, names: &[Value], n: i64) -> Vec<String> {
    let low = pyc::strip_chars(&kind.to_lowercase(), "`").to_string();
    let names: BTreeSet<String> = names.iter().filter(|x| pyc::truthy(x)).map(pyc::str_of).collect();
    let (sub, rest): (Vec<String>, Vec<String>) = names.into_iter().partition(|x| {
        let xl = x.to_lowercase();
        !low.is_empty() && (xl.contains(low.as_str()) || low.contains(xl.as_str()))
    });
    let a: Vec<char> = low.chars().collect();
    let mut scored: Vec<(f64, String)> = rest
        .into_iter()
        .map(|x| {
            let b: Vec<char> = x.to_lowercase().chars().collect();
            (pylib::seq_ratio(&a, &b), x)
        })
        .collect();
    scored.sort_by(|p, q| q.0.total_cmp(&p.0)); // `key=-ratio`, kararlı
    let mut out: Vec<String> = sub.into_iter().chain(scored.into_iter().map(|(_, x)| x)).collect();
    out.truncate(slice_end(out.len(), n));
    out
}

/// py: steward_jobs.file_rule_text
pub fn file_rule_text(max_files: i64) -> String {
    format!("dosyalar proje dizini İÇİNDE olmalı (dışı, symlink dahil, reddedilir), en çok {max_files} dosya")
}

/// `f"{s:<w}"`: kod noktası sayısıyla sağa boşluk.
fn pad(s: &str, w: usize) -> String {
    format!("{s}{}", " ".repeat(w.saturating_sub(pyc::len(s))))
}

/// Kısa tür tablosu (ad, yazar mı, kullanılabilir, parametre adları); `kind` verilirse yalnız o türün ayrıntısı
/// (parametreler + `limits`), tür yoksa en yakın üç öneriyle hata satırı. Python'da istisna olan değerler (`params`
/// dolu ve sözlük değil, tabloda dizge olmayan parametre adı, yinelenemez `requires`) `BadValue`; ikili listeyi sözlük
/// sayması taklit edilmez.
///
/// py: steward_jobs.format_kinds
pub fn format_kinds(service: &str, rows: &[Doc], kind: &str) -> Result<String, BadValue> {
    let rule = file_rule_text(i64::try_from(MAX_FILES).unwrap_or(i64::MAX));
    let available = |r: &Doc| r.get("available").is_none_or(pyc::truthy);
    if !kind.is_empty() {
        let Some(r) = rows.iter().find(|x| x.get("name").and_then(Value::as_str) == Some(kind)) else {
            let names: Vec<Value> = rows.iter().map(|x| x.get("name").cloned().unwrap_or(Value::Null)).collect();
            let sug = closest_kinds(kind, &names, 3);
            let tail = if sug.is_empty() { String::new() } else { format!(" (en yakın: {})", sug.join(", ")) };
            return Ok(format!("hata: {service}: tür yok: {kind}{tail}"));
        };
        let params = match first_truthy([r.get("params")]) {
            None => Doc::new(),
            Some(Value::Object(o)) => o.clone(),
            Some(v) => return Err(bad(v)),
        };
        let mut head = format!("{service}/{kind}: {}", if truthy_at(r, "writes") { "yazar" } else { "salt okur" });
        if truthy_at(r, "idempotent") {
            head.push_str(", tekrar çalıştırılabilir");
        }
        if !available(r) {
            head.push_str(&format!("  [KULLANILAMAZ: {}]", text_or(r.get("unavailable_reason"), "?")));
        }
        let mut lines = vec![head];
        if first_truthy([r.get("requires")]).is_some() {
            let req: Vec<String> = items_of(r.get("requires"))?.iter().map(pyc::str_of).collect();
            lines.push(format!("  gerektirir: {}", req.join(", ")));
        }
        for (k, v) in params.iter().filter(|(k, _)| k.as_str() != "limits") {
            lines.push(format!("  param {k}: {}", pyc::str_of(v)));
        }
        if let Some(Value::Object(limits)) = params.get("limits") {
            for (k, v) in limits {
                lines.push(format!("  limit {k}: {}", pyc::str_of(v)));
            }
        }
        lines.push(format!("  {rule}"));
        return Ok(lines.join("\n"));
    }
    let mut lines = vec![
        format!("{service}: {} iş türü ({rule})", rows.len()),
        format!("{} {} {} PARAMETRELER", pad("TÜR", 22), pad("YAZAR", 6), pad("HAZIR", 6)),
    ];
    for r in rows {
        let mut ps = Vec::new();
        for k in items_of(r.get("params"))?.iter().filter(|k| k.as_str() != Some("limits")) {
            ps.push(k.as_str().ok_or_else(|| bad(k))?.to_string()); // `", ".join(ps)`: dizge olmayan TypeError
        }
        let name = pyc::str_of(r.get("name").unwrap_or(&Value::Null));
        let writes = if truthy_at(r, "writes") { "evet" } else { "hayır" };
        let ready = if available(r) { "evet" } else { "hayır" };
        lines.push(format!("{} {} {} {}", pad(&name, 22), pad(writes, 6), pad(ready, 6), ps.join(", ")));
    }
    lines.push("ayrıntı: py/cops steward jobs kinds --kind TÜR".into());
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_compile() {
        assert!(SQL_FENCE.is_some() && SQL_START.is_some() && SQL_FILE.is_some() && FILE_TOKEN.is_some());
        assert!(starts_sql(" \u{1c}SeLeCt 1") && starts_sql("wİth a") && starts_sql("ſelect 1"));
        assert!(!starts_sql("selectx") && !starts_sql("select_1"));
        assert!(starts_sql("select\u{301}")); // birleşen işaret Python'da sözcük değil: sınır var
    }

    #[test]
    fn lossy_params_only_fail_when_returned() {
        let kinds = JOB_AUTO_KINDS;
        // Python: params NaN ile çözülür, `sql` yok -> None (NaN hiç dönmez)
        assert_eq!(parse_auto_request("sql_readonly {\"a\": NaN}", &kinds).ok(), Some(None));
        assert!(parse_auto_request("embed {\"a\": NaN}", &kinds).is_err());
        assert!(parse_auto_request("embed {\"a\": NaN, x}", &kinds).is_ok_and(|r| r.is_none())); // ValueError
        let deep = format!("embed {{\"a\": {}", "[".repeat(100_000));
        assert!(parse_auto_request(&deep, &kinds).is_err()); // RecursionError yakalanmaz
    }

    #[test]
    fn slice_end_like_python() {
        assert_eq!((slice_end(5, 3), slice_end(2, 3), slice_end(4, 0)), (3, 2, 0));
        assert_eq!((slice_end(5, -1), slice_end(2, -9)), (4, 0));
    }
}
