//! `cops steward status` (argümansız; CLI-2 dilim E2b; Python `commands/steward.py::cmd_status` + `ucli_freshness.py`).
//! YALNIZ salt okur: hiçbir dosya/DB yazmaz, ağa çıkmaz. Tek alt süreç: bayat-ikili uyarısı için salt okunur `git`
//! (`rev-parse --short HEAD`, `rev-list --count`; Python gibi 10 sn sınırı, aşılırsa "bilgi yok").
//!
//! Python'a devir (argv aynen; `Err`): geçersiz/ayarda olmayan `-s/--steward` kimliği (Python hata metnini verir), status'a ek argüman (`parse`), `COPS_STEWARD`/`CLAUDEOPS_DB_URL`
//! dolu, bozuk/okunamayan/`i64` dışı sayılı belge (settings, projects, questions, ideas, state, jobs, cards, services),
//! Python'un farklı biçimleyebileceği alan türü (dize olmayan `brain_*`/`mode`, sayı olmayan `last_tick`, `ho_pending`
//! dizi/nesne dışı, `kind`/`ts` türü...), tanınmayan günlük satırı (Rust'ın ayrıştıramadığı ve `outcome` geçen), 64 MiB
//! üstü günlük, panel yanıtı/hatası Python'dan farklı sonuçlanabilecek durumlar (`Panel::Delegate`: `http_proxy`, yönlendirme, BOM/NaN'lı JSON, `age`/`api`/`reason` türü, token dosyası, g/ç hatası), `UCLI_BIN`/`UZAKGOZ_BIN` yokken Python
//! kaynağının konumu çözülemiyor, `HOME` yok/boş (`~` açılımı), UTF-8 olmayan `bin/*.info` ya da git çıktısı, NUL içeren
//! derlenen sürüm.

use crate::steward_cmd::ago;
use crate::steward_cmd_b as b;
use crate::steward_cmd_e as e;
use cops_ep_steward::store;
use cops_state::json::py_float_repr;
use cops_state::settings::Settings;
use cops_state::{pycompat, Json, StateDocs};
use cops_steward_core::types::{Idea, Project, Question};
use cops_steward_core::{jobs, questions, recovery, report};
use serde_json::{Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;
const TAIL_LINES: usize = 3000;
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

const PHASE_ICON: [(&str, &str); 5] = [
    ("idea", "💡"),
    ("planning", "📐"),
    ("planned", "🛠"),
    ("paused", "⏸"),
    ("done", "✅"),
];

type Doc = Map<String, Value>;

// ── freshness (ucli_freshness.py) ─────────────────────────────────────────────

/// `git -C src args...`: çıkış 0 ise kırpılmış stdout, başka çıkış/başlatma hatası/zaman aşımı `Ok(None)` (Python `None`);
/// stdout UTF-8 değilse `Err` (Python `UnicodeDecodeError` ile çökerdi).
fn git(src: &str, args: &[&str]) -> Result<Option<String>, &'static str> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(src)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else {
        return Ok(None);
    };
    let (Some(mut so), Some(mut se)) = (child.stdout.take(), child.stderr.take()) else {
        #[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı çocuk
        let _ = child.kill();
        let _ = child.wait();
        return Ok(None);
    };
    let t1 = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let t2 = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let deadline = Instant::now() + GIT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                #[allow(clippy::disallowed_methods)] // yalnız bu işlevin kendi başlattığı çocuk
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let out = t1.join().map_err(|_| "git çıktısı okunamadı")?;
    let _ = t2.join();
    let Some(status) = status else {
        return Ok(None);
    };
    let out = String::from_utf8(out).map_err(|_| "git stdout UTF-8 değil")?;
    Ok(status.success().then(|| pycompat::strip(&out).to_string()))
}

/// `read_info`: `bin_path + ".info"` `k=v` satırları (yok/okunamaz = boş; UTF-8 değil = devir).
fn read_info(bin_path: &str) -> Result<Vec<(String, String)>, &'static str> {
    let path = format!("{bin_path}.info");
    let raw = match std::fs::read(&path) {
        Ok(b) => b,
        Err(_) => return Ok(vec![]),
    };
    let text = String::from_utf8(raw).map_err(|_| ".info UTF-8 değil")?;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<(String, String)> = Vec::new();
    for ln in text.split('\n') {
        let ln = pycompat::strip(ln);
        let Some((k, v)) = ln.split_once('=') else {
            continue;
        };
        if k.is_empty() {
            continue;
        }
        let (k, v) = (
            pycompat::strip(k).to_string(),
            pycompat::strip(v).to_string(),
        );
        match out.iter_mut().find(|(ek, _)| *ek == k) {
            Some(slot) => slot.1 = v,
            None => out.push((k, v)),
        }
    }
    Ok(out)
}

/// `freshness(...)`: bayatsa uyarı iletisi.
fn freshness(
    bin_path: &str,
    src_dir: &str,
    label: &str,
    installer: &str,
) -> Result<Option<String>, &'static str> {
    let info = read_info(bin_path)?;
    let mut built = info
        .iter()
        .find(|(k, _)| k == "source_git")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    if built == "-" {
        built.clear();
    }
    if built.is_empty() || src_dir.is_empty() || !Path::new(src_dir).is_dir() {
        return Ok(None);
    }
    if built.contains('\0') || src_dir.contains('\0') {
        return Err("NUL içeren sürüm/yol");
    }
    let head = git(src_dir, &["rev-parse", "--short", "HEAD"])?.unwrap_or_default();
    if head.is_empty() || head == built {
        return Ok(None);
    }
    let n = git(src_dir, &["rev-list", "--count", &format!("{built}..HEAD")])?;
    let behind: i64 = match n.as_deref() {
        None | Some("") => 0,
        Some(s) => pycompat::parse_int(s).map_or(0, |v| v.saturating_i64()),
    };
    Ok((behind > 0).then(|| {
        format!("bin/{label} {behind} commit geride (derlenen {built}, HEAD {head}): {installer}")
    }))
}

/// Python kaynağının `bin/` dizini (`py/claudeops/../../bin`): yalnız env geçersiz kılması yoksa gerekir.
fn repo_bin(bundled_persona: &dyn Fn() -> Option<PathBuf>) -> Result<PathBuf, &'static str> {
    // `<repo>/py/claudeops/data/steward.md` -> `<repo>`
    let p = bundled_persona().ok_or("Python kaynağı konumu çözülemedi")?;
    let repo = p
        .ancestors()
        .nth(4)
        .ok_or("Python kaynağı konumu çözülemedi")?;
    Ok(repo.join("bin"))
}

fn env_nonempty(k: &str) -> Option<String> {
    std::env::var_os(k)
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string_lossy().into_owned())
}

fn freshness_lines(
    bundled_persona: &dyn Fn() -> Option<PathBuf>,
) -> Result<Vec<String>, &'static str> {
    // dize olmayan (UTF-8 dışı) ortam değeri: Python `surrogateescape` ile yol kurar; Rust farklı olabilir
    for k in ["UCLI_BIN", "UNIFIED_CLI_DIR", "UZAKGOZ_BIN", "UZAKGOZ_DIR"] {
        if std::env::var_os(k).is_some_and(|v| v.to_str().is_none()) {
            return Err("UTF-8 olmayan ortam değeri");
        }
    }
    let home_dir = |sub: &str| -> Result<String, &'static str> {
        match std::env::var("HOME") {
            Ok(h) if !h.is_empty() => Ok(format!("{}/{sub}", h.trim_end_matches('/'))),
            _ => Err("HOME yok/boş"),
        }
    };
    let bin_dir = |name: &str| -> Result<String, &'static str> {
        Ok(repo_bin(bundled_persona)?
            .join(name)
            .to_string_lossy()
            .into_owned())
    };
    let ucli_bin = match env_nonempty("UCLI_BIN") {
        Some(v) => v,
        None => bin_dir("ucli")?,
    };
    let ucli_src = match env_nonempty("UNIFIED_CLI_DIR") {
        Some(v) => v,
        None => home_dir("work/projects/tmp/unified-cli")?,
    };
    let uz_bin = match env_nonempty("UZAKGOZ_BIN") {
        Some(v) => v,
        None => bin_dir("uzakgoz")?,
    };
    let uz_src = match env_nonempty("UZAKGOZ_DIR") {
        Some(v) => v,
        None => home_dir("work/projects/tmp/uzakgoz")?,
    };
    let mut out = Vec::new();
    if let Some(m) = freshness(
        &ucli_bin,
        &ucli_src,
        "ucli",
        "scripts/install-ucli.sh release --build",
    )? {
        out.push(format!("uyarı: {m}"));
    }
    if let Some(m) = freshness(
        &uz_bin,
        &uz_src,
        "uzakgoz",
        "scripts/install-uzakgoz.sh --build",
    )? {
        out.push(format!("uyarı: {m}"));
    }
    Ok(out)
}

// ── uzak host sağlığı (panel GET /api/steward/state) ──────────────────────────

/// Panel yanıtı. Python `_api`: HER hata (`ApiError`) "bilinmiyor"a düşer; Python'un farklı davranacağı ya da çökeceği
/// durumlarda `Delegate`.
pub enum Panel {
    Reply(Json),
    Unknown,
    Delegate(&'static str),
}

/// `GET path_query` 127.0.0.1:`port`'a (Python `mcp_queue._api`: `Authorization: Bearer <web.token>`, 15 sn). Token YALNIZ
/// dosyadan, istek anında okunur; argv/ortam/hata metnine girmez. Dinleyici `upstream_guard` ile doğrulanır (doğrulanamazsa
/// hiçbir bayt gitmez ve Python'a devredilir).
pub fn panel_fetch(port: u16, token_file: &Path, path_query: &str) -> Panel {
    // urllib `http_proxy` ortamını izler; Rust izlemez
    if ["http_proxy", "HTTP_PROXY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
    {
        return Panel::Delegate("http_proxy ortamı");
    }
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut client = cops_loopback::Client::new(addr, token_file);
    client.timeout = Duration::from_secs(15);
    match client.request("GET", path_query, None) {
        Ok(r) => match r.status {
            200..=299 => parse_reply(&r.body),
            300..=399 => Panel::Delegate("yönlendirme (urllib izler)"),
            400..=599 => Panel::Unknown, // HTTPError -> ApiError
            _ => Panel::Delegate("beklenmeyen HTTP durumu"),
        },
        Err(cops_loopback::Error::Token) => match std::fs::read(token_file) {
            Err(_) => Panel::Unknown,
            Ok(b) => match String::from_utf8(b) {
                Ok(t) if pycompat::strip(&t).is_empty() => Panel::Unknown,
                _ => Panel::Delegate("token dosyası Python'un göndereceğinden farklı"),
            },
        },
        Err(cops_loopback::Error::Io(m))
            if m.starts_with("bağlanılamadı") || m == "zaman aşımı" =>
        {
            Panel::Unknown
        }
        Err(_) => Panel::Delegate("panel bağlantısı/yanıtı Python'dan farklı sonuçlanabilir"),
    }
}

fn parse_reply(body: &[u8]) -> Panel {
    // UnicodeDecodeError -> ApiError
    let Ok(text) = std::str::from_utf8(body) else {
        return Panel::Unknown;
    };
    if text.starts_with('\u{feff}') {
        return Panel::Delegate("BOM");
    }
    match Json::parse(text) {
        Ok(j) => Panel::Reply(j),
        // Python NaN/Infinity/eşsiz vekili kabul eder: o durumda karar Python'un
        Err(_) if text.contains("NaN") || text.contains("Infinity") || text.contains("\\ud") => {
            Panel::Delegate("Rust'ın reddettiği JSON'u Python kabul edebilir")
        }
        Err(_) => Panel::Unknown, // JSONDecodeError -> ApiError
    }
}

fn real_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// `str(x)` (skaler): kap türleri devir.
fn scalar_str(v: &Json) -> Option<String> {
    fstr(Some(v))
}

/// `_ago(time.time() - float(x))`: yalnız makul `Int`/`Float` (dize/bool/liste: devir).
fn ago_of(v: &Json) -> Result<String, &'static str> {
    #[allow(clippy::cast_precision_loss)]
    let f = match v {
        Json::Int(i) => *i as f64,
        Json::Float(f) if f.is_finite() => *f,
        _ => return Err("age/last_try türü"),
    };
    if f.abs() > 1e12 {
        return Err("age/last_try büyük");
    }
    let ts = real_now() - f;
    Ok(ago(ts, real_now()))
}

/// Python `_remote_health_line` (`hosts` sıralı, tekil).
fn remote_health_line(
    sid: &str,
    hosts: &[String],
    fetch: &dyn Fn(&str) -> Panel,
) -> Result<String, &'static str> {
    let pq = if sid == "default" {
        "/api/steward/state".to_string()
    } else {
        format!("/api/steward/state?steward={sid}")
    };
    let unknown = || format!("bilinmiyor (panel yanıt vermedi)  {}", hosts.join(", "));
    let reply = match fetch(&pq) {
        Panel::Reply(j) => j,
        Panel::Unknown => return Ok(unknown()),
        Panel::Delegate(why) => return Err(why),
    };
    let health = match &reply {
        Json::Object(m) if m.get("ok").is_some_and(Json::truthy) => match m.get("remote_hosts") {
            Some(Json::Object(h)) => h,
            _ => return Ok(unknown()),
        },
        _ => return Ok(unknown()),
    };
    let mut parts = Vec::new();
    for h in hosts {
        let Some(Json::Object(e)) = health.get(h) else {
            parts.push(format!("{h}=bilinmiyor"));
            continue;
        };
        let api = match e.get("api") {
            None | Some(Json::Null) => "?".to_string(),
            Some(v) => scalar_str(v).ok_or("api türü")?,
        };
        let age = match e.get("age") {
            None | Some(Json::Null) => String::new(),
            Some(v) => format!(", {} önce", ago_of(v)?),
        };
        let mut why = String::new();
        if let Some(r) = e.get("reason").filter(|r| r.truthy()) {
            let lt = match e.get("last_try") {
                None | Some(Json::Null) => String::new(),
                Some(v) => format!(", son deneme {} önce", ago_of(v)?),
            };
            why = format!(" [{}{lt}]", scalar_str(r).ok_or("reason türü")?);
        }
        let label = match e.get("state") {
            Some(Json::Str(s)) => match s.as_str() {
                "ok" => "taze",
                "down" => "kapalı",
                "backoff" => "geri çekilmede",
                _ => "bilinmiyor",
            },
            _ => "bilinmiyor",
        };
        parts.push(format!("{h}={label} (api:{api}{age}){why}"));
    }
    Ok(parts.join("  "))
}

// ── belge okuyucuları ─────────────────────────────────────────────────────────

/// `f"{x}"` (skaler): `None`/Null `None`, bool `True`/`False`, sayı, dize; kap türleri devir.
fn fstr(v: Option<&Json>) -> Option<String> {
    Some(match v {
        None | Some(Json::Null) => "None".into(),
        Some(Json::Bool(true)) => "True".into(),
        Some(Json::Bool(false)) => "False".into(),
        Some(Json::Int(i)) => i.to_string(),
        Some(Json::Float(f)) if f.is_finite() => py_float_repr(*f),
        Some(Json::Str(s)) => s.clone(),
        Some(_) => return None,
    })
}

/// `float(x or 0)` zaman damgası: yalnız yanlış-benzeri ya da makul büyüklükte sayı.
fn stamp_or_zero(v: Option<&Json>) -> Option<f64> {
    let f = match v {
        None => return Some(0.0),
        Some(j) if !j.truthy() => return Some(0.0),
        #[allow(clippy::cast_precision_loss)]
        Some(Json::Int(i)) => *i as f64,
        Some(Json::Float(f)) if f.is_finite() => *f,
        Some(_) => return None,
    };
    (f.abs() <= 1e12).then_some(f)
}

/// Durum belgesi (`{}` yoksa/nesne değilse): hem `Json` hem `serde_json` biçimi.
fn state_doc(docs: &StateDocs, sid: &str) -> Option<(Json, Doc)> {
    let path = store::root(docs, sid).join("state.json");
    match b::doc(docs, &path)? {
        Some(j @ Json::Object(_)) => match e::to_value(&j)? {
            Value::Object(m) => Some((j, m)),
            _ => None,
        },
        _ => Some((Json::Object(cops_state::Map::new()), Doc::new())),
    }
}

/// `sj.load_jobs`: kök dizi değilse boş; nesne olmayan öğe atlanır.
fn load_jobs(docs: &StateDocs, sid: &str) -> Option<Vec<Doc>> {
    let path = store::root(docs, sid).join("jobs.json");
    let Some(Json::Array(rows)) = b::doc(docs, &path)? else {
        return Some(vec![]);
    };
    let mut out = Vec::new();
    for r in &rows {
        if matches!(r, Json::Object(_)) {
            let Value::Object(m) = e::to_value(r)? else {
                return None;
            };
            out.push(m);
        }
    }
    Some(out)
}

/// `Python universal newlines` satırları (`readlines()`).
fn lines(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < data.len() {
        if data[i] == b'\n' || data[i] == b'\r' {
            out.push(&data[start..i]);
            i += 1 + usize::from(data[i] == b'\r' && data.get(i + 1) == Some(&b'\n'));
            start = i;
        } else {
            i += 1;
        }
    }
    if start < data.len() {
        out.push(&data[start..]);
    }
    out
}

/// Son 24 saatin `outcome` kayıtları: tür -> [etkili, etkisiz] (türe göre sıralı).
fn outcomes(
    docs: &StateDocs,
    sid: &str,
    now: f64,
) -> Result<Vec<(String, [u32; 2])>, &'static str> {
    let path = store::root(docs, sid).join("log.jsonl");
    let data = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() > MAX_LOG_BYTES => return Err("günlük çok büyük"),
        Ok(m) if m.is_file() => std::fs::read(&path).unwrap_or_default(),
        _ => Vec::new(),
    };
    let cutoff = cops_steward_core::pyc::localtime(now - 86400.0)
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();
    let all = lines(&data);
    let mut oc: Vec<(String, [u32; 2])> = Vec::new();
    for line in &all[all.len().saturating_sub(TAIL_LINES)..] {
        // geçersiz UTF-8 satır Python'da da atlanır
        let Ok(text) = std::str::from_utf8(line) else {
            continue;
        };
        let Ok(j) = Json::parse(text) else {
            // Rust'ın reddettiği satırı Python kabul edebilir (NaN, eşsiz vekil...): `outcome` olabilirse karar Python'un
            if text.contains("outcome") {
                return Err("ayrıştırılamayan günlük satırı");
            }
            continue;
        };
        let Json::Object(m) = &j else { continue };
        if !matches!(m.get("event"), Some(Json::Str(ev)) if ev == "outcome") {
            continue;
        }
        let ts = match m.get("ts") {
            None => String::new(),
            Some(v) if !v.truthy() => String::new(),
            Some(Json::Str(s)) => s.clone(),
            Some(_) => return Err("dize olmayan ts"),
        };
        if ts.as_str() < cutoff.as_str() {
            continue;
        }
        let kind = match m.get("kind") {
            None | Some(Json::Null) => "None".to_string(),
            Some(Json::Str(s)) => s.clone(),
            Some(_) => return Err("dize olmayan kind"),
        };
        let idx = usize::from(!matches!(m.get("result"), Some(Json::Str(r)) if r == "changed"));
        match oc.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, c)) => c[idx] += 1,
            None => {
                let mut c = [0, 0];
                c[idx] = 1;
                oc.push((kind, c));
            }
        }
    }
    oc.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(oc)
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `Err` = Python'a devret. Dönüş: stdout metni (çıkış kodu hep 0).
pub fn status(
    docs: &StateDocs,
    settings: &Settings,
    sid: &str,
    bundled_persona: &dyn Fn() -> Option<PathBuf>,
    now: f64,
    panel: &dyn Fn(&str) -> Panel,
) -> Result<String, &'static str> {
    for k in [
        "mode",
        "brain_name",
        "brain_cli",
        "brain_model",
        "brain_effort",
    ] {
        if !e::plain_string(settings, sid, k) {
            return Err("dize olmayan steward ayarı");
        }
    }
    let cfg = settings
        .steward_config(sid)
        .map_err(|_| "değnekçi yapılandırması")?;
    let int_field = |k: &str| -> Result<i64, &'static str> {
        match cfg.get(k) {
            Some(Json::Int(i)) => Ok(*i),
            _ => Err("tam sayı olmayan steward ayarı"),
        }
    };

    // projeler
    let mut projects: Vec<(String, Project)> = Vec::new();
    let mut remote: Vec<(String, String)> = Vec::new();
    for (name, m) in b::load_projects_of(docs, sid).ok_or("projects.json okunamadı/bozuk")? {
        let host = b::host_of(m.get("host")).ok_or("dize olmayan host")?;
        if !host.is_empty() {
            remote.push((name.clone(), host));
        }
        let phase = match m.get("phase") {
            Some(Json::Str(s)) if b::PHASES.contains(&s.as_str()) => s.clone(),
            _ => "planned".to_string(),
        };
        let only_task = b::only_task(m.get("only_task"));
        projects.push((
            name.clone(),
            Project {
                name,
                phase,
                only_task,
                ..Project::default()
            },
        ));
    }
    let cards = b::load_cards(docs).ok_or("kart belgesi")?;
    let qs: Vec<Question> = e::records(docs, sid, "questions.json").ok_or("soru belgesi")?;
    let ideas: Vec<Idea> = e::records(docs, sid, "ideas.json").ok_or("fikir belgesi")?;
    let (st_json, st) = state_doc(docs, sid).ok_or("state.json okunamadı/bozuk")?;
    if store::has_big_int(&st_json) {
        return Err("state sayı güvensiz");
    }
    let state_val = |k: &str| -> Option<Json> {
        match &st_json {
            Json::Object(m) => m.get(k).cloned(),
            _ => None,
        }
    };

    let mut out = String::new();
    if sid != "default" {
        out.push_str(&format!("kimlik: {sid}"));
        if !cfg.str_of("label").is_empty() {
            out.push_str(&format!(" ({})", cfg.str_of("label")));
        }
        out.push('\n');
    }
    let sflag = e::sflag(sid);
    let enabled = cfg.bool_of("enabled");
    let brain_model = match cfg.str_of("brain_model") {
        "" => "varsayılan",
        m => m,
    };
    out.push_str(&format!(
        "değnekçi: {}  mod={}  tick={}s  tur≥{}dk  max_active={}  beyin={} ({} {} {})\n",
        if enabled { "AÇIK" } else { "KAPALI" },
        cfg.str_of("mode"),
        int_field("tick_seconds")?,
        int_field("tour_minutes")?,
        int_field("max_active")?,
        cfg.str_of("brain_name"),
        cfg.str_of("brain_cli"),
        brain_model,
        cfg.str_of("brain_effort"),
    ));

    let map = projects
        .iter()
        .map(|(n, p)| (n.clone(), p.clone()))
        .collect();
    let counts = report::summarize_projects(&map);
    let icon = |p: &str| PHASE_ICON.iter().find(|(k, _)| *k == p).map(|(_, i)| *i);
    let mut parts = Vec::new();
    for (p, n) in counts.iter() {
        parts.push(format!("{} {p}={n}", icon(p).ok_or("bilinmeyen faz")?));
    }
    out.push_str(&format!(
        "projeler: {}  (toplam {})\n",
        parts.join("  "),
        projects.len()
    ));

    let raw = cards
        .iter()
        .filter(|(_, c)| !c.get("summarized").is_none_or(Json::truthy))
        .count();
    let stale = cards
        .iter()
        .filter(|(_, c)| c.get("stale").is_some_and(Json::truthy))
        .count();
    out.push_str(&format!(
        "kartlar: {} (ham {raw}, bayat {stale})   kart yenileme: {}\n",
        cards.len(),
        if cfg.bool_of("card_refresh") {
            "açık"
        } else {
            "kapalı"
        }
    ));

    let open: Vec<&Question> = questions::open_questions(&qs);
    let new_ideas = ideas.iter().filter(|i| i.status == "new").count();
    let pending = match state_val("pending_items") {
        None => "0".to_string(),
        v => fstr(v.as_ref()).ok_or("pending_items türü")?,
    };
    out.push_str(&format!(
        "açık soru: {}   yeni fikir: {new_ideas}   bekleyen madde: {pending}   son tick: {}   son tur: {}\n",
        open.len(),
        ago(stamp_or_zero(state_val("last_tick").as_ref()).ok_or("last_tick türü")?, now),
        ago(stamp_or_zero(state_val("last_tour").as_ref()).ok_or("last_tour türü")?, now),
    ));

    match state_val("ho_pending") {
        Some(j) if j.truthy() => {
            let names: Vec<String> = match &j {
                Json::Object(m) => m.keys().cloned().collect(),
                Json::Array(a) => a
                    .iter()
                    .map(|x| x.as_str().map(str::to_string))
                    .collect::<Option<_>>()
                    .ok_or("ho_pending öğe türü")?,
                _ => return Err("ho_pending türü"),
            };
            out.push_str(&format!("handover bekleyen: {}\n", names.join(", ")));
        }
        _ => {}
    }

    let oc = outcomes(docs, sid, now)?;
    if !oc.is_empty() {
        let items: Vec<String> = oc
            .iter()
            .map(|(k, v)| format!("{k} {}/{}", v[0], v[1]))
            .collect();
        out.push_str(&format!(
            "sonuç (24 sa, etkili/etkisiz): {}\n",
            items.join("  ")
        ));
    }

    for en in recovery::loop_paused(&st, now).map_err(|_| "loop_guard biçimi")? {
        let until = en
            .get("until")
            .and_then(Value::as_f64)
            .ok_or("loop_guard until")?;
        out.push_str(&format!(
            "döngü durduruldu: {} -> {} (bitiş {})\n",
            en.get("kind").and_then(Value::as_str).unwrap_or(""),
            en.get("name").and_then(Value::as_str).unwrap_or(""),
            cops_steward_core::pyc::localtime(until).format("%d %H:%M"),
        ));
    }
    for en in recovery::api_error_brief(&st).map_err(|_| "api_err biçimi")? {
        let name = en.get("name").and_then(Value::as_str).unwrap_or("");
        let since = en
            .get("since")
            .and_then(Value::as_f64)
            .ok_or("api_err since")?;
        if since.abs() > 1e12 {
            return Err("api_err since büyük");
        }
        let nudges = en
            .get("nudges")
            .and_then(Value::as_i64)
            .ok_or("api_err nudges")?;
        let gave_up = en.get("gave_up").and_then(Value::as_bool).unwrap_or(false);
        let who = if name == cfg.str_of("brain_name") {
            "BEYİN "
        } else {
            ""
        };
        out.push_str(&format!(
            "API hatası: {who}{name} ({} beri, {nudges} 'devam'{})\n",
            ago(since, now),
            if gave_up { ", BIRAKILDI" } else { "" }
        ));
    }

    let mut only_task: Vec<&str> = projects
        .iter()
        .filter(|(_, p)| p.only_task)
        .map(|(n, _)| n.as_str())
        .collect();
    only_task.sort_unstable();
    if !only_task.is_empty() {
        out.push_str(&format!("yalnız görev: {}\n", only_task.join(", ")));
    }

    if !remote.is_empty() {
        let mut named: Vec<String> = remote.iter().map(|(n, h)| format!("{n}@{h}")).collect();
        named.sort();
        out.push_str(&format!(
            "uzak projeler: {}   uzak eylem: {}\n",
            named.join(", "),
            if cfg.bool_of("remote_actions") {
                "açık"
            } else {
                "kapalı"
            }
        ));
        let mut hosts: Vec<String> = remote.iter().map(|(_, h)| h.clone()).collect();
        hosts.sort();
        hosts.dedup();
        out.push_str(&format!(
            "uzak host sağlığı: {}\n",
            remote_health_line(sid, &hosts, panel)?
        ));
    }

    let owners = b::ownership_owners(docs, settings).ok_or("sahiplik belgeleri")?;
    let mut mine: Vec<&str> = projects
        .iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| owners.get(*n).is_some_and(|v| v.len() > 1))
        .collect();
    mine.sort_unstable();
    for n in mine {
        out.push_str(&format!(
            "uyarı: sahiplik ÇAKIŞMASI '{n}' ({}): hiçbiri yönetmez; birinin projects.json'undan çıkarın\n",
            owners[n].join(", ")
        ));
    }

    let js = load_jobs(docs, sid).ok_or("jobs.json okunamadı/bozuk")?;
    if !js.is_empty() {
        let open_n = js.iter().filter(|j| jobs::is_open(j)).count();
        let mut wait_n = 0;
        for j in &js {
            if !jobs::pending_stage(j)
                .map_err(|_| "iş kaydı alanı")?
                .is_empty()
            {
                wait_n += 1;
            }
        }
        out.push_str(&format!(
            "iş kuyruğu: {open_n} açık, {wait_n} iletilmemiş (py/cops steward{sflag} jobs)\n"
        ));
    }

    for q in open.iter().take(5) {
        out.push_str(&format!(
            "  ? [{}] {}: {}\n",
            q.id,
            if q.project.is_empty() {
                "-"
            } else {
                &q.project
            },
            head(&q.text, 120)
        ));
    }
    if !enabled {
        out.push_str(&format!("\naçmak için: py/cops steward{sflag} on   (ya da panel Ayarlar) — hiçbir şey kendiliğinden başlamaz\n"));
    }
    for l in freshness_lines(bundled_persona)? {
        out.push_str(&l);
        out.push('\n');
    }
    Ok(out)
}
