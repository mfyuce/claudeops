//! `cops steward questions|ideas|log|persona|dry-report` (CLI-2 dilim A; Python `commands/steward.py` `cmd_questions`,
//! `cmd_ideas`, `cmd_log`, `cmd_persona`, `cmd_dry_report`). YALNIZ salt okunur: Rust hiçbir dosya/DB yazmaz.
//!
//! Okuyucular Rust çekirdeğinden gelir (`cops-ep-steward` `lists`/`log`/`store`, `cops-steward-core` `report`/`prompts`);
//! burada yalnız argüman ayrıştırma ve satır biçimleme var.
//!
//! Rust'ta: `steward questions [--all]`, `ideas [--all]`, `log [-n N]` (N 1..=500, ASCII rakam), `persona`,
//! `dry-report [--hours H]` (H = `rakam{1,6}[.rakam{1,6}]`). Değnekçi kimliği YALNIZ `default` (kimlik seçeneği yok).
//!
//! Python'a devir (argv aynen; Rust hiçbir şey yazmadan): `-s/--steward` (çoklu değnekçi), `-h/--help`, kısaltmalar,
//! öteki alt komutlar (yazanlar dahil), `COPS_STEWARD` ya da `CLAUDEOPS_DB_URL` dolu, `settings.json` okunamayan/UTF-8
//! olmayan/bozuk/nesne olmayan, durum belgesi bozuk/eşlenmemiş vekilli/`i64` dışı sayılı/açılamayan DB/zorunlu alanı eksik
//! kayıt, alan türü Python'un biçimlemesinden farklı çıkabilecek kayıt (kimlik/ad/metin dize değil, `options` dizi ya da
//! öğeleri dize değil, `ts` dize değil, `event` dize değil...), 1e12'den büyük zaman damgası, 64 MiB'den büyük günlük,
//! UTF-8 olmayan paketlenmiş persona dosyası.

use crate::steward_cmd_answer as steward_answer;
use crate::steward_cmd_b as steward_b;
use crate::steward_cmd_config as steward_config;
use crate::steward_cmd_e as steward_e;
use crate::steward_cmd_e2 as steward_e2;
use crate::steward_cmd_e3 as steward_e3;
use crate::steward_cmd_idea as steward_idea;
use crate::steward_cmd_ident as steward_ident;
use crate::steward_cmd_import as steward_import;
use crate::steward_cmd_jobs as steward_jobs;
use crate::steward_cmd_owned as steward_owned;
use crate::steward_cmd_panelcli as steward_panelcli;
use crate::steward_cmd_panic as steward_panic;
use crate::steward_cmd_quota as steward_quota;
use crate::steward_cmd_review as steward_review;
use crate::steward_cmd_set as steward_set;
use crate::steward_cmd_toggle as steward_toggle;
use crate::steward_cmd_up as steward_up;
use cops_ep_steward::{lists, log as steward_log, store};
use cops_state::{Json, Map, StateDir, StateDocs};
use cops_steward_core::{prompts, report};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum StewardArgs {
    Questions {
        all: bool,
    },
    Ideas {
        all: bool,
    },
    Log {
        n: usize,
    },
    Persona,
    DryReport {
        hours: f64,
    },
    /// Dilim B: `list`, `projects [--phase X]`, `cards [NAME]`, `quota status`.
    List,
    Projects {
        phase: Option<String>,
    },
    Cards {
        name: Option<String>,
    },
    QuotaStatus,
    /// `config KEY [VALUE]` (VALUE varsa `default` kimlikte YAZAR).
    Config {
        key: String,
        value: Option<String>,
    },
    /// `set NAME [--alan DEĞER]...` (YAZAR: mevcut projenin `projects.json` kaydı).
    Set(Box<steward_set::SetArgs>),
    /// `drop NAME` (YAZAR: kaydı `projects.json`dan çıkarır).
    Drop(String),
    /// `on` | `off` (YAZAR: `enabled`; `off --all` Python'da).
    Toggle(bool),
    /// `panic [on|off|status] [--reason R]` (YAZAR: `steward/PANIC`).
    Panic(steward_panic::PanicArgs),
    /// `ask|stop|shutdown|tick|tour`: panele POST (YAZAR; istek gittikten sonra Python'a devir YOK).
    PanelCli(steward_panelcli::PanelCmd),
    /// `up [--dry-run] [--no-brain]`: `on` + models.tsv `# CLOSED` geri aç + beyin başlat (YAZAR).
    Up(steward_up::UpArgs),
    /// `review [--port N] pool|run|cancel|verify|exclude|include|approve-all|reject-all|approve|reject|undup|export`: panele POST (YAZAR).
    Review(steward_review::ReviewArgs),
    /// `idea TEXT` (YAZAR: `ideas.json`).
    Idea(String),
    /// `fix-answered-by ID... [--to X]` (YAZAR: `questions.json` `answered_by`).
    FixAnsweredBy(steward_answer::FixArgs),
    /// `owned [show|set P S|clear P]` (set/clear YAZAR: `state.json` `owned`).
    Owned(steward_owned::OwnedArgs),
    /// `create|remove|transfer`, `service add|rm` (yerel durum yazar; kimlik seçeneğini KULLANMAZ).
    Ident(steward_ident::IdentArgs),
    /// `import [--phase P] [--cadence N]` (YAZAR: roster'dan toplu kayıt).
    Import(steward_import::ImportArgs),
    /// `quota mode|limit|shutdown|final|poll|budget|day ...` (YAZAR: `steward_quota` ayarı).
    QuotaWrite(steward_quota::QuotaWrite),
    /// Dilim E1: `brain [status]`, `summary [--date D] [--lang L] [--save]`.
    Brain,
    Summary {
        date: Option<String>,
        lang: Option<String>,
        save: bool,
    },
    /// Dilim E2a: `exclude-check`.
    ExcludeCheck,
    /// Dilim E2b/F2: `status [--port N]` (panel portu; varsayılan 8765, uzak host sağlığı için).
    Status {
        port: u16,
    },
    /// `cards [NAME] --refresh [--port N]`: panele yenileme işi bırakır (POST; yalnız 127.0.0.1).
    CardsRefresh {
        name: Option<String>,
        port: u16,
    },
    /// `service [list]`, `jobs [list ...]`, `jobs show ID` (`steward_cmd_jobs`; salt okur, varaka'ya istek YOK).
    Jobs(steward_jobs::JobsArgs),
    /// C8c: `engine [status | <kimlik> [rust|python]]` (motor bayrağı; yazar: yalnız `settings.json` `engine` anahtarı).
    Engine(Vec<String>),
}

/// `mcp_queue.DEFAULT_PORT`.
pub const DEFAULT_PANEL_PORT: u16 = 8765;
/// Python `DRY_REPORT_HOURS`.
const DRY_HOURS: f64 = 72.0;
/// Günlük bundan büyükse Python'a (`cops-steward-core` günlüğü belleğe alır).
const MAX_LOG_BYTES: u64 = 64 * 1024 * 1024;

fn digits(s: &str, max_len: usize) -> bool {
    !s.is_empty() && s.len() <= max_len && s.bytes().all(|b| b.is_ascii_digit())
}

/// `rakam{1,6}` ya da `rakam{1,6}.rakam{1,6}`.
fn plain_hours(s: &str) -> Option<f64> {
    let ok = match s.split_once('.') {
        None => digits(s, 6),
        Some((a, b)) => digits(a, 6) && digits(b, 6),
    };
    if ok {
        s.parse().ok()
    } else {
        None
    }
}

/// `args`: `steward`den SONRAKİ argümanlar. `None` = Python'a.
pub fn parse(args: &[String]) -> Option<StewardArgs> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["questions"] => Some(StewardArgs::Questions { all: false }),
        ["questions", "--all"] => Some(StewardArgs::Questions { all: true }),
        ["ideas"] => Some(StewardArgs::Ideas { all: false }),
        ["ideas", "--all"] => Some(StewardArgs::Ideas { all: true }),
        ["log"] => Some(StewardArgs::Log { n: 50 }),
        ["log", "-n", v] if digits(v, 3) => {
            let n: usize = v.parse().ok()?;
            (1..=500).contains(&n).then_some(StewardArgs::Log { n })
        }
        ["persona"] => Some(StewardArgs::Persona),
        ["dry-report"] => Some(StewardArgs::DryReport { hours: DRY_HOURS }),
        ["dry-report", "--hours", v] => {
            plain_hours(v).map(|hours| StewardArgs::DryReport { hours })
        }
        ["list"] => Some(StewardArgs::List),
        ["projects"] => Some(StewardArgs::Projects { phase: None }),
        ["projects", "--phase", v] if steward_b::PHASES.contains(v) => {
            Some(StewardArgs::Projects {
                phase: Some((*v).to_string()),
            })
        }
        ["cards"] => Some(StewardArgs::Cards { name: None }),
        ["cards", n] if steward_b::valid_name(n) => Some(StewardArgs::Cards {
            name: Some((*n).to_string()),
        }),
        ["cards", rest @ ..] if rest.contains(&"--refresh") => parse_cards_refresh(rest),
        ["quota", "status"] => Some(StewardArgs::QuotaStatus),
        ["config", k] => Some(StewardArgs::Config {
            key: (*k).to_string(),
            value: None,
        }),
        ["config", k, v] => Some(StewardArgs::Config {
            key: (*k).to_string(),
            value: Some((*v).to_string()),
        }),
        ["drop", n] if steward_b::valid_name(n) => Some(StewardArgs::Drop((*n).to_string())),
        ["ask" | "stop" | "shutdown" | "tick" | "tour" | "skip" | "handover" | "restart"
        | "directive", ..]
        | ["brain", "start" | "stop", ..] => steward_panelcli::parse(&a).map(StewardArgs::PanelCli),
        ["review", rest @ ..] => steward_review::parse(rest).map(StewardArgs::Review),
        ["up", rest @ ..] => steward_up::parse(rest).map(StewardArgs::Up),
        ["panic", rest @ ..] => steward_panic::parse(rest).map(StewardArgs::Panic),
        ["on"] => Some(StewardArgs::Toggle(true)),
        ["off"] => Some(StewardArgs::Toggle(false)),
        ["fix-answered-by", rest @ ..] => {
            steward_answer::parse_fix(rest).map(StewardArgs::FixAnsweredBy)
        }
        ["idea", text] => Some(StewardArgs::Idea((*text).to_string())),
        ["owned", rest @ ..] => steward_owned::parse(rest).map(StewardArgs::Owned),
        ["create" | "remove" | "transfer", ..] | ["service", "add" | "rm", ..] => {
            steward_ident::parse(&a).map(StewardArgs::Ident)
        }
        ["import", rest @ ..] => steward_import::parse(rest).map(StewardArgs::Import),
        ["set", rest @ ..] => steward_set::parse(rest).map(|a| StewardArgs::Set(Box::new(a))),
        ["quota", rest @ ..] => steward_quota::parse(rest).map(StewardArgs::QuotaWrite),
        ["brain"] | ["brain", "status"] => Some(StewardArgs::Brain),
        ["exclude-check"] => Some(StewardArgs::ExcludeCheck),
        ["status"] => Some(StewardArgs::Status {
            port: DEFAULT_PANEL_PORT,
        }),
        ["status", "--port", v] if digits(v, 5) => {
            let port: u16 = v.parse().ok().filter(|p| *p != 0)?;
            Some(StewardArgs::Status { port })
        }
        ["summary", rest @ ..] => steward_e::parse_summary(rest)
            .map(|(date, lang, save)| StewardArgs::Summary { date, lang, save }),
        ["service" | "jobs", ..] => steward_jobs::parse(&a).map(StewardArgs::Jobs),
        ["engine", rest @ ..] if rest.len() <= 2 => Some(StewardArgs::Engine(
            rest.iter().map(|x| (*x).to_string()).collect(),
        )),
        _ => None,
    }
}

/// `cards` SONRASI, `--refresh` içeren biçimler (argparse'ın `NAME` isteğe bağlı konumsalı seçeneklerden SONRA gelirse
/// farklı davranabileceğinden ad yalnız ÖNDE kabul edilir): `[NAME] (--refresh | --port N)...` (her seçenek en çok bir kez).
fn parse_cards_refresh(rest: &[&str]) -> Option<StewardArgs> {
    let (name, mut opts) = match rest.first() {
        Some(n) if !n.starts_with('-') => (Some((*n).to_string()), &rest[1..]),
        _ => (None, rest),
    };
    if name.as_deref().is_some_and(|n| !steward_b::valid_name(n)) {
        return None;
    }
    let (mut refresh, mut port) = (false, None);
    while let Some((o, tail)) = opts.split_first() {
        match *o {
            "--refresh" if !refresh => {
                refresh = true;
                opts = tail;
            }
            "--port" if port.is_none() => {
                let (v, tail) = tail.split_first()?;
                if !digits(v, 5) {
                    return None;
                }
                port = Some(v.parse::<u16>().ok().filter(|p| *p != 0)?);
                opts = tail;
            }
            _ => return None,
        }
    }
    refresh.then_some(StewardArgs::CardsRefresh {
        name,
        port: port.unwrap_or(DEFAULT_PANEL_PORT),
    })
}

/// Kimlik seçeneği: `-s SID`, `--steward SID`, `--steward=SID` (yalnız komutun ÖNÜNDE; argparse kısaltmaları, `-sSID`,
/// boş/kısa/rezerve/geçersiz biçimli değer, yinelenen seçenek Python'a). `None` = Python'a. Dönüş: (komut, açık kimlik).
pub fn parse_sid(args: &[String]) -> Option<(StewardArgs, Option<String>)> {
    let token_ok = |v: &str| cops_state::steward_settings::valid_steward_id(v);
    // alt komutsuz `steward -s SID` = Python `run()` = `status` (varsayılan port)
    let bare = || StewardArgs::Status {
        port: DEFAULT_PANEL_PORT,
    };
    match args {
        [f, v] if (f == "-s" || f == "--steward") && token_ok(v) => Some((bare(), Some(v.clone()))),
        [f] if f.starts_with("--steward=") && token_ok(&f["--steward=".len()..]) => {
            Some((bare(), Some(f["--steward=".len()..].to_string())))
        }
        [f, v, rest @ ..] if (f == "-s" || f == "--steward") && token_ok(v) => {
            parse(rest).map(|a| (a, Some(v.clone())))
        }
        [f, rest @ ..] if f.starts_with("--steward=") && token_ok(&f["--steward=".len()..]) => {
            parse(rest).map(|a| (a, Some(f["--steward=".len()..].to_string())))
        }
        _ => parse(args).map(|a| (a, None)),
    }
}

/// Python `_ago`.
pub(crate) fn ago(ts: f64, now: f64) -> String {
    if ts == 0.0 {
        return "-".into();
    }
    #[allow(clippy::cast_possible_truncation)]
    let d = ((now - ts) as i64).max(0);
    if d >= 86400 {
        format!("{}g", d / 86400)
    } else if d >= 3600 {
        format!("{}s", d / 3600)
    } else if d >= 60 {
        format!("{}dk", d / 60)
    } else {
        format!("{d}sn")
    }
}

/// `created_at` gibi zaman damgası: yalnız makul büyüklükte `Int`/`Float` (bool, büyük, sonlu olmayan = devir).
fn stamp(v: Option<&Json>) -> Option<f64> {
    #[allow(clippy::cast_precision_loss)]
    let f = match v? {
        Json::Int(i) => *i as f64,
        Json::Float(f) if f.is_finite() => *f,
        _ => return None,
    };
    (f.abs() <= 1e12).then_some(f)
}

fn text<'a>(row: &'a Map, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Json::as_str)
}

/// `x or '-'`: yanlış-benzeri her değer `-`, doğru-benzeri dize kendisi, başka tür devir.
fn or_dash(v: Option<&Json>) -> Option<String> {
    match v {
        None => Some("-".into()),
        Some(j) if !j.truthy() => Some("-".into()),
        Some(Json::Str(s)) => Some(s.clone()),
        Some(_) => None,
    }
}

/// `{s:<w}` (Python genişliği kod noktası sayar).
pub(crate) fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    format!("{s}{}", " ".repeat(w.saturating_sub(n)))
}

fn rows_of(j: Json, key: &str) -> Option<Vec<Map>> {
    let Json::Object(mut m) = j else { return None };
    let Some(Json::Array(a)) = m.shift_remove(key) else {
        return None;
    };
    a.into_iter()
        .map(|r| match r {
            Json::Object(o) => Some(o),
            _ => None,
        })
        .collect()
}

fn questions_text(rows: &[Map], now: f64) -> Option<String> {
    if rows.is_empty() {
        return Some("soru yok\n".into());
    }
    let mut out = String::new();
    for q in rows {
        let status = text(q, "status")?;
        let delivered = q.get("delivered_at").is_some_and(Json::truthy);
        let mark = if status == "open" {
            "?"
        } else if delivered {
            "✓"
        } else {
            "…"
        };
        let pending = if status == "open" || delivered {
            ""
        } else {
            "  [teslim bekliyor]"
        };
        let created = stamp(q.get("created_at"))?;
        out.push_str(&format!(
            "{mark} [{}] {} ({}): {}{pending}\n",
            text(q, "id")?,
            or_dash(q.get("project"))?,
            ago(created, now),
            text(q, "text")?,
        ));
        if q.get("options").is_some_and(Json::truthy) {
            let Some(Json::Array(opts)) = q.get("options") else {
                return None;
            };
            let mut parts = Vec::new();
            for (i, o) in opts.iter().enumerate() {
                parts.push(format!("{}) {}", i + 1, o.as_str()?));
            }
            out.push_str(&format!("    {}\n", parts.join("  ")));
        }
        if let Some(a) = q.get("answer").filter(|a| a.truthy()) {
            out.push_str(&format!("    → {}\n", a.as_str()?));
        }
    }
    Some(out)
}

fn ideas_text(rows: &[Map]) -> Option<String> {
    if rows.is_empty() {
        return Some("fikir yok\n".into());
    }
    let mut out = String::new();
    for i in rows {
        let body: String = text(i, "text")?.chars().take(140).collect();
        out.push_str(&format!(
            "[{}] {} {} {body}",
            text(i, "id")?,
            pad(text(i, "status")?, 7),
            pad(&or_dash(i.get("project"))?, 16),
        ));
        if let Some(r) = i.get("reason").filter(|r| r.truthy()) {
            out.push_str(&format!("  (neden: {})", r.as_str()?));
        }
        out.push('\n');
    }
    Some(out)
}

fn log_text(entries: &[Json]) -> Option<String> {
    let mut out = String::new();
    for e in entries {
        let Json::Object(m) = e else { return None };
        let ts = match m.get("ts") {
            None => "None",
            Some(Json::Str(s)) => s.as_str(),
            Some(_) => return None,
        };
        let ev = text(m, "event")?;
        let mut rest = m.clone();
        rest.shift_remove("ts");
        rest.shift_remove("event");
        out.push_str(&format!(
            "{ts}  {} {}\n",
            pad(ev, 16),
            Json::Object(rest).to_compact()
        ));
    }
    Some(out)
}

/// Python metin kipi: `\r\n` ve tek `\r` -> `\n`.
fn universal_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// `log.jsonl[.1]` ham bayt; yok/okunamaz = `None` (Python `OSError` -> atla); çok büyük = `Err`.
fn read_log(path: &Path) -> Result<Option<Vec<u8>>, &'static str> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() > MAX_LOG_BYTES => Err("günlük çok büyük"),
        Ok(m) if m.is_file() => Ok(std::fs::read(path).ok()),
        _ => Ok(None),
    }
}

/// [`run_sid`] kimliksiz (`default`).
pub fn run(
    a: &StewardArgs,
    claudeops_dir: &str,
    bundled_persona: &dyn Fn() -> Option<PathBuf>,
    brain_running: &dyn Fn(&str) -> Option<bool>,
    now: f64,
) -> Result<(String, i32), &'static str> {
    run_sid(a, None, claudeops_dir, bundled_persona, brain_running, now)
}

/// `sid`: açık `-s/--steward` değeri (`None` = default). Geçersiz ya da ayarda tanımlı olmayan kimlikte Python'un hata
/// metnini/çıkış kodunu kendisi vermesi için `Err` (`list` kimliği hiç kullanmaz: Python da doğrulamaz).
/// `Err` = Python'a devret. `bundled_persona`: Python `steward.BUNDLED_PERSONA` yolu (yalnız override boşsa çağrılır; `None` = devir). `now`: epoch saniye.
pub fn run_sid(
    a: &StewardArgs,
    sid: Option<&str>,
    claudeops_dir: &str,
    bundled_persona: &dyn Fn() -> Option<PathBuf>,
    brain_running: &dyn Fn(&str) -> Option<bool>,
    now: f64,
) -> Result<(String, i32), &'static str> {
    if let StewardArgs::Engine(rest) = a {
        let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
        return Ok(cops_steward_engine::engine::cli(
            Path::new(claudeops_dir),
            &rest,
        ));
    }
    if std::env::var_os("COPS_STEWARD").is_some_and(|v| !v.is_empty()) {
        return Err("COPS_STEWARD dolu");
    }
    if std::env::var_os("CLAUDEOPS_DB_URL").is_some_and(|v| !v.is_empty()) {
        return Err("CLAUDEOPS_DB_URL dolu");
    }
    if let StewardArgs::Ident(i) = a {
        // Python `resolve_sid` bu eylemlerde kimliği hiç doğrulamaz/kullanmaz
        return steward_ident::run(claudeops_dir, i, brain_running, now)
            .ok_or("create/remove/transfer/service: Rust'ın yazamadığı durum");
    }
    let docs = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    let sid = sid.unwrap_or("default");
    if sid == "default" && matches!(a, StewardArgs::ExcludeCheck) {
        return steward_e2::exclude_check(&docs, "default");
    }
    let settings = store::settings(&docs).ok_or("settings.json okunamadı/bozuk")?;
    // `service list` kimlik kullanmaz (Python da doğrulamaz)
    let id_free = matches!(
        a,
        StewardArgs::List | StewardArgs::Jobs(steward_jobs::JobsArgs::ServiceList)
    );
    if !id_free {
        // `resolve_sid`: geçersiz/ayarda olmayan kimlikte Python hata metnini ve çıkış kodunu kendisi verir
        if !cops_state::steward_settings::valid_steward_id(sid)
            || !settings.steward_ids().iter().any(|s| s == sid)
        {
            return Err("geçersiz ya da ayarda tanımlı olmayan değnekçi kimliği");
        }
    }
    if matches!(a, StewardArgs::ExcludeCheck) {
        return steward_e2::exclude_check(&docs, sid);
    }
    let docs_ref = &docs;
    let other = |r: Option<(String, i32)>| r.ok_or("dilim B: Rust'ın biçimlemediği belge/alan");
    match a {
        StewardArgs::List => return other(steward_b::list(docs_ref, &settings).map(|t| (t, 0))),
        StewardArgs::Projects { phase } => {
            return other(steward_b::projects(docs_ref, sid, phase.as_deref(), now).map(|t| (t, 0)))
        }
        StewardArgs::Cards { name } => {
            return other(steward_b::cards(docs_ref, sid, name.as_deref(), now))
        }
        StewardArgs::QuotaStatus => {
            return other(steward_b::quota_status(docs_ref, &settings, now).map(|t| (t, 0)))
        }
        StewardArgs::Config { key, value } => {
            return other(steward_config::run(
                claudeops_dir,
                sid,
                key,
                value.as_deref(),
                now,
            ));
        }
        StewardArgs::Import(a) => return other(steward_import::run(claudeops_dir, sid, a, now)),
        StewardArgs::Owned(o) => return other(steward_owned::run(claudeops_dir, sid, o, now)),
        StewardArgs::Idea(t) => return other(steward_idea::run(claudeops_dir, sid, t)),
        StewardArgs::FixAnsweredBy(f) => {
            return other(steward_answer::run_fix(claudeops_dir, sid, f))
        }
        StewardArgs::PanelCli(c) => {
            let token_file = PathBuf::from(crate::pyenv::join(claudeops_dir, "web.token"));
            return steward_panelcli::run(c, sid, &token_file, &token_file.to_string_lossy());
        }
        StewardArgs::Review(r) => {
            let token_file = PathBuf::from(crate::pyenv::join(claudeops_dir, "web.token"));
            return steward_review::run(
                r,
                sid,
                claudeops_dir,
                &token_file,
                &token_file.to_string_lossy(),
                now,
            );
        }
        StewardArgs::Up(u) => {
            let token_file = PathBuf::from(crate::pyenv::join(claudeops_dir, "web.token"));
            return steward_up::run(
                claudeops_dir,
                sid,
                u,
                now,
                &token_file,
                &token_file.to_string_lossy(),
            );
        }
        StewardArgs::Panic(p) => return other(steward_panic::run(claudeops_dir, p, now)),
        StewardArgs::Toggle(on) => return other(steward_toggle::run(claudeops_dir, sid, *on, now)),
        StewardArgs::Drop(n) => {
            return other(steward_set::drop_project(claudeops_dir, sid, n, now))
        }
        StewardArgs::Set(a) => return other(steward_set::run(claudeops_dir, sid, a, now)),
        StewardArgs::QuotaWrite(w) => {
            return other(steward_quota::run(claudeops_dir, w, now).map(|t| (t, 0)))
        }
        StewardArgs::Status { port } => {
            // Python `mcp_queue.TOKEN_FILE` = `CLAUDEOPS_DIR/web.token`
            let token_file = Path::new(claudeops_dir).join("web.token");
            let fetch = |pq: &str| steward_e3::panel_fetch(*port, &token_file, pq);
            return steward_e3::status(docs_ref, &settings, sid, bundled_persona, now, &fetch)
                .map(|t| (t, 0));
        }
        StewardArgs::CardsRefresh { name, port } => {
            let token_file = PathBuf::from(crate::pyenv::join(claudeops_dir, "web.token"));
            return crate::steward_cmd_cards::run(
                *port,
                name.as_deref(),
                sid,
                &token_file,
                &token_file.to_string_lossy(),
            );
        }
        StewardArgs::Jobs(steward_jobs::JobsArgs::Ack { id, service }) => {
            return steward_jobs::run_ack(claudeops_dir, sid, id, service)
        }
        StewardArgs::Jobs(j) => return steward_jobs::run(j, docs_ref, sid, now),
        StewardArgs::Brain => {
            return other(steward_e::brain_status(&settings, sid, brain_running).map(|t| (t, 0)))
        }
        StewardArgs::Summary { date, lang, save } => {
            let today;
            let date = match date {
                Some(d) => d.as_str(),
                None => {
                    today = cops_steward_core::pyc::localtime(now)
                        .format("%Y-%m-%d")
                        .to_string();
                    &today
                }
            };
            return other(
                steward_e::summary(&docs, &settings, sid, date, lang.as_deref()).and_then(|t| {
                    if *save {
                        let tail = steward_e::save_daily(&docs, sid, date, &t)?;
                        Some((t + &tail, 0))
                    } else {
                        Some((t, 0))
                    }
                }),
            );
        }
        _ => {}
    }
    run_a(a, &docs, &settings, sid, bundled_persona, now).map(|t| (t, 0))
}

fn run_a(
    a: &StewardArgs,
    docs: &StateDocs,
    settings: &cops_state::settings::Settings,
    sid: &str,
    bundled_persona: &dyn Fn() -> Option<PathBuf>,
    now: f64,
) -> Result<String, &'static str> {
    match a {
        StewardArgs::List
        | StewardArgs::Projects { .. }
        | StewardArgs::Cards { .. }
        | StewardArgs::QuotaStatus
        | StewardArgs::QuotaWrite(_)
        | StewardArgs::Set(_)
        | StewardArgs::Drop(_)
        | StewardArgs::Toggle(_)
        | StewardArgs::Panic(_)
        | StewardArgs::PanelCli(_)
        | StewardArgs::Up(_)
        | StewardArgs::Review(_)
        | StewardArgs::Idea(_)
        | StewardArgs::FixAnsweredBy(_)
        | StewardArgs::Owned(_)
        | StewardArgs::Ident(_)
        | StewardArgs::Import(_)
        | StewardArgs::Config { .. } => Err("dilim B"),
        StewardArgs::Brain | StewardArgs::Summary { .. } => Err("dilim E1"),
        StewardArgs::ExcludeCheck => Err("dilim E2a"),
        StewardArgs::Status { .. } => Err("dilim E2b"),
        StewardArgs::CardsRefresh { .. } => Err("cards --refresh"),
        StewardArgs::Jobs(_) => Err("steward_cmd_jobs"),
        StewardArgs::Engine(_) => Err("engine"),
        StewardArgs::Questions { all } => {
            let q = format!("status={}&steward={sid}", if *all { "all" } else { "open" });
            let j = lists::questions(docs, &q).ok_or("soru belgesi Rust'ın okuyamadığı durumda")?;
            let rows = rows_of(j, "questions").ok_or("soru listesi biçimi")?;
            questions_text(&rows, now).ok_or("soru alanı Rust'ın biçimlemediği türde")
        }
        StewardArgs::Ideas { all } => {
            let q = format!("status={}&steward={sid}", if *all { "all" } else { "new" });
            let j = lists::ideas(docs, &q).ok_or("fikir belgesi Rust'ın okuyamadığı durumda")?;
            let rows = rows_of(j, "ideas").ok_or("fikir listesi biçimi")?;
            ideas_text(&rows).ok_or("fikir alanı Rust'ın biçimlemediği türde")
        }
        StewardArgs::Log { n } => {
            let j = steward_log::answer(docs, &format!("n={n}&steward={sid}"))
                .ok_or("günlük Rust'ın okuyamadığı durumda")?;
            let Json::Object(mut m) = j else {
                return Err("günlük biçimi");
            };
            let Some(Json::Array(entries)) = m.shift_remove("entries") else {
                return Err("günlük biçimi");
            };
            log_text(&entries).ok_or("günlük alanı Rust'ın biçimlemediği türde")
        }
        StewardArgs::Persona => {
            // `str(load_settings().get("steward_persona_text") or "")`
            let shared = match settings.get("steward_persona_text") {
                None => String::new(),
                Some(Json::Str(s)) => s.clone(),
                Some(v) if !v.truthy() => String::new(),
                Some(_) => return Err("metin olmayan steward_persona_text"),
            };
            // `sid == "default"` ? paylaşılan : `steward_config(sid).persona_text or shared`
            let shared = if sid == "default" {
                shared
            } else {
                let own_raw = settings
                    .get("stewards")
                    .and_then(|s| s.get(sid))
                    .and_then(|b| b.as_object())
                    .and_then(|b| b.get("persona_text"));
                if own_raw.is_some_and(|v| !matches!(v, Json::Str(_))) {
                    return Err("metin olmayan stewards.<sid>.persona_text");
                }
                let cfg = settings
                    .steward_config(sid)
                    .map_err(|_| "değnekçi yapılandırması")?;
                match cfg.str_of("persona_text") {
                    "" => shared,
                    own => own.to_string(),
                }
            };
            let bundled_ok = std::cell::Cell::new(true);
            let out = prompts::persona_text(&shared, &|| {
                let Some(path) = bundled_persona() else {
                    bundled_ok.set(false);
                    return None;
                };
                match std::fs::read(path) {
                    Ok(b) => match String::from_utf8(b) {
                        Ok(s) => Some(universal_newlines(&s)),
                        Err(_) => {
                            bundled_ok.set(false);
                            None
                        }
                    },
                    Err(_) => None, // OSError -> ""
                }
            });
            if !bundled_ok.get() {
                return Err("paketlenmiş persona çözülemedi ya da UTF-8 değil");
            }
            Ok(format!("{out}\n"))
        }
        StewardArgs::DryReport { hours } => {
            let root = store::root(docs, sid);
            let rotated = read_log(&root.join("log.jsonl.1"))?;
            let current = read_log(&root.join("log.jsonl"))?;
            let rep = report::dry_report(&[rotated.as_deref(), current.as_deref()], *hours, now);
            let cfg = settings
                .steward_config(sid)
                .map_err(|_| "değnekçi yapılandırması")?;
            report::dry_report_text(&rep, *hours, cfg.str_of("lang")).map_err(|_| "rapor değeri")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Option<StewardArgs> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn accepted_forms() {
        assert_eq!(
            p(&["questions"]),
            Some(StewardArgs::Questions { all: false })
        );
        assert_eq!(
            p(&["questions", "--all"]),
            Some(StewardArgs::Questions { all: true })
        );
        assert_eq!(
            p(&["ideas", "--all"]),
            Some(StewardArgs::Ideas { all: true })
        );
        assert_eq!(p(&["log"]), Some(StewardArgs::Log { n: 50 }));
        assert_eq!(p(&["log", "-n", "007"]), Some(StewardArgs::Log { n: 7 }));
        assert_eq!(p(&["persona"]), Some(StewardArgs::Persona));
        assert_eq!(p(&["engine"]), Some(StewardArgs::Engine(vec![])));
        assert_eq!(
            p(&["engine", "iso", "rust"]),
            Some(StewardArgs::Engine(vec!["iso".into(), "rust".into()]))
        );
        assert_eq!(p(&["engine", "a", "b", "c"]), None);
        assert_eq!(
            p(&["dry-report"]),
            Some(StewardArgs::DryReport { hours: 72.0 })
        );
        assert_eq!(
            p(&["dry-report", "--hours", "0.5"]),
            Some(StewardArgs::DryReport { hours: 0.5 })
        );
        assert_eq!(p(&["exclude-check"]), Some(StewardArgs::ExcludeCheck));
        assert_eq!(p(&["status"]), Some(StewardArgs::Status { port: 8765 }));
        assert_eq!(
            p(&["status", "--port", "0080"]),
            Some(StewardArgs::Status { port: 80 })
        );
    }

    #[test]
    fn everything_else_is_delegated() {
        for a in [
            &[][..],
            &["-s", "iso", "questions"],
            &["--steward", "iso", "log"],
            &["questions", "--al"],
            &["questions", "--all", "x"],
            &["questions", "-h"],
            &["log", "-n"],
            &["log", "-n", "0"],
            &["log", "-n", "501"],
            &["log", "-n", "-3"],
            &["log", "-n", "+3"],
            &["log", "-n", "5_0"],
            &["log", "-n5"],
            &["log", "-n", "٣"],
            &["log", "--n", "3"],
            &["dry-report", "--hours", "1e3"],
            &["dry-report", "--hours", "-1"],
            &["dry-report", "--hours", ".5"],
            &["dry-report", "--hours", "5."],
            &["dry-report", "--hours=5"],
            &["dry-report", "--hours", "1234567"],
            &["dry-report", "--hour", "5"],
            &["persona", "x"],
            &["answer", "q1", "x"],
            &["status", "x"],
            &["status", "--all"],
            &["status", "-s", "iso"],
            &["status", "--port", "0"],
            &["status", "--port", "65536"],
            &["status", "--port", "-1"],
            &["status", "--port", "+80"],
            &["status", "--port=80"],
            &["status", "--port"],
            &["status", "--por", "80"],
            &["status", "--port", "80", "x"],
            &["-s", "iso", "status"],
            &["summary", "--save", "--save"],
            &["summary", "--date", "2026-02-30"],
            &["brain", "--port", "1"],
            &["brain", "st"],
            &["exclude-check", "x"],
            &["exclude-check", "--all"],
            &["directive"],
        ] {
            assert_eq!(p(a), None, "{a:?}");
        }
    }

    #[test]
    fn ago_units() {
        assert_eq!(ago(0.0, 1e9), "-");
        assert_eq!(ago(1e9 - 5.0, 1e9), "5sn");
        assert_eq!(ago(1e9 - 90.0, 1e9), "1dk");
        assert_eq!(ago(1e9 - 7300.0, 1e9), "2s");
        assert_eq!(ago(1e9 - 200_000.0, 1e9), "2g");
        assert_eq!(ago(2e9, 1e9), "0sn");
    }

    #[test]
    fn padding_counts_code_points() {
        assert_eq!(pad("şş", 4), "şş  ");
        assert_eq!(pad("abcdefgh", 4), "abcdefgh");
    }
}

#[cfg(test)]
mod engine_tests {
    use super::*;

    /// `cops steward engine`: Python'a devir YOK (Err dönmez); `rust` bayrağı yazma uçları sunulana dek reddedilir (R1-04).
    #[test]
    fn engine_cli_runs_without_python() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("settings.json"),
            r#"{"steward": {"enabled": true}}"#,
        )
        .unwrap();
        let dir = tmp.path().to_str().unwrap();
        let none = || None;
        let nobrain = |_: &str| None;
        let run = |args: &[&str]| {
            let a = StewardArgs::Engine(args.iter().map(|x| (*x).to_string()).collect());
            run_sid(&a, None, dir, &none, &nobrain, 0.0).unwrap()
        };
        let (t, c) = run(&["status"]);
        assert_eq!(c, 0, "{t}");
        assert!(t.contains("default") && t.contains("python"), "{t}");
        let (t, c) = run(&["default", "rust"]);
        assert_eq!(c, 1, "{t}");
        assert!(t.contains("devir yapılmadı"), "{t}");
        let v: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(tmp.path().join("settings.json")).unwrap(),
        )
        .unwrap();
        assert!(v["steward"].get("engine").is_none(), "{v}");
        assert_eq!(v["steward"]["enabled"], true);
    }
}
