//! C7 dilim 7 (U4): API anahtarlı sağlayıcıların bakiye/limit okuması (Python `api_balance`). Ağ dışarıdan ([`Net`]); gerçek ağ [`CurlNet`]
//! (`curl -K -`: anahtar argv'ye, günlüğe ve hata metnine GİRMEZ). Sağlayıcıya özgü ağ uçları: OpenRouter `GET /api/v1/key`, Evren `GET <uç>/quota` (`X-API-Key`).
//! Groq ve Anthropic ağa çıkmaz (`no_endpoint` / yerel `ucli_cost` tahmini). Henüz hiçbir işe bağlı değil: canlı etkisi yok.
//! Python'un yakalanmayan istisnası (beklenmeyen JSON biçimi) `Err`: çağıran hiç satır üretmez (Python `_api_read` de boş bırakır).
use cops_state::json::{Json, Map};

pub const OPENROUTER_KEY_URL: &str = "https://openrouter.ai/api/v1/key";
pub const EVREN_ENDPOINT: &str = "https://evren-llmapi.ssyz.org.tr/v1";
pub const TIMEOUT_S: u64 = 8;
pub const EVREN_TIMEOUT_S: u64 = 15;
/// env değişkeni -> görünen ad (sıra çıktı sırasıdır).
pub const NAMES: [(&str, &str); 4] = [
    ("UCLI_API_KEY", "Evren"),
    ("ANTHROPIC_API_KEY", "Anthropic API"),
    ("OPENROUTER_API_KEY", "OpenRouter"),
    ("GROQ_API_KEY", "Groq"),
];

/// OpenRouter yanıtı: gövde (JSON), HTTP hata kodu ya da diğer hata (ağ/JSON).
pub enum Fetch {
    Ok(Json),
    Http(u16),
    Failed,
}

pub trait Net {
    fn openrouter(&self, key: &str) -> Fetch;
    /// Evren `/quota`; sözlük değil / hata = `None`.
    fn evren(&self, key: &str) -> Option<Json>;
}

type R<T> = Result<T, String>;

/// Python `float(x)`; çevrilemeyen `None`.
fn pyfloat(v: Option<&Json>) -> Option<f64> {
    match v? {
        Json::Bool(b) => Some(f64::from(u8::from(*b))),
        Json::Int(i) => Some(*i as f64),
        Json::Float(f) => Some(*f),
        Json::Str(s) => cops_state::pycompat::parse_float(s),
        _ => None,
    }
}

fn fixed(x: f64, prec: usize) -> String {
    if x.is_nan() {
        "nan".into()
    } else {
        format!("{x:.prec$}")
    }
}

fn usd(v: Option<&Json>) -> String {
    pyfloat(v).map_or_else(|| "?".into(), |f| format!("${}", fixed(f, 2)))
}

/// Python `str(x)` (sade değerler); sözlük/liste `Err`.
fn pystr(v: &Json) -> R<String> {
    Ok(match v {
        Json::Null => "None".into(),
        Json::Bool(b) => if *b { "True" } else { "False" }.into(),
        Json::Int(i) => i.to_string(),
        Json::BigInt(s) => s.clone(),
        Json::Float(f) => cops_state::json::py_float_repr(*f),
        Json::Str(s) => s.clone(),
        _ => return Err("beklenmeyen değer tipi".into()),
    })
}

fn truthy(v: Option<&Json>) -> bool {
    v.is_some_and(Json::truthy)
}

fn entry(
    label: &str,
    label_en: &str,
    percent: &str,
    detail: &str,
    detail_en: Option<&str>,
) -> Json {
    let mut m = Map::new();
    let s = |x: &str| Json::Str(x.to_string());
    m.insert("label".into(), s(label));
    m.insert("percent".into(), s(percent));
    m.insert("detail".into(), s(detail));
    m.insert("label_en".into(), s(label_en));
    m.insert("detail_en".into(), s(detail_en.unwrap_or(detail)));
    Json::Object(m)
}

fn row(pairs: Vec<(&str, Json)>) -> Json {
    Json::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn fail_row(reason: &str) -> Json {
    row(vec![
        ("supported", Json::Bool(true)),
        ("available", Json::Bool(false)),
        ("reason", Json::Str(reason.into())),
    ])
}

fn ok_row(via: &str, entries: Vec<Json>) -> Json {
    row(vec![
        ("supported", Json::Bool(true)),
        ("available", Json::Bool(true)),
        ("checked_via", Json::Str(via.into())),
        ("entries", Json::Array(entries)),
    ])
}

pub fn openrouter(key: &str, net: &dyn Net) -> R<Json> {
    let body = match net.openrouter(key) {
        Fetch::Ok(b) => b,
        Fetch::Http(c) => {
            return Ok(fail_row(if c == 401 || c == 403 {
                "auth_failed"
            } else {
                "request_failed"
            }))
        }
        Fetch::Failed => return Ok(fail_row("request_failed")),
    };
    // `(json.loads(..) or {}).get("data") or {}`: doğru değerli sözlük olmayan = Python AttributeError.
    let top: Map = match &body {
        Json::Object(m) => m.clone(),
        x if !x.truthy() => Map::new(),
        _ => return Err("OpenRouter yanıtı sözlük değil".into()),
    };
    let data: Map = match top.get("data") {
        Some(Json::Object(m)) => m.clone(),
        Some(x) if !x.truthy() => Map::new(),
        None => Map::new(),
        _ => return Err("OpenRouter data sözlük değil".into()),
    };
    let (usage, limit, left) = (
        data.get("usage"),
        data.get("limit"),
        data.get("limit_remaining"),
    );
    let spent = usd(usage);
    let mut entries = vec![entry(
        "Kullanım",
        "Usage",
        "",
        &format!("{spent} harcandı"),
        Some(&format!("{spent} spent")),
    )];
    match limit {
        Some(l) if !matches!(l, Json::Null) => {
            let pct = match (
                pyfloat(Some(l)),
                pyfloat(Some(
                    &usage
                        .filter(|u| u.truthy())
                        .cloned()
                        .unwrap_or(Json::Int(0)),
                )),
            ) {
                (Some(lf), Some(uf)) if lf > 0.0 => fixed(100.0 * uf / lf, 0),
                _ => String::new(),
            };
            let (l_usd, left_usd) = (usd(Some(l)), usd(left));
            entries.push(entry(
                "Anahtar limiti",
                "Key limit",
                &pct,
                &format!("{left_usd} kaldı / {l_usd}"),
                Some(&format!("{left_usd} left / {l_usd}")),
            ));
        }
        _ => entries.push(entry(
            "Anahtar limiti",
            "Key limit",
            "",
            "limit yok",
            Some("no limit"),
        )),
    }
    Ok(ok_row("api", entries))
}

fn pct_left(left: Option<f64>, total: Option<&Json>) -> String {
    match (left, pyfloat(total)) {
        (Some(l), Some(t)) if t > 0.0 => fixed(100.0 * l / t, 0),
        _ => String::new(),
    }
}

fn tok(v: Option<&Json>) -> String {
    let Some(n) = pyfloat(v) else {
        return "?".into();
    };
    if n >= 1e6 {
        format!("{}M", fixed(n / 1e6, 2))
    } else if n >= 1e3 {
        format!("{}K", fixed(n / 1e3, 0))
    } else {
        fixed(n, 0)
    }
}

/// Python `x or "?"`.
fn or_q(v: Option<&Json>) -> R<String> {
    match v {
        Some(x) if x.truthy() => pystr(x),
        _ => Ok("?".into()),
    }
}

pub fn evren(d: Option<&Json>) -> R<Json> {
    let Some(Json::Object(d)) = d else {
        return Ok(fail_row("request_failed"));
    };
    let mut entries = Vec::new();
    let (dl, dr) = (d.get("daily_limit_tokens"), d.get("daily_remaining_tokens"));
    if matches!(dl, Some(x) if !matches!(x, Json::Null))
        && matches!(dr, Some(x) if !matches!(x, Json::Null))
    {
        let base = format!("{} / {}", tok(dr), tok(dl));
        let reset = or_q(d.get("daily_reset_at"))?;
        entries.push(entry(
            "Günlük kalan (token)",
            "Daily remaining (tokens)",
            &pct_left(pyfloat(dr), dl),
            &format!("{base}; sıfırlanma {reset}"),
            Some(&format!("{base}; resets {reset}")),
        ));
    }
    let (cap, used) = (d.get("cap"), d.get("used_tokens"));
    if matches!(cap, Some(x) if !matches!(x, Json::Null))
        && matches!(used, Some(x) if !matches!(x, Json::Null))
    {
        let left = match (pyfloat(cap), pyfloat(used)) {
            (Some(c), Some(u)) => Some(c - u),
            _ => None,
        };
        let minutes = match d.get("window_minutes") {
            Some(x) if x.truthy() => pystr(x)?,
            _ => "5".into(),
        };
        let base = format!(
            "{} / {}",
            left.map_or_else(|| "?".into(), |l| tok(Some(&Json::Float(l)))),
            tok(cap)
        );
        let reset = or_q(d.get("reset_at"))?;
        entries.push(entry(
            &format!("{minutes} dk pencere kalan (token)"),
            &format!("{minutes} min window remaining (tokens)"),
            &left.map_or_else(String::new, |l| pct_left(Some(l), cap)),
            &format!("{base}; sıfırlanma {reset}"),
            Some(&format!("{base}; resets {reset}")),
        ));
    }
    if matches!(d.get("concurrency_limit"), Some(x) if !matches!(x, Json::Null)) {
        let cur = match d.get("concurrent_requests") {
            Some(x) if x.truthy() => pystr(x)?,
            _ => "0".into(),
        };
        let lim = pystr(d.get("concurrency_limit").unwrap_or(&Json::Null))?;
        entries.push(entry(
            "Eşzamanlı istek",
            "Concurrent requests",
            "",
            &format!("{cur} / {lim}"),
            None,
        ));
    }
    if entries.is_empty() {
        return Ok(fail_row("parse_failed"));
    }
    Ok(ok_row("api", entries))
}

/// Python `int(x)` (sayı); çevrilemeyen `Err`.
fn pyint(v: &Json) -> R<i64> {
    match v {
        Json::Int(i) => Ok(*i),
        Json::Bool(b) => Ok(i64::from(*b)),
        Json::Float(f) if f.is_finite() => Ok(f.trunc() as i64),
        _ => Err("int'e çevrilemedi".into()),
    }
}

pub fn local_cost(cost: Option<&Json>, note: &str, note_en: &str) -> R<Json> {
    let c = match cost {
        Some(Json::Object(m)) if !m.is_empty() => m,
        Some(Json::Object(_)) | None | Some(Json::Null) => return Ok(fail_row("no_endpoint")),
        Some(x) if !x.truthy() => return Ok(fail_row("no_endpoint")),
        Some(_) => return Err("cost_state sözlük değil".into()),
    };
    let today = usd(c.get("today_usd"));
    let cap = if truthy(c.get("cap_usd")) {
        usd(c.get("cap_usd"))
    } else {
        String::new()
    };
    let pct = match c.get("pct") {
        None | Some(Json::Null) => String::new(),
        Some(p) => pyint(p)?.to_string(),
    };
    let tr = format!(
        "{today}{}",
        if cap.is_empty() {
            String::new()
        } else {
            format!(" / tavan {cap}")
        }
    );
    let en = format!(
        "{today}{}",
        if cap.is_empty() {
            String::new()
        } else {
            format!(" / cap {cap}")
        }
    );
    let mut entries = vec![entry(
        "ucli (Claude hizmeti) bugün, yerel sayaç",
        "ucli (Claude service) today, local counter",
        &pct,
        &tr,
        Some(&en),
    )];
    if matches!(c.get("credit_left_usd"), Some(x) if !matches!(x, Json::Null)) {
        let left = usd(c.get("credit_left_usd"));
        let (mut extra, mut extra_en) = (String::new(), String::new());
        if let Some(days) = c.get("days_left").filter(|x| !matches!(x, Json::Null)) {
            let days = pystr(days)?;
            let until = pystr(c.get("credit_until").unwrap_or(&Json::Null))?;
            extra = format!(" · {days} gün kaldı ({until})");
            extra_en = format!(" · {days} days left ({until})");
            if matches!(c.get("daily_budget_usd"), Some(x) if !matches!(x, Json::Null)) {
                let b = usd(c.get("daily_budget_usd"));
                extra.push_str(&format!(" · günlük bütçe {b}"));
                extra_en.push_str(&format!(" · daily budget {b}"));
            }
        }
        entries.push(entry(
            "Kredi (tahmini kalan)",
            "Credit (estimated remaining)",
            "",
            &format!("{left}{extra}"),
            Some(&format!("{left}{extra_en}")),
        ));
    }
    entries.push(entry("Not", "Note", "", note, Some(note_en)));
    Ok(ok_row("local", entries))
}

const ANTHROPIC_NOTE: &str = "Anthropic bakiye uç noktası yok (yönetici anahtarı gerekir); yerel tahmin: yalnız Claude hizmetiyle açılan ucli oturumları";
const ANTHROPIC_NOTE_EN: &str = "Anthropic has no balance endpoint (needs an admin key); local estimate: only ucli sessions started with the Claude service";

/// Python `collect(byok, cost_state)`: anahtarı olan her sağlayıcı için `api:<Ad>` satırı.
pub fn collect(byok: &Map, cost_state: Option<&Json>, net: &dyn Net) -> R<Map> {
    let mut out = Map::new();
    for (env, label) in NAMES {
        let key = match byok.get(env) {
            Some(Json::Str(s)) => s.trim().to_string(),
            Some(x) if !x.truthy() => String::new(),
            None => String::new(),
            // Python `str(x).strip()`: sayı/bool da anahtar sayılır (sözlük/liste `Err`, bilinen fark).
            Some(x) => pystr(x)
                .map_err(|e| format!("{env}: {e}"))?
                .trim()
                .to_string(),
        };
        if key.is_empty() {
            continue;
        }
        let res = match env {
            "OPENROUTER_API_KEY" => openrouter(&key, net)?,
            "GROQ_API_KEY" => fail_row("no_endpoint"),
            "ANTHROPIC_API_KEY" => local_cost(cost_state, ANTHROPIC_NOTE, ANTHROPIC_NOTE_EN)?,
            _ => evren(net.evren(&key).as_ref())?,
        };
        out.insert(format!("api:{label}"), res);
    }
    Ok(out)
}

/// Gerçek ağ: `curl -K -` (anahtar yalnız stdin yapılandırmasında).
pub struct CurlNet;

impl CurlNet {
    fn get(url: &str, headers: &[(&str, &str)], max_time: u64) -> Option<(u16, String)> {
        use std::io::{Read, Write};
        use std::process::{Command, Stdio};
        let mut cfg = format!(
            "url = \"{}\"\nmax-time = {max_time}\nsilent\nwrite-out = \"\\n%{{http_code}}\"\n",
            crate::notify::esc(url)
        );
        for (k, v) in headers {
            cfg.push_str(&format!(
                "header = \"{}: {}\"\n",
                crate::notify::esc(k),
                crate::notify::esc(v)
            ));
        }
        let mut ch = Command::new("curl")
            .args(["-K", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        ch.stdin.take()?.write_all(cfg.as_bytes()).ok()?;
        let mut out = String::new();
        ch.stdout.take()?.read_to_string(&mut out).ok()?;
        let _ = ch.wait();
        let (body, code) = out.rsplit_once('\n')?;
        Some((code.trim().parse().ok()?, body.to_string()))
    }
}

impl Net for CurlNet {
    fn openrouter(&self, key: &str) -> Fetch {
        let h = [
            ("Authorization", &*format!("Bearer {key}")),
            ("Accept", "application/json"),
        ];
        match Self::get(OPENROUTER_KEY_URL, &h, TIMEOUT_S) {
            Some((200..=299, b)) => Json::parse(&b).map_or(Fetch::Failed, Fetch::Ok),
            Some((c, _)) if c != 0 => Fetch::Http(c),
            _ => Fetch::Failed,
        }
    }
    fn evren(&self, key: &str) -> Option<Json> {
        let url = format!("{}/quota", EVREN_ENDPOINT.trim_end_matches('/'));
        match Self::get(&url, &[("X-API-Key", key)], EVREN_TIMEOUT_S)? {
            (200..=299, b) => match Json::parse(&b).ok()? {
                j @ Json::Object(_) => Some(j),
                _ => None,
            },
            _ => None,
        }
    }
}
