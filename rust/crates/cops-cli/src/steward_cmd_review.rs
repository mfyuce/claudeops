//! `cops steward [-s SID] review [--port N] <alt>` YAZAN alt komutları (Python `commands/steward.py` `cmd_review`): `pool`, `run`, `cancel`,
//! `verify`, `exclude|include`, `approve-all|reject-all`, `approve|reject|undup`, `export`. Hepsi panele TEK POST bırakır (`call_once`: istek
//! gittikten sonra Python'a devir YOK, koşu/onay/dışa aktarma yinelenirdi). Okuyan alt komutlar (`status|history|findings|models|lenses`)
//! ve yerel `usage|window` Python'da kalır.
//!
//! Çıktı biçimleri Python f-dizeleriyle birebir (`str(x)`: yok = `None`). Nesne olmayan/yanlış türlü yanıt alanında Python çöker; Rust
//! `py_str` ile basar (belgeli sapma, `steward_cmd_panelcli` ile aynı). Python'a devir: `--port` alt komuttan SONRA, `=` biçimi,
//! kısaltma, yinelenen seçenek, `-` ile başlayan değer/konumsal, geçersiz seçenek değeri.
//!
//! YEREL alt komutlar (panele gitmez): `usage [--project P] [--top N]` (`cops_review_core::report::{usage_summary,duration_summary}`,
//! geçmiş `ReviewStore::load_history` salt okur) ve `window [SAAT]` (okuma: `steward_config(sid).review_window_hours`; yazma
//! `steward_cmd_config::run` ile `review_window_hours`). Okunamayan/bozuk belge, ASCII dışı rakam ve Rust'ın yazamadığı yazma
//! Python'a devredilir.

use crate::panel_api;
use crate::steward_cmd_panelcli as pc;
use cops_state::{Json, Map};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub enum Review {
    Pool {
        verb: &'static str,
        project: String,
    },
    Run {
        project: String,
        target: String,
        lens: String,
    },
    Cancel {
        project: String,
    },
    Verify {
        project: String,
        fids: Vec<String>,
    },
    Exclude {
        include: bool,
        target: String,
    },
    Bulk {
        approve: bool,
        project: String,
        severities: Vec<String>,
    },
    Finding {
        action: &'static str,
        fid: String,
    },
    Export {
        project: String,
        kind: String,
    },
    /// Okuyanlar (GET; yinelenmesi zararsız: belirsiz durumda Python'a devir).
    Status,
    History,
    Lenses,
    Models,
    Findings {
        project: String,
        state: String,
    },
    /// Yerel: dosya taraması (`--top` zaten `max(1, int(top or 20))` uygulanmış).
    Usage {
        project: String,
        top: usize,
    },
    /// Yerel: `None` = geçerli değeri göster.
    Window {
        hours: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewArgs {
    pub port: u16,
    pub cmd: Review,
}

/// `args`: `review` SONRASI. `None` = Python'a.
pub fn parse(args: &[&str]) -> Option<ReviewArgs> {
    let (port, rest) = match args {
        ["--port", p, rest @ ..] => (pc::port_of(p)?, rest),
        _ => (pc::DEFAULT_PORT, args),
    };
    let Some((action, rest)) = rest.split_first() else {
        return Some(ReviewArgs {
            port,
            cmd: Review::Status,
        }); // alt komutsuz = status
    };
    let cmd = match *action {
        "status" | "history" | "lenses" | "models" => {
            pc::scan(rest, &[], &[], &[], 0)?;
            match *action {
                "status" => Review::Status,
                "history" => Review::History,
                "lenses" => Review::Lenses,
                _ => Review::Models,
            }
        }
        "usage" => {
            let (v, _, _) = pc::scan(rest, &["--project", "--top"], &[], &[], 0)?;
            let top = match pc::val(&v, &["--top"]) {
                None => 20,
                Some(t) => {
                    // argparse `type=int`: yalnız ASCII rakam (işaret/boşluk/alt çizgi/Unicode rakam Python'a)
                    if t.is_empty() || t.len() > 9 || !t.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    match t.parse::<usize>().ok()? {
                        0 => 20, // `int(top or 20)`
                        n => n,
                    }
                }
            };
            Review::Usage {
                project: pc::val(&v, &["--project"]).unwrap_or_default(),
                top,
            }
        }
        "window" => {
            let (_, _, pos) = pc::scan(rest, &[], &[], &[], 1)?;
            Review::Window {
                hours: pos.into_iter().next(),
            }
        }
        "findings" => {
            let (v, _, _) = pc::scan(rest, &["--project", "--state"], &[], &[], 0)?;
            Review::Findings {
                project: pc::val(&v, &["--project"]).unwrap_or_default(),
                state: pc::val(&v, &["--state"]).unwrap_or_default(),
            }
        }
        "pool" => {
            let (_, _, pos) = pc::scan(rest, &[], &[], &[], 2)?;
            let [verb, project] = <[String; 2]>::try_from(pos).ok()?;
            let verb = match verb.as_str() {
                "add" => "add",
                "rm" => "remove",
                "on" => "enable",
                "off" => "disable",
                "focus" => "focus",
                "unfocus" => "unfocus",
                _ => return None,
            };
            Review::Pool { verb, project }
        }
        "run" => {
            let (v, _, pos) = pc::scan(rest, &["--lens"], &[], &[], 2)?;
            let mut it = pos.into_iter();
            Review::Run {
                project: it.next()?,
                target: it.next().unwrap_or_default(),
                lens: pc::val(&v, &["--lens"]).unwrap_or_default(),
            }
        }
        "cancel" => {
            let (_, _, pos) = pc::scan(rest, &[], &[], &[], 1)?;
            Review::Cancel {
                project: pos.into_iter().next().unwrap_or_default(),
            }
        }
        "verify" => {
            let (v, _, pos) = pc::scan(rest, &["--fid"], &["--fid"], &[], 1)?;
            Review::Verify {
                project: pos.into_iter().next()?,
                fids: v
                    .into_iter()
                    .filter(|(k, _)| k == "--fid")
                    .map(|(_, x)| x)
                    .collect(),
            }
        }
        "exclude" | "include" => {
            let (_, _, pos) = pc::scan(rest, &[], &[], &[], 1)?;
            Review::Exclude {
                include: *action == "include",
                target: pos.into_iter().next()?,
            }
        }
        "approve-all" | "reject-all" => {
            let (v, _, pos) =
                pc::scan(rest, &["--project", "--severity"], &["--severity"], &[], 0)?;
            drop(pos);
            Review::Bulk {
                approve: *action == "approve-all",
                project: pc::val(&v, &["--project"]).unwrap_or_default(),
                severities: v
                    .into_iter()
                    .filter(|(k, _)| k == "--severity")
                    .map(|(_, x)| x)
                    .collect(),
            }
        }
        "approve" | "reject" | "undup" => {
            let (_, _, pos) = pc::scan(rest, &[], &[], &[], 1)?;
            Review::Finding {
                action: match *action {
                    "approve" => "approve",
                    "reject" => "reject",
                    _ => "undup",
                },
                fid: pos.into_iter().next()?,
            }
        }
        "export" => {
            let (v, _, pos) = pc::scan(rest, &["--kind"], &[], &[], 1)?;
            let kind = pc::val(&v, &["--kind"]).unwrap_or_else(|| "todo".into());
            matches!(kind.as_str(), "todo" | "tbd" | "rtodo" | "rtbd").then_some(())?;
            Review::Export {
                project: pos.into_iter().next()?,
                kind,
            }
        }
        _ => return None,
    };
    Some(ReviewArgs { port, cmd })
}

fn s(v: &str) -> Json {
    Json::Str(v.to_string())
}

fn ok_of(res: &Json) -> bool {
    res.get("ok").is_some_and(Json::truthy)
}

fn p(res: &Json, k: &str) -> String {
    pc::py_str(res.get(k))
}

/// `', '.join(res.get(k) or [])` (boşsa çağıran `-` seçer).
fn joined(res: &Json, k: &str) -> Option<String> {
    match res.get(k) {
        Some(Json::Array(a)) if !a.is_empty() => Some(
            a.iter()
                .map(|x| pc::py_str(Some(x)))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => None,
    }
}

/// `len(res.get(k) or [])`.
fn len_of(res: &Json, k: &str) -> usize {
    match res.get(k) {
        Some(Json::Array(a)) => a.len(),
        Some(Json::Object(m)) => m.len(),
        Some(Json::Str(x)) => x.chars().count(),
        _ => 0,
    }
}

/// `Err` yalnız istek HİÇ gitmediyse (Python'a devir).
pub fn run(
    a: &ReviewArgs,
    sid: &str,
    claudeops_dir: &str,
    token_file: &Path,
    token_display: &str,
    now: f64,
) -> Result<(String, i32), &'static str> {
    match &a.cmd {
        Review::Usage { project, top } => return usage(claudeops_dir, sid, project, *top),
        Review::Window { hours } => return window(claudeops_dir, sid, hours.as_deref(), now),
        _ => {}
    }
    if matches!(
        a.cmd,
        Review::Status
            | Review::History
            | Review::Lenses
            | Review::Models
            | Review::Findings { .. }
    ) {
        return read(a, sid, token_file, token_display, now);
    }
    let call = |path: &str, body: Map| pc::post(a.port, path, body, sid, token_file, token_display);
    let obj = |pairs: Vec<(&str, Json)>| {
        let mut m = Map::new();
        for (k, v) in pairs {
            m.insert(k.to_string(), v);
        }
        m
    };
    let fail = |res: &Json| (format!("hata: {}\n", p(res, "error")), 1);
    let ret = |res: &Json, okmsg: String| {
        if ok_of(res) {
            (format!("{okmsg}\n"), 0)
        } else {
            fail(res)
        }
    };
    Ok(match &a.cmd {
        Review::Status
        | Review::History
        | Review::Lenses
        | Review::Models
        | Review::Findings { .. }
        | Review::Usage { .. }
        | Review::Window { .. } => {
            unreachable!("okuyanlar read()de, yerel olanlar run() başında")
        }
        Review::Pool { verb, project } => {
            let res = call(
                "/api/steward/review/pool",
                obj(vec![("action", s(verb)), ("project", s(project))]),
            )?;
            ret(&res, format!("✓ havuz {verb}: {project}"))
        }
        Review::Run {
            project,
            target,
            lens,
        } => {
            let (mut mode, mut model) = (String::new(), String::new());
            if !target.is_empty() {
                let (m, _, rest) = match target.split_once('/') {
                    Some((m, r)) => (m.to_string(), '/', r.to_string()),
                    None => (target.clone(), ' ', String::new()),
                };
                mode = m;
                model = rest;
                if mode.is_empty() || model.is_empty() {
                    return Ok((
                        "hata: hedef <mode>/<model> biçiminde olmalı (ör. evren/glm-4.6)\n".into(),
                        1,
                    ));
                }
            }
            let mut pairs = vec![
                ("project", s(project)),
                ("mode", s(&mode)),
                ("model", s(&model)),
            ];
            if !lens.is_empty() {
                pairs.push(("lens", s(lens)));
            }
            let res = call("/api/steward/review/run", obj(pairs))?;
            ret(&res, format!("✓ başladı: {}", p(&res, "key")))
        }
        Review::Cancel { project } => {
            let res = call(
                "/api/steward/review/cancel",
                obj(vec![("project", s(project))]),
            )?;
            ret(
                &res,
                format!(
                    "iptal edilen: {}",
                    joined(&res, "cancelled").unwrap_or_else(|| "-".into())
                ),
            )
        }
        Review::Verify { project, fids } => {
            let mut pairs = vec![("project", s(project))];
            if !fids.is_empty() {
                pairs.push(("fids", Json::Array(fids.iter().map(|f| s(f)).collect())));
            }
            let res = call("/api/steward/review/verify", obj(pairs))?;
            ret(
                &res,
                format!(
                    "✓ doğrulama gönderildi: {} ({} bulgu, sahip {})",
                    p(&res, "session"),
                    len_of(&res, "findings"),
                    p(&res, "owner")
                ),
            )
        }
        Review::Exclude { include, target } => {
            let res = call(
                "/api/steward/review/exclude",
                obj(vec![
                    ("target", s(target)),
                    ("action", s(if *include { "include" } else { "exclude" })),
                ]),
            )?;
            ret(
                &res,
                format!(
                    "✓ dışlananlar: {}",
                    joined(&res, "excluded").unwrap_or_else(|| "-".into())
                ),
            )
        }
        Review::Bulk {
            approve,
            project,
            severities,
        } => {
            let action = if *approve { "approve" } else { "reject" };
            let res = call(
                "/api/steward/review/bulk",
                obj(vec![
                    ("action", s(action)),
                    ("project", s(project)),
                    (
                        "severities",
                        Json::Array(severities.iter().map(|x| s(x)).collect()),
                    ),
                ]),
            )?;
            ret(
                &res,
                format!(
                    "✓ {} bulgu {action} (atlanan {})",
                    len_of(&res, "done"),
                    len_of(&res, "skipped")
                ),
            )
        }
        Review::Finding { action, fid } => {
            let res = call(
                "/api/steward/review/finding",
                obj(vec![("id", s(fid)), ("action", s(action))]),
            )?;
            ret(&res, format!("✓ {fid}: {}", p(&res, "state")))
        }
        Review::Export { project, kind } => {
            let res = call(
                "/api/steward/review/export",
                obj(vec![("project", s(project)), ("kind", s(kind))]),
            )?;
            ret(
                &res,
                format!(
                    "✓ {}: yazılan {}, zaten vardı {}",
                    p(&res, "file"),
                    len_of(&res, "written"),
                    len_of(&res, "already")
                ),
            )
        }
    })
}

/// Python `f"{x:<N}"` yalnız dize (ya da tam sayı) için; başkası `TypeError` (Python çöker: devir).
fn pad(v: Option<&Json>, n: usize) -> Result<String, &'static str> {
    let t = match v {
        Some(Json::Str(x)) => x.clone(),
        Some(Json::Int(i)) => i.to_string(),
        _ => return Err("alan dize değil: Python çöker"),
    };
    let mut o = t.clone();
    for _ in t.chars().count()..n {
        o.push(' ');
    }
    Ok(o)
}

fn list_of<'a>(res: &'a Json, k: &str) -> Result<&'a [Json], &'static str> {
    match res.get(k) {
        None | Some(Json::Null) => Ok(&[]),
        Some(Json::Array(a)) => Ok(a),
        Some(j) if !j.truthy() => Ok(&[]),
        _ => Err("liste değil"),
    }
}

fn join_strs(v: &[Json]) -> Result<String, &'static str> {
    v.iter()
        .map(|x| match x {
            Json::Str(t) => Ok(t.as_str()),
            _ => Err("join: dize değil"),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|v| v.join(", "))
}

/// Python `_run_dur`.
fn run_dur(v: Option<&Json>) -> Result<String, &'static str> {
    #[allow(clippy::cast_precision_loss)]
    let f = match v {
        Some(Json::Int(i)) => *i as f64,
        Some(Json::Float(f)) if f.is_finite() => *f,
        Some(Json::Bool(_))
        | None
        | Some(Json::Null)
        | Some(Json::Str(_))
        | Some(Json::Array(_))
        | Some(Json::Object(_)) => return Ok("-".into()),
        _ => return Err("saniye türü"),
    };
    if f < 0.0 || f.abs() > 1e12 {
        return if f < 0.0 {
            Ok("-".into())
        } else {
            Err("saniye büyük")
        };
    }
    #[allow(clippy::cast_possible_truncation)]
    let d = f.round_ties_even() as i64;
    Ok(if d < 60 {
        format!("{d}sn")
    } else {
        format!("{}dk", d / 60)
    })
}

/// Python `f"{s[:n]:<w}"` (karakter sayar).
fn lpad(s: &str, w: usize) -> String {
    let t: String = s.chars().take(w - 1).collect();
    format!("{t:<w$}")
}

fn rpad(s: &str, w: usize) -> String {
    format!("{s:>w$}")
}

/// `review usage`: yerel dosya taraması; servise gitmez.
fn usage(
    claudeops_dir: &str,
    sid: &str,
    project: &str,
    top: usize,
) -> Result<(String, i32), &'static str> {
    use cops_review_core::report::{duration_summary, usage_summary};
    use cops_review_core::{ReviewPaths, ReviewStore};
    use cops_state::{StateDir, StateDocs};
    let paths = ReviewPaths::for_sid(Path::new(claudeops_dir), sid).map_err(|_| "kimlik yolu")?;
    let reviews = paths.reviews.to_string_lossy().into_owned();
    let docs = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    let store = ReviewStore::new(std::sync::Arc::new(docs), paths);
    let rows = usage_summary(&reviews, project).map_err(|_| "usage_summary hatası")?;
    let hist = store.load_history().map_err(|_| "geçmiş okunamadı")?;
    let drows = duration_summary(&Json::Object(hist), project);
    let mut out = String::new();
    if !drows.is_empty() {
        out.push_str(
            "SÜRE (tüm sağlayıcılar; son koşular, süresi kayıtlı olmayanlar 'bilinmiyor')\n",
        );
        out.push_str(&format!(
            "{}{}{}{}{}\n",
            lpad("PROJE", 18),
            lpad("HEDEF", 34),
            rpad("KOŞU", 5),
            rpad("SÜRE sn", 9),
            rpad("bilinmiyor", 12)
        ));
        for r in drows.iter().take(top) {
            out.push_str(&format!(
                "{}{}{}{}{}\n",
                lpad(&r.project, 18),
                lpad(&r.target, 34),
                rpad(&r.runs.to_string(), 5),
                rpad(&(r.seconds as i64).to_string(), 9),
                rpad(&r.unknown.to_string(), 12)
            ));
        }
        out.push('\n');
    }
    if rows.is_empty() {
        out.push_str("token kaydı yok (yalnız ucli koşuları --usage-log ile yazar: <ts>.usage.jsonl; agy/copilot token: bilinmiyor; codex yalnız TOPLAM)\n");
        return Ok((out, 0));
    }
    out.push_str(&format!(
        "{}{}{}{}{}{}{}{}{}\n",
        lpad("PROJE", 18),
        lpad("HEDEF", 34),
        rpad("KOŞU", 5),
        rpad("İSTEK", 7),
        rpad("İSTEM tk", 11),
        rpad("CEVAP tk", 10),
        rpad("AKIL tk", 9),
        rpad("TOPLAM tk", 11),
        rpad("SÜRE sn", 9)
    ));
    for r in rows.iter().take(top) {
        let total = if r.total_tokens != 0 {
            r.total_tokens.to_string()
        } else {
            "-".to_string()
        };
        out.push_str(&format!(
            "{}{}{}{}{}{}{}{}{}\n",
            lpad(&r.project, 18),
            lpad(&r.target, 34),
            rpad(&r.runs.to_string(), 5),
            rpad(&r.requests.to_string(), 7),
            rpad(&r.prompt_tokens.to_string(), 11),
            rpad(&r.completion_tokens.to_string(), 10),
            rpad(&r.reasoning_tokens.to_string(), 9),
            rpad(&total, 11),
            rpad(&(r.seconds as i64).to_string(), 9)
        ));
    }
    let runs: i64 = rows.iter().map(|r| r.runs).sum();
    let pt: i64 = rows.iter().map(|r| r.prompt_tokens).sum();
    let ct: i64 = rows.iter().map(|r| r.completion_tokens).sum();
    out.push_str(&format!(
        "toplam: {runs} koşu, {pt} istem token, {ct} cevap token\n"
    ));
    Ok((out, 0))
}

/// `review window [SAAT]`.
fn window(
    claudeops_dir: &str,
    sid: &str,
    hours: Option<&str>,
    now: f64,
) -> Result<(String, i32), &'static str> {
    let Some(h) = hours else {
        let docs =
            cops_state::StateDocs::new(cops_state::StateDir::at(claudeops_dir)).into_read_only();
        let settings = cops_ep_steward::store::settings(&docs).ok_or("settings okunamadı")?;
        let cfg = settings.steward_config(sid).map_err(|_| "kimlik yok")?;
        let Some(Json::Int(h)) = cfg.get("review_window_hours") else {
            return Err("review_window_hours tam sayı değil");
        };
        return Ok((
            format!(
                "review penceresi: {h} saat ({:.1} gün); HEAD değişirse beklenmez\n",
                *h as f64 / 24.0
            ),
            0,
        ));
    };
    if !h.is_ascii() {
        return Err("ASCII dışı rakam: str.isdigit() Unicode");
    }
    let ok = !h.is_empty()
        && h.bytes().all(|b| b.is_ascii_digit())
        && h.trim_start_matches('0').len() <= 4
        && h.parse::<u32>().is_ok_and(|n| (1..=8760).contains(&n));
    if !ok {
        return Ok(("hata: saat 1-8760 arası bir tamsayı olmalı\n".into(), 1));
    }
    crate::steward_cmd_config::run(claudeops_dir, sid, "review_window_hours", Some(h), now)
        .ok_or("config yazımı Rust'ta yapılamadı")
}

fn read(
    a: &ReviewArgs,
    sid: &str,
    token_file: &Path,
    token_display: &str,
    now: f64,
) -> Result<(String, i32), &'static str> {
    let (path, q): (&str, Vec<(&str, &str)>) = match &a.cmd {
        Review::Findings { project, state } => (
            "/api/steward/review/findings",
            [("project", project.as_str()), ("state", state.as_str())]
                .into_iter()
                .chain((sid != "default").then_some(("steward", sid)))
                .filter(|(_, v)| !v.is_empty())
                .collect(),
        ),
        Review::Models => (
            "/api/steward/review/models",
            (sid != "default")
                .then_some(("steward", sid))
                .into_iter()
                .collect(),
        ),
        _ => (
            "/api/steward/review/state",
            (sid != "default")
                .then_some(("steward", sid))
                .into_iter()
                .collect(),
        ),
    };
    let pq = if q.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", cops_loopback::urlencode(&q))
    };
    let res = match panel_api::call(
        a.port,
        token_file,
        token_display,
        "GET",
        &pq,
        None,
        std::time::Duration::from_secs(15),
    )? {
        panel_api::Api::Reply(j @ Json::Object(_)) => j,
        panel_api::Api::Reply(_) => return Err("nesne olmayan yanıt: Python çöker"),
        panel_api::Api::Err(e) => panel_api::err_doc(e),
    };
    if !ok_of(&res) {
        return Ok((format!("hata: {}\n", p(&res, "error")), 1));
    }
    let mut out = String::new();
    match &a.cmd {
        Review::Findings { .. } => {
            let rows = list_of(&res, "findings")?;
            for f in rows {
                if !matches!(f, Json::Object(_)) {
                    return Err("bulgu nesne değil");
                }
                out.push_str(&format!(
                    "{} {} {} {} {}  {}\n",
                    pad(f.get("severity"), 3)?,
                    pad(f.get("state"), 11)?,
                    pad(f.get("project"), 14)?,
                    pad(f.get("ref"), 6)?,
                    pc::py_str(f.get("where")),
                    pc::py_str(f.get("title"))
                ));
            }
            if rows.is_empty() {
                out.push_str("bulgu yok\n");
            }
        }
        Review::Models => {
            for r in list_of(&res, "models")? {
                let rate = match r.get("rate") {
                    Some(Json::Int(i)) => *i as f64,
                    Some(Json::Float(f)) if f.is_finite() && f.abs() < 1e9 => *f,
                    _ => return Err("rate türü"),
                };
                let int = |k: &str| match r.get(k) {
                    Some(Json::Int(i)) => Ok(i.to_string()),
                    _ => Err("sayı türü"),
                };
                #[allow(clippy::cast_possible_truncation)]
                let pct = (100.0 * rate).round_ties_even() as i64;
                out.push_str(&format!(
                    "{}{} {}/{} (%{pct})\n",
                    if r.get("candidate").is_some_and(Json::truthy) {
                        "ADAY "
                    } else {
                        "     "
                    },
                    pad(r.get("target"), 40)?,
                    int("ok")?,
                    int("runs")?
                ));
            }
            let ex = list_of(&res, "excluded")?;
            out.push_str(&format!(
                "dışlanan: {}\n",
                if ex.is_empty() {
                    "-".to_string()
                } else {
                    join_strs(ex)?
                }
            ));
        }
        Review::Lenses => {
            let ext = match res.get("extension") {
                Some(Json::Object(m)) => Json::Object(m.clone()),
                None | Some(Json::Null) => Json::Object(Map::new()),
                Some(j) if !j.truthy() => Json::Object(Map::new()),
                _ => return Err("extension nesne değil"),
            };
            let ext_lenses = list_of(&ext, "lenses")?;
            for ln in list_of(&res, "lenses")? {
                let Json::Str(name) = ln else {
                    return Err("mercek adı dize değil");
                };
                out.push_str(&format!(
                    "{} {}\n",
                    pad(Some(ln), 14)?,
                    if ext_lenses.iter().any(|x| x == &Json::Str(name.clone())) {
                        "eklenti"
                    } else {
                        "yerleşik"
                    }
                ));
            }
            let status = match ext.get("status") {
                None => "?".to_string(),
                v => pc::py_str(v),
            };
            let detail = match ext.get("detail").filter(|d| d.truthy()) {
                Some(Json::Str(d)) => format!(" ({d})"),
                Some(_) => return Err("detail dize değil"),
                None => String::new(),
            };
            out.push_str(&format!("eklenti: {status}{detail}\n"));
        }
        Review::History => {
            let runs = list_of(&res, "runs")?;
            for r in runs {
                if !matches!(r, Json::Object(_)) {
                    return Err("koşu nesne değil");
                }
                #[allow(clippy::cast_precision_loss)]
                let at = match r.get("at") {
                    None | Some(Json::Null) => 0.0,
                    Some(Json::Int(i)) => *i as f64,
                    Some(Json::Float(f)) if f.is_finite() && f.abs() < 1e12 => *f,
                    _ => return Err("at türü"),
                };
                let mut ago_s = crate::steward_cmd::ago(at, now);
                for _ in ago_s.chars().count()..10 {
                    ago_s.push(' ');
                }
                let mut dur = run_dur(r.get("seconds"))?;
                for _ in dur.chars().count()..7 {
                    dur.push(' ');
                }
                let file = match r.get("file").filter(|f| f.truthy()) {
                    Some(f) => pc::py_str(Some(f)),
                    None => String::new(),
                };
                out.push_str(&format!(
                    "{ago_s} {} {dur} {}  {file}\n",
                    pad(r.get("status"), 15)?,
                    pc::py_str(r.get("pair"))
                ));
            }
            if runs.is_empty() {
                out.push_str("çalıştırma kaydı yok\n");
            }
        }
        Review::Status => {
            let tg = list_of(&res, "targets")?;
            let running = list_of(&res, "running")?;
            out.push_str(&format!(
                "reviewer: {}  hedef={}  çalışan={}\n",
                if res.get("enabled").is_some_and(Json::truthy) {
                    "AÇIK"
                } else {
                    "KAPALI"
                },
                tg.len(),
                if running.is_empty() {
                    "-".to_string()
                } else {
                    join_strs(running)?
                }
            ));
            match res.get("slots") {
                Some(Json::Object(sl)) if !sl.is_empty() => {
                    let mut parts = Vec::new();
                    for (m, v) in sl {
                        if !matches!(v, Json::Object(_)) {
                            return Err("yuva nesne değil");
                        }
                        let n = match v.get("slots") {
                            None | Some(Json::Null) => 0,
                            Some(Json::Int(i)) => *i,
                            _ => return Err("slots türü"),
                        };
                        parts.push(if n == 0 {
                            format!("{m}=kapalı (0 yuva)")
                        } else {
                            format!("{m}={}/{}", list_of(v, "running")?.len(), n)
                        });
                    }
                    out.push_str(&format!("  yuva: {}\n", parts.join("  ")));
                }
                None | Some(Json::Null) | Some(Json::Object(_)) => {}
                Some(j) if !j.truthy() => {}
                _ => return Err("slots nesne değil"),
            }
            let pool = list_of(&res, "pool")?;
            for r in pool {
                if !matches!(r, Json::Object(_)) {
                    return Err("havuz satırı nesne değil");
                }
                let done = match r.get("pairs") {
                    Some(Json::Object(pm)) => pm
                        .values()
                        .filter(|p| matches!(p.get("status"), Some(Json::Str(x)) if x == "done"))
                        .count(),
                    None | Some(Json::Null) => 0,
                    Some(j) if !j.truthy() => 0,
                    _ => return Err("pairs nesne değil"),
                };
                let flag = if r.get("complete").is_some_and(Json::truthy) {
                    "tamam".to_string()
                } else {
                    format!("{done}/{}", tg.len())
                };
                out.push_str(&format!(
                    "  {} {} {} {flag}\n",
                    if r.get("enabled").is_some_and(Json::truthy) {
                        "+"
                    } else {
                        "-"
                    },
                    pad(r.get("project"), 16)?,
                    pad(r.get("source"), 7)?
                ));
            }
            if pool.is_empty() {
                out.push_str("havuz boş\n");
            }
        }
        _ => unreachable!(),
    }
    Ok((out, 0))
}
