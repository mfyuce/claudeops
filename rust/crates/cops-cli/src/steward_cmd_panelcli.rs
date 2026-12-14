//! `cops steward [-s SID] ask|stop|shutdown|tick|tour` (Python `commands/steward.py` `cmd_ask`, `cmd_stop`, `cmd_shutdown`,
//! `cmd_api` tick/tour): panele POST bırakan ince istemciler (yalnız 127.0.0.1; token YALNIZ `web.token` dosyasından).
//! Bu uçlar YAZAR (soru açar, oturum durdurur, kapatma başlatır): istek GİTTİKTEN sonra belirsiz durum Python'a DEVREDİLMEZ
//! (yinelenen soru/durdurma olurdu); `panel_api::call_once` bunu `hata:` metniyle bildirir. Devir yalnız istek hiç gitmemişse.
//!
//! Python'a devir: `=` biçimli/kısaltılmış/yinelenen seçenek, `-` ile başlayan değer/metin, birden çok konumsal, geçersiz port.

use crate::panel_api::{self, Api};
use cops_state::{pycompat, Json, Map};
use std::path::Path;
use std::time::Duration;

pub const DEFAULT_PORT: u16 = 8765;

#[derive(Debug, Clone, PartialEq)]
pub enum PanelCmd {
    Ask {
        text: String,
        project: String,
        options: Vec<String>,
        port: u16,
    },
    Stop {
        name: String,
        reason: String,
        force: bool,
        port: u16,
    },
    Shutdown {
        status: bool,
        keep: String,
        only: String,
        port: u16,
    },
    Tick {
        port: u16,
    },
    Tour {
        port: u16,
    },
    /// `skip NAME` / `handover NAME` (`handover` = true).
    SkipHandover {
        handover: bool,
        name: String,
        reason: String,
        port: u16,
    },
    Restart {
        name: String,
        text: String,
        model: String,
        effort: String,
        reason: String,
        force: bool,
        port: u16,
    },
    /// `brain start|stop`.
    Brain {
        action: String,
        port: u16,
    },
}

fn port_of(v: &str) -> Option<u16> {
    (!v.is_empty() && v.len() <= 5 && v.bytes().all(|b| b.is_ascii_digit()))
        .then(|| v.parse::<u16>().ok().filter(|p| *p != 0))?
}

/// Ortak ayrıştırıcı: `value_opts` değer alan seçenekler (yinelenebilir olanlar `repeat`te), `flags` bayraklar,
/// `positional` en çok bu kadar konumsal. Dönüş: (seçenek değerleri, bayraklar, konumsallar).
type Parsed = (Vec<(String, String)>, Vec<String>, Vec<String>);
fn scan(
    args: &[&str],
    value_opts: &[&str],
    repeat: &[&str],
    flags: &[&str],
    max_pos: usize,
) -> Option<Parsed> {
    let (mut vals, mut fl, mut pos): Parsed = (Vec::new(), Vec::new(), Vec::new());
    let mut rest = args;
    let mut gap = false; // argparse: konumsallar bitişik değilse ikincisi "unrecognized" olur
    while let Some((a, tail)) = rest.split_first() {
        if !a.starts_with('-') && !value_opts.contains(a) && !pos.is_empty() && gap {
            return None;
        }
        if (value_opts.contains(a) || flags.contains(a)) && !pos.is_empty() {
            gap = true;
        }
        if value_opts.contains(a) {
            let (v, tail) = tail.split_first()?;
            if v.starts_with('-') || (!repeat.contains(a) && vals.iter().any(|(k, _)| k == a)) {
                return None;
            }
            vals.push(((*a).to_string(), (*v).to_string()));
            rest = tail;
        } else if flags.contains(a) {
            if fl.iter().any(|f| f == a) {
                return None;
            }
            fl.push((*a).to_string());
            rest = tail;
        } else if a.starts_with('-') {
            return None;
        } else {
            pos.push((*a).to_string());
            if pos.len() > max_pos {
                return None;
            }
            rest = tail;
        }
    }
    Some((vals, fl, pos))
}

fn val(vals: &[(String, String)], keys: &[&str]) -> Option<String> {
    vals.iter()
        .find(|(k, _)| keys.contains(&k.as_str()))
        .map(|(_, v)| v.clone())
}

/// `args`: komut adı DAHİL. `None` = Python'a.
pub fn parse(args: &[&str]) -> Option<PanelCmd> {
    let (cmd, rest) = args.split_first()?;
    match *cmd {
        "ask" => {
            let (v, _, pos) = scan(
                rest,
                &["-p", "--project", "-o", "--option", "--port"],
                &["-o", "--option"],
                &[],
                1,
            )?;
            // `-p` ile `--project` aynı hedef: ikisi birden yinelenen sayılır (Python son değeri alır; devret)
            if v.iter()
                .filter(|(k, _)| k == "-p" || k == "--project")
                .count()
                > 1
            {
                return None;
            }
            Some(PanelCmd::Ask {
                text: pos.into_iter().next()?,
                project: val(&v, &["-p", "--project"]).unwrap_or_default(),
                options: v
                    .iter()
                    .filter(|(k, _)| k == "-o" || k == "--option")
                    .map(|(_, x)| x.clone())
                    .collect(),
                port: match val(&v, &["--port"]) {
                    Some(p) => port_of(&p)?,
                    None => DEFAULT_PORT,
                },
            })
        }
        "stop" => {
            let (v, f, pos) = scan(rest, &["--reason", "--port"], &[], &["--force"], 1)?;
            Some(PanelCmd::Stop {
                name: pos.into_iter().next()?,
                reason: val(&v, &["--reason"]).unwrap_or_default(),
                force: !f.is_empty(),
                port: match val(&v, &["--port"]) {
                    Some(p) => port_of(&p)?,
                    None => DEFAULT_PORT,
                },
            })
        }
        "shutdown" => {
            let (v, f, _) = scan(rest, &["--keep", "--only", "--port"], &[], &["--status"], 0)?;
            Some(PanelCmd::Shutdown {
                status: !f.is_empty(),
                keep: val(&v, &["--keep"]).unwrap_or_default(),
                only: val(&v, &["--only"]).unwrap_or_default(),
                port: match val(&v, &["--port"]) {
                    Some(p) => port_of(&p)?,
                    None => DEFAULT_PORT,
                },
            })
        }
        "skip" | "handover" => {
            let (v, _, pos) = scan(rest, &["--reason", "--port"], &[], &[], 1)?;
            Some(PanelCmd::SkipHandover {
                handover: *cmd == "handover",
                name: pos.into_iter().next()?,
                reason: val(&v, &["--reason"]).unwrap_or_default(),
                port: match val(&v, &["--port"]) {
                    Some(p) => port_of(&p)?,
                    None => DEFAULT_PORT,
                },
            })
        }
        "restart" => {
            let (v, f, pos) = scan(
                rest,
                &["--model", "--effort", "--reason", "--port"],
                &[],
                &["--force"],
                2,
            )?;
            let mut it = pos.into_iter();
            Some(PanelCmd::Restart {
                name: it.next()?,
                text: it.next().unwrap_or_default(),
                model: val(&v, &["--model"]).unwrap_or_default(),
                effort: val(&v, &["--effort"]).unwrap_or_default(),
                reason: val(&v, &["--reason"]).unwrap_or_default(),
                force: !f.is_empty(),
                port: match val(&v, &["--port"]) {
                    Some(p) => port_of(&p)?,
                    None => DEFAULT_PORT,
                },
            })
        }
        "brain" => {
            let (v, _, pos) = scan(rest, &["--port"], &[], &[], 1)?;
            let action = pos.into_iter().next()?;
            matches!(action.as_str(), "start" | "stop").then_some(())?;
            Some(PanelCmd::Brain {
                action,
                port: match val(&v, &["--port"]) {
                    Some(p) => port_of(&p)?,
                    None => DEFAULT_PORT,
                },
            })
        }
        "tick" | "tour" => {
            let (v, _, _) = scan(rest, &["--port"], &[], &[], 0)?;
            let port = match val(&v, &["--port"]) {
                Some(p) => port_of(&p)?,
                None => DEFAULT_PORT,
            };
            Some(if *cmd == "tick" {
                PanelCmd::Tick { port }
            } else {
                PanelCmd::Tour { port }
            })
        }
        _ => None,
    }
}

/// Python `str(x)` (düzyazıya girerken): dize ham, `None`, sayılar; kalanı JSON.
fn py_str(j: Option<&Json>) -> String {
    match j {
        None | Some(Json::Null) => "None".into(),
        Some(Json::Str(s)) => s.clone(),
        Some(Json::Bool(b)) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        Some(other) => panel_api::py_repr(other).unwrap_or_else(|| other.to_compact()),
    }
}

/// Python `repr(str)`: tırnak seçimi + kaçışlar; yazdırılabilir Unicode olduğu gibi.
fn py_str_repr(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut o = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c == q => {
                o.push('\\');
                o.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                o.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => o.push(c),
        }
    }
    o.push(q);
    o
}

fn obj(pairs: Vec<(&str, Json)>) -> Map {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    m
}

fn post(
    port: u16,
    path: &str,
    mut body: Map,
    sid: &str,
    token_file: &Path,
    token_display: &str,
) -> Result<Json, &'static str> {
    if sid != "default" {
        body.insert("steward".into(), Json::Str(sid.to_string()));
    }
    let b = ascii_escape(&Json::Object(body).to_compact());
    Ok(
        match panel_api::call_once(
            port,
            token_file,
            token_display,
            "POST",
            path,
            Some(&b),
            Duration::from_secs(15),
        )? {
            Api::Reply(j @ Json::Object(_)) => j,
            Api::Reply(_) => {
                panel_api::err_doc("bad response from claudeops panel: nesne değil".into())
            }
            Api::Err(e) => panel_api::err_doc(e),
        },
    )
}

/// Python `json.dumps` varsayılanı (`ensure_ascii=True`): ASCII dışı karakter `\uXXXX` (BMP dışı vekil çifti).
fn ascii_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() {
            o.push(c);
        } else {
            let mut b = [0u16; 2];
            for u in c.encode_utf16(&mut b) {
                o.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    o
}

fn ok_of(res: &Json) -> bool {
    res.get("ok").is_some_and(Json::truthy)
}

/// `None`/`Err` = Python'a (yalnız istek gitmeden); aksi halde (metin, çıkış kodu).
pub fn run(
    c: &PanelCmd,
    sid: &str,
    token_file: &Path,
    token_display: &str,
) -> Result<(String, i32), &'static str> {
    match c {
        PanelCmd::Ask {
            text,
            project,
            options,
            port,
        } => {
            let body = obj(vec![
                ("project", Json::Str(project.clone())),
                ("text", Json::Str(text.clone())),
                (
                    "options",
                    Json::Array(options.iter().cloned().map(Json::Str).collect()),
                ),
                ("source", Json::from("cli")),
            ]);
            let res = post(
                *port,
                "/api/steward/ask",
                body,
                sid,
                token_file,
                token_display,
            )?;
            if !ok_of(&res) {
                return Ok((format!("hata: {}\n", py_str(res.get("error"))), 1));
            }
            let mut out = format!(
                "✓ soru [{}] {}",
                py_str(res.get("id")),
                if res.get("notified").is_some_and(Json::truthy) {
                    "bildirildi"
                } else {
                    "kaydedildi (ntfy yok ya da zaten bildirilmişti)"
                }
            );
            match res.get("link").filter(|l| l.truthy()) {
                Some(l) => out.push_str(&format!("\n  {}\n", py_str(Some(l)))),
                None => out.push_str("  (tünel adresi yok: bağlantı üretilmedi)\n"),
            }
            Ok((out, 0))
        }
        PanelCmd::Stop {
            name,
            reason,
            force,
            port,
        } => {
            let mut pairs = vec![
                ("name", Json::Str(name.clone())),
                ("actor", Json::from("cli")),
            ];
            if !reason.is_empty() {
                pairs.push(("reason", Json::Str(reason.clone())));
            }
            if *force {
                pairs.push(("force", Json::Bool(true)));
            }
            let res = post(
                *port,
                "/api/steward/stop",
                obj(pairs),
                sid,
                token_file,
                token_display,
            )?;
            Ok((format!("{}\n", res.to_compact()), i32::from(!ok_of(&res))))
        }
        PanelCmd::Shutdown {
            status,
            keep,
            only,
            port,
        } => {
            let mut body = Map::new();
            if *status {
                body.insert("status".into(), Json::Bool(true));
            }
            let split = |s: &str| -> Vec<String> {
                s.split(',')
                    .filter(|n| !pycompat::strip(n).is_empty())
                    .map(|n| pycompat::strip(n).to_string())
                    .collect()
            };
            let keeps = split(keep);
            if !keeps.is_empty() {
                let mut m = Map::new();
                for n in &keeps {
                    m.insert(n.clone(), Json::from("keep"));
                }
                body.insert("modes".into(), Json::Object(m));
            }
            let onlys = split(only);
            if !onlys.is_empty() && !*status {
                body.insert(
                    "only".into(),
                    Json::Array(onlys.iter().cloned().map(Json::Str).collect()),
                );
            }
            let res = post(
                *port,
                "/api/steward/shutdown",
                body,
                sid,
                token_file,
                token_display,
            )?;
            if !ok_of(&res) {
                return Ok((format!("{}\n", res.to_compact()), 1));
            }
            if *status || res.get("already").is_some_and(Json::truthy) {
                let sd = res.get("shutdown").filter(|v| v.truthy());
                let (label, items) = match sd {
                    None => ("yok", String::from("{}")),
                    Some(sd) => {
                        let mut parts = Vec::new();
                        if let Some(Json::Object(its)) = sd.get("items").filter(|v| v.truthy()) {
                            for (n, i) in its {
                                parts.push(format!("{}: {}", py_str_repr(n), stage_repr(i)));
                            }
                        }
                        (
                            if sd.get("done").is_some_and(Json::truthy) {
                                "BİTTİ"
                            } else {
                                "SÜRÜYOR"
                            },
                            format!("{{{}}}", parts.join(", ")),
                        )
                    }
                };
                return Ok((format!("{label}: {items}\n"), 0));
            }
            let tail = if onlys.is_empty() {
                " (döngü kapalı)".to_string()
            } else {
                format!(" (yalnız {}; döngü açık)", onlys.join(","))
            };
            Ok((format!("✓ kapatma başladı{tail}; ilerleme: py/cops steward shutdown --status (tick başına bir adım)\n"), 0))
        }
        PanelCmd::SkipHandover {
            handover,
            name,
            reason,
            port,
        } => {
            let body = obj(vec![
                ("name", Json::Str(name.clone())),
                (
                    "reason",
                    Json::Str(if reason.is_empty() {
                        "cli".into()
                    } else {
                        reason.clone()
                    }),
                ),
            ]);
            let path = if *handover {
                "/api/steward/handover"
            } else {
                "/api/steward/skip"
            };
            let res = post(*port, path, body, sid, token_file, token_display)?;
            Ok((format!("{}\n", res.to_indented()), i32::from(!ok_of(&res))))
        }
        PanelCmd::Restart {
            name,
            text,
            model,
            effort,
            reason,
            force,
            port,
        } => {
            let mut pairs = vec![
                ("name", Json::Str(name.clone())),
                ("text", Json::Str(text.clone())),
                ("model", Json::Str(model.clone())),
                ("effort", Json::Str(effort.clone())),
                (
                    "reason",
                    Json::Str(if reason.is_empty() {
                        "cli".into()
                    } else {
                        reason.clone()
                    }),
                ),
            ];
            if *force {
                pairs.push(("force", Json::Bool(true)));
            }
            let res = post(
                *port,
                "/api/steward/restart",
                obj(pairs),
                sid,
                token_file,
                token_display,
            )?;
            Ok((format!("{}\n", res.to_indented()), i32::from(!ok_of(&res))))
        }
        PanelCmd::Brain { action, port } => {
            let res = post(
                *port,
                "/api/steward/brain",
                obj(vec![("action", Json::Str(action.clone()))]),
                sid,
                token_file,
                token_display,
            )?;
            Ok((format!("{}\n", res.to_indented()), i32::from(!ok_of(&res))))
        }
        PanelCmd::Tick { port } | PanelCmd::Tour { port } => {
            let path = if matches!(c, PanelCmd::Tick { .. }) {
                "/api/steward/tick"
            } else {
                "/api/steward/tour"
            };
            let res = post(*port, path, Map::new(), sid, token_file, token_display)?;
            Ok((format!("{}\n", res.to_indented()), i32::from(!ok_of(&res))))
        }
    }
}

/// `i.get("stage")` repr'i (`i` nesne değilse Python çöker: `None` gibi göster).
fn stage_repr(i: &Json) -> String {
    match i.get("stage") {
        Some(Json::Str(s)) => py_str_repr(s),
        None | Some(Json::Null) => "None".into(),
        Some(other) => panel_api::py_repr(other).unwrap_or_else(|| other.to_compact()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_forms() {
        assert_eq!(
            parse(&["ask", "-p", "x", "-o", "a", "--option", "b", "soru?"]),
            Some(PanelCmd::Ask {
                text: "soru?".into(),
                project: "x".into(),
                options: vec!["a".into(), "b".into()],
                port: DEFAULT_PORT
            })
        );
        assert!(matches!(
            parse(&["stop", "n", "--force", "--reason", "r"]),
            Some(PanelCmd::Stop { force: true, .. })
        ));
        assert!(matches!(
            parse(&["shutdown", "--status"]),
            Some(PanelCmd::Shutdown { status: true, .. })
        ));
        assert_eq!(
            parse(&["tick", "--port", "9000"]),
            Some(PanelCmd::Tick { port: 9000 })
        );
        for bad in [
            &["ask"][..],
            &["ask", "-x", "q"],
            &["ask", "a", "b"],
            &["ask", "--project=x", "q"],
            &["ask", "-p", "a", "--project", "b", "q"],
            &["ask", "-- ", "q"],
            &["stop"],
            &["stop", "n", "--force", "--force"],
            &["stop", "-n"],
            &["shutdown", "x"],
            &["shutdown", "--keep"],
            &["tick", "--port", "0"],
            &["tour", "--port", "99999"],
            &["tour", "x"],
            &["skip"],
            &["restart", "a", "b", "--force", "c"],
            &["restart", "a", "--model=x"],
            &["brain", "status"],
            &["brain", "start", "stop"],
            &["brain"],
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn ascii_json() {
        assert_eq!(ascii_escape("a ş \u{1F600}"), "a \\u015f \\ud83d\\ude00");
    }

    #[test]
    fn reprs() {
        assert_eq!(py_str_repr("a'b"), "\"a'b\"");
        assert_eq!(py_str_repr("a\"b'c"), "'a\"b\\'c'");
        assert_eq!(py_str_repr("ş\n"), "'ş\\n'");
    }
}
