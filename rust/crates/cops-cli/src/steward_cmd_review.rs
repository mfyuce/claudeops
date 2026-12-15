//! `cops steward [-s SID] review [--port N] <alt>` YAZAN alt komutları (Python `commands/steward.py` `cmd_review`): `pool`, `run`, `cancel`,
//! `verify`, `exclude|include`, `approve-all|reject-all`, `approve|reject|undup`, `export`. Hepsi panele TEK POST bırakır (`call_once`: istek
//! gittikten sonra Python'a devir YOK, koşu/onay/dışa aktarma yinelenirdi). Okuyan alt komutlar (`status|history|findings|models|lenses`)
//! ve yerel `usage|window` Python'da kalır.
//!
//! Çıktı biçimleri Python f-dizeleriyle birebir (`str(x)`: yok = `None`). Nesne olmayan/yanlış türlü yanıt alanında Python çöker; Rust
//! `py_str` ile basar (belgeli sapma, `steward_cmd_panelcli` ile aynı). Python'a devir: `--port` alt komuttan SONRA, `=` biçimi,
//! kısaltma, yinelenen seçenek, `-` ile başlayan değer/konumsal, geçersiz seçenek değeri, alt komutsuz çağrı.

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
    token_file: &Path,
    token_display: &str,
    now: f64,
) -> Result<(String, i32), &'static str> {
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
        | Review::Findings { .. } => {
            unreachable!("okuyanlar read()de")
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
