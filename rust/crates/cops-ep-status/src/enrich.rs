//! Satır zenginleştirmeleri (D2a-2b): `web.py`nin `_needs_ho_cached`, `_is_busy_cached`, `_live_usage`, `_live_phase`,
//! `_live_failed_turns`, `_cache_info_cached`, `_context_info_cached`, `_usage_total`, `_live_model_effort`,
//! `_ucli_flags` ve `web_steward.waiting_row_fields` karşılıkları. Önbellek süreleri Python'la aynıdır.
//!
//! SALT OKUMA: `_context_info_cached`in tmux `@cops_ctx` itmesi burada YOK.
use crate::{object, LocalSources};
use cops_procscan::needs_ho::NeedsHo;
use cops_procscan::status::{Probe, UcliFlags};
use cops_procscan::usage::{Totals, Usage, UsageCache};
use cops_procscan::{transcript::jsonl_path_for, Session};
use cops_providers::pyfmt::{parse_float, splitlines};
use cops_providers::pyjson::Py;
use cops_providers::Cli;
use cops_state::{Json, Map};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

const NEEDS_HO_TTL: f64 = 30.0;
const BUSY_TTL: f64 = 2.0;
const CACHE_INFO_TTL: f64 = 20.0;
const BUSY_CAPTURE_LINES: u32 = 8;
const CONTEXT_TAIL_BYTES: u64 = 262_144;
const SESSION_RECORD_MAX_BYTES: u64 = 1 << 20;
const CACHE_PRUNE_ABOVE: usize = 256;
const WAIT_AMBER: i64 = 300;
const WAIT_RED: i64 = 600;
const STALL_AMBER: i64 = 60;
const STALL_RED: i64 = 180;
const QUOTA_CACHED_WEIGHT: f64 = 0.03;

type Keyed<T> = HashMap<(String, u32), (f64, T)>;
type LiveValues = ((PathBuf, u128, u64), Option<String>, Option<String>);

/// Çağrılar arasında yaşayan satır önbellekleri.
#[derive(Debug, Default)]
pub(crate) struct RowCaches {
    needs_ho: HashMap<String, (f64, Option<bool>)>,
    busy: HashMap<String, (f64, Option<bool>)>,
    /// Toplu ekran okumasının en son denendiği tur (`Turn::mono`): turda en çok BİR deneme, başarısızsa satırlar
    /// oturum başına yola düşer (ölü oturum listede kalınca her satırda yeniden denenmez).
    busy_batch_mono: Option<f64>,
    /// (son istek epoch'u, ömür)
    cache: Keyed<(Option<f64>, u64)>,
    /// (token, eşik)
    context: Keyed<(Option<i64>, i64)>,
    usage: UsageCache,
    live_values: HashMap<u32, LiveValues>,
    ucli_flags: HashMap<u32, UcliFlags>,
}

impl RowCaches {
    /// Ölen süreçlerin pid anahtarlı girdileri.
    pub(crate) fn retain_live(&mut self, live: &[Session]) {
        let pids: HashSet<u32> = live.iter().map(|s| s.pid).collect();
        self.live_values.retain(|pid, _| pids.contains(pid));
        self.ucli_flags.retain(|pid, _| pids.contains(pid));
    }
}

/// Bir turun ortak girdileri.
pub(crate) struct Turn<'a, 'b> {
    pub src: &'a LocalSources<'b>,
    pub probe: Probe,
    /// `time.time()`
    pub now: f64,
    /// tekdüze saat
    pub mono: f64,
    /// Bu turdaki canlı oturumlar (toplu tmux okuması için).
    pub peers: &'a [Session],
}

fn opt<T: Into<Json>>(v: Option<T>) -> Json {
    v.map_or(Json::Null, Into::into)
}

fn int(v: u64) -> Json {
    Json::Int(i64::try_from(v).unwrap_or(i64::MAX))
}

fn sid(s: &Session) -> Option<&str> {
    s.sid.as_deref()
}

fn cli(s: &Session) -> Cli {
    Cli::parse(&s.cli)
}

fn prune<T>(map: &mut Keyed<T>, mono: f64) {
    if map.len() > CACHE_PRUNE_ABOVE {
        map.retain(|_, (until, _)| *until > mono);
    }
}

fn needs_ho(t: &Turn, c: &mut RowCaches, s: &Session) -> Option<bool> {
    if let Some((until, v)) = c.needs_ho.get(&s.name) {
        if *until > t.mono {
            return *v;
        }
    }
    // sid yoksa Python gibi cwd'deki en yeni transkript
    let path = t.src.live.jsonl_path_for(&s.cwd, sid(s)).map(PathBuf::from);
    let value = Some(
        NeedsHo::new(t.src.docs.dir().root())
            .needs_ho(&s.cwd, path.as_deref())
            .value,
    );
    c.needs_ho
        .insert(s.name.clone(), (t.mono + NEEDS_HO_TTL, value));
    value
}

/// Bu turda yenilenmesi gereken tüm tmux tabanlı oturumların ekranını TEK tmux çağrısıyla okuyup `busy` önbelleğini
/// doldurur (oturum başına `capture-pane` süreci açmaz). Toplu çağrı başarısız olursa önbellek boş kalır ve her satır eski
/// oturum başına yola düşer; TTL ve sonuç aynı.
fn prefetch_busy(t: &Turn, c: &mut RowCaches) {
    if c.busy_batch_mono == Some(t.mono) {
        return;
    }
    let due: Vec<&Session> = t
        .peers
        .iter()
        .filter(|s| {
            let cli = cli(s);
            cli.busy_status_pattern().is_some()
                && t.probe.is_tmux_backed(s.pid)
                && t.src.live.live_busy(cli, &s.cwd, sid(s)).is_none()
                && !c
                    .busy
                    .get(&s.name)
                    .is_some_and(|(until, _)| *until > t.mono)
        })
        .collect();
    if due.len() < 2 {
        return;
    }
    c.busy_batch_mono = Some(t.mono);
    let names: Vec<String> = due.iter().map(|s| s.name.clone()).collect();
    let Ok(screens) = t.src.tmux.capture_plain_many(&names, BUSY_CAPTURE_LINES) else {
        return;
    };
    for (s, text) in due.iter().zip(screens) {
        let value = cli(s)
            .busy_status_pattern()
            .and_then(|p| Some(regex::Regex::new(p).ok()?.is_match(&text)));
        c.busy.insert(s.name.clone(), (t.mono + BUSY_TTL, value));
    }
}

fn busy(t: &Turn, c: &mut RowCaches, s: &Session) -> Option<bool> {
    let cli = cli(s);
    if let Some(v) = t.src.live.live_busy(cli, &s.cwd, sid(s)) {
        return Some(v);
    }
    if !t.probe.is_tmux_backed(s.pid) {
        return None;
    }
    let pattern = cli.busy_status_pattern()?;
    if let Some((until, v)) = c.busy.get(&s.name) {
        if *until > t.mono {
            return *v;
        }
    }
    prefetch_busy(t, c);
    if let Some((until, v)) = c.busy.get(&s.name) {
        if *until > t.mono {
            return *v;
        }
    }
    let value = t
        .src
        .tmux
        .capture_plain(&s.name, BUSY_CAPTURE_LINES)
        .ok()
        .and_then(|text| Some(regex::Regex::new(pattern).ok()?.is_match(&text)));
    c.busy.insert(s.name.clone(), (t.mono + BUSY_TTL, value));
    value
}

fn usage(t: &Turn, s: &Session) -> Json {
    let Some(u) = t.src.live.live_usage(cli(s), &s.cwd, sid(s)) else {
        return Json::Null;
    };
    let mut out: Map = cops_providers::ucli_status::USAGE_FIELDS
        .iter()
        .zip(u.values())
        .map(|(k, v)| (k.to_string(), int(v)))
        .collect();
    let cached = u.cached_tokens.min(u.prompt_tokens);
    let quota = ((u.prompt_tokens - cached) as f64
        + QUOTA_CACHED_WEIGHT * cached as f64
        + u.completion_tokens as f64)
        .round_ties_even() as i64;
    let (amber, red) = t.src.settings.ucli_usage_warn_thresholds();
    let (amber, red) = (amber.saturating_i64(), red.saturating_i64());
    let warn = if red > 0 && quota >= red {
        2
    } else {
        i64::from(amber > 0 && quota >= amber)
    };
    out.insert("quota_tokens".into(), Json::Int(quota));
    out.insert("warn".into(), Json::Int(warn));
    Json::Object(out)
}

fn phase(t: &Turn, s: &Session) -> Json {
    let Some(p) = t.src.live.live_phase(cli(s), &s.cwd, sid(s)) else {
        return Json::Null;
    };
    let since = |last: Option<u64>| {
        last.filter(|v| *v != 0)
            .map(|v| ((t.now - v as f64) as i64).max(0))
    };
    // PHASE_INT_FIELDS[0] = since_unix
    let (elapsed, idle) = (since(p.ints[0]), since(p.last_unix));
    let level = |v: Option<i64>, amber: i64, red: i64| match v {
        Some(v) if v >= red => 2,
        Some(v) if v >= amber => 1,
        _ => 0,
    };
    let warn = match p.name.as_str() {
        "retry_backoff" | "rate_limited" => 1,
        "waiting_response" => level(elapsed, WAIT_AMBER, WAIT_RED),
        "thinking" | "writing" => level(idle, STALL_AMBER, STALL_RED),
        _ => 0,
    };
    let mut out = Map::new();
    out.insert("name".into(), p.name.as_str().into());
    for (k, v) in cops_providers::ucli_status::PHASE_INT_FIELDS
        .iter()
        .zip(p.ints)
    {
        if let Some(v) = v {
            out.insert(k.to_string(), int(v));
        }
    }
    if let Some(d) = &p.detail {
        out.insert("detail".into(), d.as_str().into());
    }
    out.insert("elapsed".into(), opt(elapsed.map(Json::Int)));
    out.insert("idle".into(), opt(idle.map(Json::Int)));
    out.insert("warn".into(), Json::Int(warn));
    Json::Object(out)
}

fn failed_turns(t: &Turn, s: &Session) -> Json {
    let Some(f) = t.src.live.live_failed_turns(cli(s), &s.cwd, sid(s)) else {
        return Json::Null;
    };
    let mut out = Map::new();
    out.insert("count".into(), int(f.count));
    out.insert("last_unix".into(), int(f.last_unix));
    if let Some(e) = f.last_error {
        out.insert("last_error".into(), e.into());
    }
    Json::Object(out)
}

fn cache_info(t: &Turn, c: &mut RowCaches, s: &Session) -> Json {
    let key = (s.name.clone(), s.pid);
    let hit = c.cache.get(&key).filter(|(until, _)| *until > t.mono);
    let (last, ttl) = match hit {
        Some((_, v)) => *v,
        None => {
            let cli = cli(s);
            let ttl = cli.prompt_cache_ttl_seconds().unwrap_or(0);
            let last = (ttl != 0)
                .then(|| {
                    t.src
                        .live
                        .last_request_epoch(cli, &s.cwd, sid(s), Some(i64::from(s.pid)))
                })
                .flatten();
            prune(&mut c.cache, t.mono);
            c.cache.insert(key, (t.mono + CACHE_INFO_TTL, (last, ttl)));
            (last, ttl)
        }
    };
    match last {
        Some(last) if ttl != 0 => object([
            ("age", Json::Int(((t.now - last) as i64).max(0))),
            ("ttl", int(ttl)),
        ]),
        _ => Json::Null,
    }
}

/// `int(u.get(key, 0))`; `None` = Python'da istisna.
fn py_int_of(v: Option<&Py>) -> Option<i64> {
    match v {
        None => Some(0),
        Some(Py::Int(i)) => Some(*i),
        Some(Py::Bool(b)) => Some(i64::from(*b)),
        Some(Py::Float(f)) if f.is_finite() => Some(*f as i64),
        Some(Py::Str(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// py: CONTEXT_BOUNDARY_TAIL_BYTES (sıkışma özeti + ekler 256 KB'yi aşabiliyor).
const CONTEXT_BOUNDARY_TAIL_BYTES: u64 = 4 * 1024 * 1024;

/// Sondan ilk karar veren satır (py: `_context_from_tail`).
enum TailHit {
    /// `usage` satırı; `None` = Python'da istisna (taramayı bitirir).
    Usage(Option<i64>),
    Boundary(Option<i64>),
    Nothing,
}

/// `web_steward.context_tokens_for` (claude).
fn claude_context(t: &Turn, s: &Session) -> Option<i64> {
    let sid = sid(s).filter(|v| !v.is_empty())?;
    let path = t.src.live.jsonl_path_for(&s.cwd, Some(sid))?;
    let size = t.src.live.probe.file_size(&path)?;
    for (window, boundary_only) in [
        (CONTEXT_TAIL_BYTES, false),
        (CONTEXT_BOUNDARY_TAIL_BYTES, true),
    ] {
        let data = t.src.live.probe.read_tail(&path, window)?;
        match context_hit(&String::from_utf8_lossy(&data)) {
            TailHit::Boundary(n) => return n,
            TailHit::Usage(n) => return n.filter(|_| !boundary_only),
            TailHit::Nothing if size <= window => break,
            TailHit::Nothing => {}
        }
    }
    None
}

fn context_hit(tail: &str) -> TailHit {
    for line in splitlines(tail).into_iter().rev() {
        let boundary = line.contains("\"compact_boundary\"");
        if !boundary && (!line.contains("\"usage\"") || !line.contains("\"assistant\"")) {
            continue;
        }
        let Some(row) = Py::parse(line) else { continue };
        if !row.is_object() {
            return TailHit::Usage(None);
        }
        if boundary
            && row.get("type").and_then(Py::as_str) == Some("system")
            && row.get("subtype").and_then(Py::as_str) == Some("compact_boundary")
            && !row.get("isSidechain").is_some_and(|v| v.truthy())
        {
            let post = row.get("compactMetadata").and_then(|m| m.get("postTokens"));
            return TailHit::Boundary(match post {
                Some(Py::Int(n)) if *n >= 0 => Some(*n),
                Some(Py::Float(f)) if (0.0..9.223_372_036_854_775e18).contains(f) => {
                    Some(*f as i64)
                }
                _ => None,
            });
        }
        let Some(m) = row.get("message").filter(|m| m.truthy()) else {
            continue;
        };
        if !m.is_object() {
            return TailHit::Usage(None);
        }
        if m.get("role").and_then(Py::as_str) != Some("assistant") {
            continue;
        }
        let Some(u) = m.get("usage").filter(|u| u.truthy()) else {
            continue;
        };
        if !u.is_object() {
            return TailHit::Usage(None);
        }
        return TailHit::Usage(
            [
                "input_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ]
            .iter()
            .try_fold(0i64, |sum, k| {
                Some(sum.saturating_add(py_int_of(u.get(k))?))
            }),
        );
    }
    TailHit::Nothing
}

/// `steward.context_threshold` (küçük kopya: `cops-steward-core`a bağlanılmaz; parite testi Python'a karşı).
pub fn context_threshold(general: i64, fable: i64, model: &str) -> i64 {
    if cops_state::pycompat::lower(model).contains("fable") && fable != 0 && general != 0 {
        fable.min(general)
    } else {
        general
    }
}

fn context_info(t: &Turn, c: &mut RowCaches, s: &Session) -> Json {
    if s.cli == "shell" {
        return Json::Null;
    }
    let key = (s.name.clone(), s.pid);
    let hit = c.context.get(&key).filter(|(until, _)| *until > t.mono);
    let (tokens, warn) = match hit {
        Some((_, v)) => *v,
        None => {
            let mut tokens = match cli(s) {
                Cli::Claude if s.cli == "claude" => claude_context(t, s),
                other => t.src.live.live_context(other, &s.cwd, sid(s)),
            };
            let mut warn = 0;
            match t.src.settings.steward_config("default") {
                Ok(cfg) => {
                    warn = context_threshold(
                        cfg.int_of("context_warn_tokens"),
                        cfg.int_of("context_warn_tokens_fable"),
                        s.model.as_deref().unwrap_or(""),
                    );
                }
                Err(_) => tokens = None,
            }
            prune(&mut c.context, t.mono);
            c.context
                .insert(key, (t.mono + CACHE_INFO_TTL, (tokens, warn)));
            (tokens, warn)
        }
    };
    match tokens {
        Some(n) if n != 0 => object([("tokens", Json::Int(n)), ("warn", Json::Int(warn))]),
        _ => Json::Null,
    }
}

fn totals(t: &Totals) -> [(&'static str, Json); 5] {
    [
        ("in", int(t.input)),
        ("out", int(t.output)),
        ("cache_write", int(t.cache_write)),
        ("cache_read", int(t.cache_read)),
        ("turns", int(t.turns)),
    ]
}

/// Python gövdesinin biçimi (Rust'ın ek atlanan-satır sayacı tele çıkmaz).
fn usage_json(u: &Usage) -> Json {
    let map = |pairs: &[(&str, Json)]| -> Map {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    };
    let mut out = map(&totals(&u.main));
    let mut sub = map(&[("n", int(u.subagents.n))]);
    sub.extend(map(&totals(&u.subagents.totals)));
    out.insert("subagents".into(), Json::Object(sub));
    let families = u
        .by_family
        .iter()
        .map(|(f, t)| (f.to_string(), Json::Object(map(&totals(t)))))
        .collect();
    out.insert("by_family".into(), Json::Object(families));
    Json::Object(out)
}

fn usage_total(t: &Turn, c: &mut RowCaches, s: &Session) -> Json {
    if s.cli != "claude" || sid(s).is_none_or(str::is_empty) {
        return Json::Null;
    }
    jsonl_path_for(t.src.procs, &s.cwd, sid(s))
        .and_then(|p| c.usage.get(&p))
        .map_or(Json::Null, |u| usage_json(&u))
}

/// `_live_model_effort`.
fn live_model_effort(t: &Turn, c: &mut RowCaches, s: &Session) -> (Option<String>, Option<String>) {
    let fallback = || (s.model.clone(), s.effort.clone());
    if s.cli != "claude" || sid(s).is_none_or(str::is_empty) {
        return fallback();
    }
    let Some(path) = jsonl_path_for(t.src.procs, &s.cwd, sid(s)) else {
        return fallback();
    };
    let Ok(meta) = std::fs::metadata(&path) else {
        return fallback();
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let key = (path.clone(), mtime, meta.len());
    let (model, effort) = match c.live_values.get(&s.pid) {
        Some((k, m, e)) if *k == key => (m.clone(), e.clone()),
        _ => {
            let (Some(since), Some(p)) = (t.probe.started_at(s.pid), path.to_str()) else {
                return fallback();
            };
            let m = t.src.live.last_assistant_model(p, Some(since));
            let e = t.src.live.last_assistant_effort(p, Some(since));
            c.live_values.insert(s.pid, (key, m.clone(), e.clone()));
            (m, e)
        }
    };
    let or = |v: Option<String>, d: &Option<String>| v.filter(|v| !v.is_empty()).or(d.clone());
    (or(model, &s.model), or(effort, &s.effort))
}

fn ucli_flags(t: &Turn, c: &mut RowCaches, s: &Session) -> Json {
    if s.cli != "ucli" {
        return Json::Null;
    }
    let flags = match c.ucli_flags.get(&s.pid) {
        Some(f) => f.clone(),
        None => {
            let Some(f) = t.probe.ucli_flags(s) else {
                return Json::Null;
            };
            c.ucli_flags.insert(s.pid, f.clone());
            f
        }
    };
    let mut out: Map = [
        ("write", Json::from(flags.write)),
        ("exec", flags.exec.into()),
        ("max_cost_usd", opt(flags.max_cost_usd.map(Json::Float))),
        ("ask", flags.ask.into()),
        ("checks", flags.checks.into()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    if let Some(tools) = t.src.live.live_tools(cli(s), &s.cwd, sid(s)) {
        let tools = tools.into_iter().map(Json::from).collect();
        out.insert("tools".into(), Json::Array(tools));
    }
    Json::Object(out)
}

/// `owner_dialog.session_waiting`: (`waitingFor`, başlangıç epoch sn; 0 = bilinmiyor).
fn session_waiting(t: &Turn, pid: u32) -> (String, f64) {
    let none = (String::new(), 0.0);
    let path = format!("{}/{pid}.json", t.src.live.paths.claude_sessions_dir());
    let Some(record) = t
        .src
        .live
        .probe
        .read_bytes(&path, SESSION_RECORD_MAX_BYTES)
        .and_then(|raw| String::from_utf8(raw).ok())
        .and_then(|text| Py::parse(&text))
    else {
        return none;
    };
    let same_pid = match record.get("pid") {
        Some(Py::Int(i)) => *i == i64::from(pid),
        Some(Py::Float(f)) => *f == f64::from(pid),
        Some(Py::Bool(b)) => u32::from(*b) == pid,
        _ => false,
    };
    if !same_pid || record.get("status").and_then(Py::as_str) != Some("waiting") {
        return none;
    }
    let what = record
        .get("waitingFor")
        .filter(|v| v.truthy())
        .map_or_else(|| "waiting".to_string(), Py::py_str);
    let since = match record.get("statusUpdatedAt") {
        Some(Py::Int(i)) => Some(*i as f64),
        Some(Py::Float(f)) => Some(*f),
        Some(Py::Bool(b)) => Some(f64::from(u8::from(*b))),
        Some(Py::Str(s)) => parse_float(s),
        Some(Py::BigInt(s)) => s.parse().ok(),
        _ => None,
    }
    .map(|ms| ms / 1000.0)
    .filter(|v| v.is_finite() && *v > 0.0);
    (what, since.unwrap_or(0.0))
}

fn put(row: &mut Map, key: &str, value: Json) {
    row.insert(key.into(), value);
}

/// `needs_ho` .. `usage_total` (satırda `kind` ile `history_size` arası).
pub(crate) fn state_fields(row: &mut Map, t: &Turn, c: &mut RowCaches, s: Option<&Session>) {
    let v = s.map(|s| needs_ho(t, c, s));
    put(row, "needs_ho", opt(v.flatten()));
    let v = s.map(|s| busy(t, c, s));
    put(row, "busy", opt(v.flatten()));
    put(row, "usage", s.map_or(Json::Null, |s| usage(t, s)));
    put(row, "phase", s.map_or(Json::Null, |s| phase(t, s)));
    put(
        row,
        "failed_turns",
        s.map_or(Json::Null, |s| failed_turns(t, s)),
    );
    put(row, "cache", s.map_or(Json::Null, |s| cache_info(t, c, s)));
    put(
        row,
        "context",
        s.map_or(Json::Null, |s| context_info(t, c, s)),
    );
    put(
        row,
        "usage_total",
        s.map_or(Json::Null, |s| usage_total(t, c, s)),
    );
}

/// `live_model` .. `waiting_since` (satırda `host`tan sonra).
pub(crate) fn tail_fields(row: &mut Map, t: &Turn, c: &mut RowCaches, s: Option<&Session>) {
    let (model, effort) = s.map_or((None, None), |s| live_model_effort(t, c, s));
    put(row, "live_model", opt(model));
    put(row, "live_effort", opt(effort));
    put(
        row,
        "ucli_flags",
        s.map_or(Json::Null, |s| ucli_flags(t, c, s)),
    );
    let (what, since) = s
        .filter(|s| s.cli == "claude")
        .map_or((String::new(), 0.0), |s| session_waiting(t, s.pid));
    put(row, "waiting_for", what.into());
    put(
        row,
        "waiting_since",
        opt((since != 0.0).then_some(Json::Float(since))),
    );
}
