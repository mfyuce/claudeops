//! Yerel süreçten türeyen alanlar (D2a-2): `config_*`, `dups`, `sessions` (zenginleştirmeler `enrich`te), `layout_missing_deps`, `diag`in
//! süreç/dosya alanları. Tarama çağırandan gelir (`cops_procscan::find_sessions`; `agy_learned` kalıcılaştırılmaz).
//!
//! `diag`da üretilmeyen anahtarlar (uydurma/`null` yok, anahtar hiç konmaz): [`MISSING_DIAG_KEYS`]. Bu dilim tek başına
//! `/api/status` cevabı DEĞİLDİR.
use crate::enrich::{state_fields, tail_fields, RowCaches, Turn};
use crate::{attach_labels, err, object, sort_by_cwd, StatusError};
use cops_procscan::status::{OrphanTracker, Probe};
use cops_procscan::{duplicates, procfs::ProcFs, Config, Scan, Session};
use cops_providers::Live;
use cops_state::instances::Instances;
use cops_state::roster::{ProjectState, Roster};
use cops_state::settings::Settings;
use cops_state::settings_read::which;
use cops_state::{pycompat, Json, Map, StateDocs};
use cops_tmux::Tmux;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

/// `diag`ın yalnız Python belleğinde olan alanları.
pub const MISSING_DIAG_KEYS: [&str; 3] = ["skipped", "web_pid", "web_uptime_seconds"];

const HISTORY_TTL: f64 = 30.0;
const FALLBACK_ALERT_THRESHOLD: i64 = 2;
const FALLBACK_ALERT_WINDOW_MINUTES: f64 = 15.0;
const DIAG_TAIL_WINDOW: u64 = 512 * 1024;
const DIAG_TAIL_LINES: usize = 500;

/// Okunan dış kaynaklar.
pub struct LocalSources<'a> {
    /// Salt okuma kipinde.
    pub docs: &'a StateDocs,
    pub settings: &'a Settings,
    pub procs: &'a Config,
    pub tmux: &'a Tmux,
    /// Sağlayıcıların canlı okuyucuları (ayar, yollar ve G/Ç çağırandan; saat bu turun saati olmalı).
    pub live: &'a Live<'a>,
    /// `~/.claude.json`
    pub claude_config: &'a Path,
    /// Panel sürecinin `PATH`i.
    pub path_env: Option<&'a OsString>,
    /// `py/webui/dist`
    pub dist: &'a Path,
    pub diag_log: &'a Path,
}

/// Çağrılar arasında yaşayan bellek (Python `_HISTORY_CACHE`, `discovery._SPIN_SINCE`).
#[derive(Debug, Default)]
pub struct LocalState {
    history: HashMap<String, (f64, Option<u32>)>,
    orphans: OrphanTracker,
    rows: RowCaches,
}

impl LocalState {
    /// `_history_size_cached`: ada göre 30 sn; okunamayan (`None`) da önbelleklenir.
    fn history_size(&mut self, tmux: &Tmux, name: &str, mono: f64) -> Option<u32> {
        if let Some((until, v)) = self.history.get(name) {
            if *until > mono {
                return *v;
            }
        }
        let v = tmux.pane_size(name).ok().map(|s| s.history_size);
        self.history
            .insert(name.to_string(), (mono + HISTORY_TTL, v));
        v
    }
}

/// `config.validate_config`. Yalnız "geçerli" ve "yok" üretilir: bozuk/okunamayan dosyada Python'un istisna metni
/// (`config_detail`) birebir üretilemez, hata döner.
fn config_status(path: &Path) -> Result<(bool, &'static str), StatusError> {
    const F: &str = "config";
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((false, "not_found")),
        Err(_) => return Err(err(F, "okunamadı")),
    };
    let text = std::str::from_utf8(&raw).map_err(|_| err(F, "UTF-8 değil"))?;
    if text.starts_with('\u{feff}') {
        return Err(err(F, "BOM"));
    }
    Json::parse_lossy(text).map_err(|_| err(F, "JSON ayrıştırılamadı"))?;
    Ok((true, "valid"))
}

/// Canlı süreç -> roster satırı: önce tam ad (aynı adda sonuncusu), sonra kayıtsız eski süreçte taban ad (ilki).
fn assign<'a>(
    live: &'a [Session],
    active: &HashSet<&str>,
    registry: &Map,
) -> HashMap<&'a str, &'a Session> {
    let mut out: HashMap<&str, &Session> = HashMap::new();
    for s in live {
        if active.contains(s.name.as_str()) {
            out.insert(&s.name, s);
        }
    }
    for s in live {
        let base = s.base();
        if !active.contains(s.name.as_str())
            && !registry.contains_key(&s.name)
            && active.contains(base)
        {
            out.entry(base).or_insert(s);
        }
    }
    out
}

/// Python `_inside_of`: süreç başka bir oturumun pane'indeyse o oturumun adı.
fn inside_of(panes: &[cops_tmux::PaneRoot], s: &Session) -> Option<String> {
    cops_tmux::host_pane_in(panes, s.pid, &s.name).map(|h| h.session)
}

/// Satırın süreçten gelen ilk alanları (`running` .. `kind`).
fn process_fields(row: &mut Map, s: Option<&Session>) {
    row.insert("running".into(), s.is_some().into());
    row.insert(
        "pid".into(),
        s.map_or(Json::Null, |s| Json::Int(i64::from(s.pid))),
    );
    row.insert("cpu".into(), s.map_or(Json::Null, |s| Json::Float(s.cpu)));
    row.insert(
        "kind".into(),
        s.map_or(Json::Null, |s| {
            if s.is_fresh() { "fresh" } else { "resume" }.into()
        }),
    );
}

fn put<const N: usize>(row: &mut Map, pairs: [(&str, Json); N]) {
    row.extend(pairs.into_iter().map(|(k, v)| (k.to_string(), v)));
}

fn session_rows(
    src: &LocalSources<'_>,
    live: &[Session],
    state: &mut LocalState,
    now: f64,
    mono: f64,
) -> Result<Vec<Json>, StatusError> {
    const F: &str = "sessions";
    let fleet = Roster::new(src.docs)
        .fleet_status()
        .map_err(|_| err(F, "roster/models okunamadı"))?;
    let registry = Instances::new(src.docs).load();
    let active: HashSet<&str> = fleet
        .iter()
        .filter(|(_, p)| p.state == ProjectState::Active)
        .map(|(n, _)| n.as_str())
        .collect();
    let assigned = assign(live, &active, &registry);
    let assigned_pids: HashSet<u32> = assigned.values().map(|s| s.pid).collect();
    let turn = Turn {
        src,
        probe: Probe::new(src.procs).memoized(),
        now,
        mono,
        peers: live,
    };
    let probe = &turn.probe;
    let by_cwd = sort_by_cwd(src.settings);
    let key = |name: &str, cwd: &str| {
        let (cwd, nm) = (pycompat::lower(cwd), pycompat::lower(name));
        if by_cwd {
            (cwd, nm)
        } else {
            (nm, cwd)
        }
    };
    let mut roster: Vec<_> = fleet
        .iter()
        .filter(|(_, p)| p.state == ProjectState::Active)
        .collect();
    roster.sort_by_cached_key(|(name, p)| key(name, &p.cwd));

    // tek tmux çağrısı: shell içinde elle açılan CLI'nin `inside` alanı
    let panes = src.tmux.host_panes();
    let mut rows: Vec<((String, String), Json)> = Vec::new();
    for (name, p) in roster {
        let s = assigned.get(name.as_str()).copied();
        let backed = s.is_some_and(|s| probe.is_tmux_backed(s.pid));
        let inside = s.filter(|_| backed).and_then(|s| inside_of(&panes, s));
        let history = s
            .filter(|_| backed)
            .and_then(|s| state.history_size(src.tmux, &s.name, mono));
        let mut row = Map::new();
        put(
            &mut row,
            [
                ("name", name.as_str().into()),
                ("model", p.model.as_str().into()),
                ("cwd", p.cwd.as_str().into()),
                ("cli", s.map_or(p.cli.as_str(), |s| s.cli.as_str()).into()),
            ],
        );
        process_fields(&mut row, s);
        state_fields(&mut row, &turn, &mut state.rows, s);
        put(
            &mut row,
            [
                (
                    "history_size",
                    history.map_or(Json::Null, |h| Json::Int(i64::from(h))),
                ),
                ("registered", true.into()),
                ("instance", false.into()),
                ("blueprint", name.as_str().into()),
                ("tmux", backed.into()),
            ],
        );
        if let Some(inside) = inside {
            put(&mut row, [("inside", inside.into())]);
        }
        put(&mut row, [("host", "local".into())]);
        tail_fields(&mut row, &turn, &mut state.rows, s);
        rows.push((key(name, &p.cwd), Json::Object(row)));
    }

    for s in live {
        if assigned_pids.contains(&s.pid) {
            continue;
        }
        // kayıt `null` = kayıtsız; boş olmayan nesne-dışı değer Python'da `.get` hatası
        let rec = match registry.get(&s.name) {
            None | Some(Json::Null) => None,
            Some(v @ Json::Object(_)) => Some(v),
            Some(v) if !v.truthy() => Some(v),
            Some(_) => return Err(err(F, "instance kaydı nesne değil")),
        };
        let field = |k| rec.and_then(|r| r.get(k)).filter(|v| v.truthy()).cloned();
        let model = field("model")
            .or_else(|| s.model.as_deref().filter(|m| !m.is_empty()).map(Json::from))
            .unwrap_or_else(|| "?".into());
        // falsy `blueprint` Python'da olduğu gibi geçer; doğru değerli dize olmayan etiket anahtarı olurdu
        let blueprint = rec
            .filter(|r| r.truthy())
            .and_then(|r| r.get("blueprint"))
            .cloned()
            .unwrap_or_default();
        if blueprint.truthy() && blueprint.as_str().is_none() {
            return Err(err(F, "instance blueprint dize değil"));
        }
        let backed = probe.is_tmux_backed(s.pid);
        let inside = backed.then(|| inside_of(&panes, s)).flatten();
        let history = backed
            .then(|| state.history_size(src.tmux, &s.name, mono))
            .flatten();
        let mut row = Map::new();
        put(
            &mut row,
            [
                ("name", s.name.as_str().into()),
                ("model", model),
                ("cwd", s.cwd.as_str().into()),
                ("cli", s.cli.as_str().into()),
            ],
        );
        process_fields(&mut row, Some(s));
        state_fields(&mut row, &turn, &mut state.rows, Some(s));
        put(
            &mut row,
            [
                (
                    "history_size",
                    history.map_or(Json::Null, |h| Json::Int(i64::from(h))),
                ),
                ("registered", rec.is_some().into()),
                ("instance", rec.is_some().into()),
                ("blueprint", blueprint),
                ("tmux", backed.into()),
            ],
        );
        if let Some(inside) = inside {
            put(&mut row, [("inside", inside.into())]);
        }
        put(
            &mut row,
            [
                ("no_terminal", probe.no_terminal(s.pid).into()),
                ("idle_spin", probe.idle_spin(s.pid, s.cpu).into()),
                ("host", "local".into()),
            ],
        );
        tail_fields(&mut row, &turn, &mut state.rows, Some(s));
        rows.push((key(&s.name, &s.cwd), Json::Object(row)));
    }
    state.rows.retain_live(live);
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut rows: Vec<Json> = rows.into_iter().map(|(_, r)| r).collect();
    attach_labels(src.docs, &mut rows);
    Ok(rows)
}

/// `_find_gnome_terminal_server` (yalnız kendi süreçlerimiz, pid sırasıyla).
///
/// `found`: tarama aynı geçişte baktıysa sonucu ([`Scan::gnome_terminal`]); `None` ise burada ayrıca taranır.
fn gnome_terminal(src: &LocalSources<'_>, found: Option<Option<u32>>, now: f64) -> Json {
    let probe = Probe::new(src.procs).memoized();
    let pid = match found {
        Some(pid) => pid,
        None => ProcFs::new(&src.procs.proc_root, src.procs.uid)
            .own_processes()
            .iter()
            .find(|p| {
                p.cmdline()
                    .iter()
                    .any(|a| a.contains(cops_procscan::discovery::GNOME_TERMINAL_SERVER))
            })
            .map(|p| p.pid()),
    };
    pid.and_then(|pid| {
        let up = (now - probe.started_at(pid)?).round_ties_even() as i64;
        Some(object([
            ("pid", Json::Int(i64::from(pid))),
            ("uptime_seconds", Json::Int(up)),
        ]))
    })
    .unwrap_or_default()
}

/// `str.splitlines()` ayırıcıları (boş parçalar çağıranda elenir).
fn line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r'
            | '\x0b'
            | '\x0c'
            | '\x1c'
            | '\x1d'
            | '\x1e'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

/// `diag_log_tail(500)`.
fn diag_tail(path: &Path) -> Vec<String> {
    let read = || -> std::io::Result<(u64, Vec<u8>)> {
        let mut f = std::fs::File::open(path)?;
        let size = f.seek(SeekFrom::End(0))?;
        f.seek(SeekFrom::Start(size.saturating_sub(DIAG_TAIL_WINDOW)))?;
        let mut raw = Vec::new();
        f.read_to_end(&mut raw)?;
        Ok((size, raw))
    };
    let Ok((size, raw)) = read() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&raw).replace("\r\n", "\n");
    let mut lines: Vec<&str> = text.split(line_break).collect();
    if text.ends_with(line_break) || text.is_empty() {
        lines.pop();
    }
    if size > DIAG_TAIL_WINDOW && !lines.is_empty() {
        lines.remove(0);
    }
    let from = lines.len().saturating_sub(DIAG_TAIL_LINES);
    lines[from..]
        .iter()
        .map(|l| pycompat::strip(l))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Saf (naive) tarih-saat -> karşılaştırılabilir saniye.
fn civil_seconds(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
    // Howard Hinnant `days_from_civil`
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((mo + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86_400 + h * 3600 + mi * 60 + s
}

/// `now` anındaki yerel duvar saati ([`civil_seconds`] tabanında, kesirli).
fn local_wall(now: f64) -> Option<f64> {
    let t = now.floor() as libc::time_t;
    // SAFETY: sıfırlanmış tm; localtime_r yalnız başarıda dolu döner.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return None;
    }
    let secs = civil_seconds(
        i64::from(tm.tm_year) + 1900,
        i64::from(tm.tm_mon) + 1,
        i64::from(tm.tm_mday),
        i64::from(tm.tm_hour),
        i64::from(tm.tm_min),
        i64::from(tm.tm_sec),
    );
    Some(secs as f64 + (now - now.floor()))
}

/// `diaglog`un yazdığı biçim (`YYYY-MM-DDTHH:MM:SS[.ffffff]`). `Ok(None)` = Python da atlar (yılla başlamıyor);
/// başka ISO biçimi `Err` (Python bazılarını kabul eder: tahmin yok).
fn parse_ts(ts: &str) -> Result<Option<f64>, StatusError> {
    let b = ts.as_bytes();
    if b.len() < 4 || !b[..4].iter().all(u8::is_ascii_digit) {
        return Ok(None);
    }
    let unknown = || err("diag", "tanınmayan ts biçimi");
    let shape = b.len() >= 19
        && b[..19].iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T' || *c == b' ',
            13 | 16 => *c == b':',
            _ => c.is_ascii_digit(),
        });
    if !shape {
        return Err(unknown());
    }
    let frac = match &b[19..] {
        [] => 0.0,
        [b'.', rest @ ..] if matches!(rest.len(), 3 | 6) && rest.iter().all(u8::is_ascii_digit) => {
            ts[19..].parse::<f64>().map_err(|_| unknown())?
        }
        _ => return Err(unknown()),
    };
    let n = |a: usize, z: usize| ts[a..z].parse::<i64>().map_err(|_| unknown());
    let (y, mo, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, mi, s) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    // geçersiz tarih: Python `ValueError` -> atlanır
    if y < 1 || d < 1 || d > days || h > 23 || mi > 59 || s > 59 {
        return Ok(None);
    }
    Ok(Some(civil_seconds(y, mo, d, h, mi, s) as f64 + frac))
}

/// `diag_log_recent_fallback_count(15.0)`.
fn recent_fallbacks(path: &Path, now: f64) -> Result<i64, StatusError> {
    let cutoff = local_wall(now).ok_or_else(|| err("diag", "yerel saat"))?
        - FALLBACK_ALERT_WINDOW_MINUTES * 60.0;
    let mut count = 0;
    for line in diag_tail(path) {
        let Ok((entry, _)) = Json::parse_lossy(&line) else {
            continue;
        };
        if entry.get("event").and_then(Json::as_str) != Some("spawn_fallback_used") {
            continue;
        }
        let Some(ts) = entry.get("ts").and_then(Json::as_str) else {
            continue;
        };
        if parse_ts(ts)?.is_some_and(|t| t >= cutoff) {
            count += 1;
        }
    }
    Ok(count)
}

/// `_REF_RE.findall`: `(src|href)="(/assets/[^"]+)"`, baştaki `/` atılmış.
fn referenced_assets(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let hit = ["src=\"", "href=\""]
            .iter()
            .find_map(|p| rest.strip_prefix(p))
            .filter(|v| v.starts_with("/assets/"))
            .and_then(|v| v.find('"').map(|end| (v, end)))
            .filter(|(_, end)| *end > "/assets/".len());
        match hit {
            Some((v, end)) => {
                out.push(v[..end].trim_start_matches('/'));
                at = text.len() - v.len() + end + 1;
            }
            None => at += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    out
}

/// `dist_check.check_dist`.
fn dist_status(dist: &Path) -> Result<Json, StatusError> {
    let build = |missing: Vec<Json>, reason: &str| {
        object([
            ("ok", missing.is_empty().into()),
            ("missing", Json::Array(missing)),
            ("reason", reason.into()),
        ])
    };
    let unreadable = || Ok(build(vec!["index.html".into()], "index.html okunamadı"));
    let Ok(raw) = std::fs::read(dist.join("index.html")) else {
        return unreadable();
    };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return unreadable(); // Python: `UnicodeDecodeError` da okunamadı sayılır (D2a-2)
    };
    let missing: Vec<Json> = referenced_assets(text)
        .into_iter()
        .filter(|r| !dist.join(r).is_file())
        .map(Json::from)
        .collect();
    let reason = if missing.is_empty() {
        ""
    } else {
        "bundle dosyası eksik"
    };
    Ok(build(missing, reason))
}

fn diag(
    src: &LocalSources<'_>,
    live: &[Session],
    gnome: Option<Option<u32>>,
    state: &mut LocalState,
    now: f64,
) -> Result<Json, StatusError> {
    let probe = Probe::new(src.procs).memoized();
    // sayısı bilinmeyen (`Err`) oturum "penceresiz" sayılmaz
    // tek tmux çağrısı (oturum başına `list-clients` süreci açmaz); tmux sorulamazsa hiçbiri penceresiz sayılmaz
    let counts = src.tmux.client_counts().ok();
    let windowless: Vec<Json> = live
        .iter()
        .filter(|s| probe.is_tmux_backed(s.pid))
        .filter(|s| {
            cops_tmux::addressable(&s.name)
                && counts.as_ref().and_then(|m| m.get(&s.name)) == Some(&0)
        })
        .map(|s| s.name.as_str().into())
        .collect();
    let orphans: Vec<Json> = state
        .orphans
        .report(&probe, live, now)
        .into_iter()
        .map(|o| {
            object([
                ("name", o.name.into()),
                ("pid", Json::Int(i64::from(o.pid))),
                ("cli", o.cli.into()),
                ("cpu", Json::Float(o.cpu)),
                ("spinning", o.spinning.into()),
            ])
        })
        .collect();
    let recent = recent_fallbacks(src.diag_log, now)?;
    Ok(object([
        ("orphans", Json::Array(orphans)),
        ("gt", gnome_terminal(src, gnome, now)),
        ("windowless", Json::Array(windowless)),
        ("recent_fallback_count", Json::Int(recent)),
        (
            "fallback_alert",
            (recent >= FALLBACK_ALERT_THRESHOLD).into(),
        ),
        (
            "fallback_alert_window_minutes",
            Json::Float(FALLBACK_ALERT_WINDOW_MINUTES),
        ),
        ("dist", dist_status(src.dist)?),
    ]))
}

/// `scan`: aynı turun `find_sessions` sonucu. `now` = `time.time()`, `mono` = tekdüze saat (sn). Bloklar (tmux alt
/// süreçleri): async bağlamda `spawn_blocking`.
pub fn local_slice(
    src: &LocalSources<'_>,
    scan: &Scan,
    state: &mut LocalState,
    now: f64,
    mono: f64,
) -> Result<Map, StatusError> {
    assert!(
        src.docs.is_read_only(),
        "cops-ep-status: StateDocs salt okuma kipinde değil"
    );
    if scan.diag.proc_root_error.is_some() {
        return Err(err("sessions", "süreç listesi okunamadı"));
    }
    let live = &scan.sessions;
    let (ok, code) = config_status(src.claude_config)?;
    let missing: Vec<Json> = ["wmctrl", "xdotool"]
        .into_iter()
        .filter(|d| which(d, src.path_env).is_none())
        .map(Json::from)
        .collect();
    let fields = [
        ("config_ok", ok.into()),
        ("config_code", code.into()),
        ("config_detail", "".into()),
        (
            "dups",
            Json::Array(duplicates(live).into_iter().map(Json::from).collect()),
        ),
        (
            "sessions",
            Json::Array(session_rows(src, live, state, now, mono)?),
        ),
        ("layout_missing_deps", Json::Array(missing)),
        ("diag", diag(src, live, scan.gnome_terminal, state, now)?),
    ];
    Ok(fields
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect())
}

#[cfg(test)]
mod dist_tests {
    use super::dist_status;

    /// D2a-2: UTF-8 olmayan `index.html` Python'da "okunamadı" (hata değil).
    #[test]
    fn non_utf8_index_is_unreadable_not_an_error() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("index.html"), b"\xff\xfe").unwrap();
        let out = dist_status(d.path()).unwrap();
        assert_eq!(
            out.get("reason").and_then(|r| r.as_str()),
            Some("index.html okunamadı")
        );
        assert_eq!(out.get("ok").and_then(|r| r.as_bool()), Some(false));
    }
}
