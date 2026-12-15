//! `cops steward [-s SID] review [--port N] <alt>` YAZAN alt komutları (Python `commands/steward.py` `cmd_review`): `pool`, `run`, `cancel`,
//! `verify`, `exclude|include`, `approve-all|reject-all`, `approve|reject|undup`, `export`. Hepsi panele TEK POST bırakır (`call_once`: istek
//! gittikten sonra Python'a devir YOK, koşu/onay/dışa aktarma yinelenirdi). Okuyan alt komutlar (`status|history|findings|models|lenses`)
//! ve yerel `usage|window` Python'da kalır.
//!
//! Çıktı biçimleri Python f-dizeleriyle birebir (`str(x)`: yok = `None`). Nesne olmayan/yanlış türlü yanıt alanında Python çöker; Rust
//! `py_str` ile basar (belgeli sapma, `steward_cmd_panelcli` ile aynı). Python'a devir: `--port` alt komuttan SONRA, `=` biçimi,
//! kısaltma, yinelenen seçenek, `-` ile başlayan değer/konumsal, geçersiz seçenek değeri, alt komutsuz çağrı.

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
    let (action, rest) = rest.split_first()?;
    let cmd = match *action {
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
) -> Result<(String, i32), &'static str> {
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
