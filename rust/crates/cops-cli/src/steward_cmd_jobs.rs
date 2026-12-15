//! `cops steward service [list]`, `steward jobs [list [--all] [--state S]]`, `steward jobs show ID [--service S]`
//! (CLI-2 salt okur dilimi; Python `commands/steward.py` `cmd_service` liste kolu, `cmd_jobs` list/show kolları).
//! `list/show` YALNIZ belge okur (`steward/services.json`, `<kimlik>/jobs.json`), varaka'ya istek atmaz; `jobs kinds` tek salt-okuma GET
//! atar (`steward_cmd_kinds`). Hiçbir şey yazılmaz.
//!
//! Python'a devir (argv aynen): `jobs poll` ve
//! `service add|rm` (yazar), kısaltmalar, yinelenen/boş seçenek, `-` ile başlayan kimlik, `services.json`/`jobs.json`
//! bozuk ya da `i64` dışı sayılı, alan türü Python biçimlemesinden farklı çıkabilecek kayıt (kimlik/servis/durum dize ya da
//! tam sayı değil, `created_at` sayı değil, `~kullanıcı` token yolu, `HOME` yok).
use crate::steward_cmd::ago;
use crate::steward_cmd_b as b;
use crate::steward_cmd_e as e;
use cops_ep_steward::store;
use cops_state::{Json, StateDocs};
use cops_steward_core::{jobs, pyc};
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;

#[derive(Debug, Clone, PartialEq)]
pub enum JobsArgs {
    ServiceList,
    List {
        all: bool,
        state: Option<String>,
    },
    Show {
        id: String,
        service: String,
    },
    /// `jobs ack ID [--service S]` (YAZAR: `delivered` işareti; varaka'ya yazılmaz).
    Ack {
        id: String,
        service: String,
    },
    /// `jobs kinds [--service S] [--kind K]`: tek `GET /api/jobs/kinds` (`steward_cmd_kinds`; loopback http, token dosyadan).
    Kinds {
        service: String,
        kind: String,
    },
}

fn value_ok(v: &str) -> bool {
    !v.is_empty() && !v.starts_with('-')
}

/// `a`: `steward`den SONRAKİ argümanlar (kimlik seçeneği ayrılmış).
pub fn parse(a: &[&str]) -> Option<JobsArgs> {
    match a {
        ["service"] | ["service", "list"] => Some(JobsArgs::ServiceList),
        ["jobs"] => Some(JobsArgs::List {
            all: false,
            state: None,
        }),
        ["jobs", "list", rest @ ..] => {
            let (mut all, mut state) = (false, None);
            let mut r = rest;
            while let Some((o, tail)) = r.split_first() {
                match *o {
                    "--all" if !all => {
                        all = true;
                        r = tail;
                    }
                    "--state" if state.is_none() => {
                        let (v, tail) = tail.split_first()?;
                        if !value_ok(v) {
                            return None;
                        }
                        state = Some((*v).to_string());
                        r = tail;
                    }
                    _ => return None,
                }
            }
            Some(JobsArgs::List { all, state })
        }
        ["jobs", verb @ ("show" | "ack"), rest @ ..] => {
            let (mut id, mut service) = (None::<String>, None::<String>);
            let mut r = rest;
            while let Some((o, tail)) = r.split_first() {
                if *o == "--service" && service.is_none() {
                    let (v, tail) = tail.split_first()?;
                    if !value_ok(v) {
                        return None;
                    }
                    service = Some((*v).to_string());
                    r = tail;
                } else if id.is_none() && value_ok(o) {
                    id = Some((*o).to_string());
                    r = tail;
                } else {
                    return None;
                }
            }
            let (id, service) = (id?, service.unwrap_or_default());
            Some(if *verb == "ack" {
                JobsArgs::Ack { id, service }
            } else {
                JobsArgs::Show { id, service }
            })
        }
        ["jobs", "kinds", rest @ ..] => {
            let (mut service, mut kind) = (None::<String>, None::<String>);
            let mut r = rest;
            while let Some((o, tail)) = r.split_first() {
                let slot = match *o {
                    "--service" => &mut service,
                    "--kind" => &mut kind,
                    _ => return None,
                };
                let (v, tail) = tail.split_first()?;
                if slot.is_some() || !value_ok(v) {
                    return None;
                }
                *slot = Some((*v).to_string());
                r = tail;
            }
            Some(JobsArgs::Kinds {
                service: service.unwrap_or_default(),
                kind: kind.unwrap_or_default(),
            })
        }
        _ => None,
    }
}

/// Python `ljust` (karakter sayısı).
fn pad(s: &str, n: usize) -> String {
    let mut o = s.to_string();
    for _ in s.chars().count()..n {
        o.push(' ');
    }
    o
}

const ERR: &str = "alan türü Rust'ın biçimlemediği biçimde";

/// `str(v)` yalnız dize/tam sayı için; `None` = devir.
fn text_of(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) if n.is_i64() => Some(n.to_string()),
        _ => None,
    }
}

/// `str(j.get(k))`: yok/`null` = `"None"`.
fn str_or_none(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => Some("None".into()),
        other => text_of(other),
    }
}

/// `str(x or default)`: doğru-benzeri dize ya da yanlış-benzeri her şey = `default`; doğru-benzeri dize olmayan = devir.
fn or_default(v: Option<&Value>, default: &str) -> Option<String> {
    match v {
        None => Some(default.into()),
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(x) if !pyc::truthy(x) => Some(default.into()),
        _ => None,
    }
}

/// `float(x or 0)`: yok/yanlış-benzeri = 0; sonlu sayı; başka (dize, bool, dev değer) = devir.
fn stamp(v: Option<&Value>) -> Option<f64> {
    let f = match v {
        None | Some(Value::Null) => return Some(0.0),
        Some(x) if !pyc::truthy(x) && !x.is_boolean() => return Some(0.0),
        Some(Value::Number(n)) => n.as_f64()?,
        _ => return None,
    };
    (f.is_finite() && f.abs() <= 1e12).then_some(f)
}

fn home() -> Option<String> {
    std::env::var("HOME").ok().filter(|h| !h.is_empty())
}

/// `os.path.expanduser`: yalnız `~` ve `~/...`; `~kullanıcı` devir.
fn expanduser(p: &str) -> Option<String> {
    if p == "~" || p.starts_with("~/") {
        let h = home()?;
        let h = h.trim_end_matches('/');
        return Some(format!("{h}{}", &p[1..]));
    }
    if p.starts_with('~') {
        return None;
    }
    Some(p.to_string())
}

fn service_list(docs: &StateDocs) -> Result<String, &'static str> {
    let path = docs.dir().join("steward").join("services.json");
    let d = match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => b::doc(docs, &path).ok_or("services.json okunamadı/bozuk")?,
        Ok(_) => return Err("services.json düz dosya değil"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err("services.json okunamadı"),
    };
    let mut svcs: Vec<(String, cops_state::Map)> = match d {
        Some(Json::Object(m)) => m
            .into_iter()
            .filter(|(k, _)| b::valid_name(k))
            .filter_map(|(k, v)| match v {
                Json::Object(o) => Some((k, o)),
                _ => None,
            })
            .collect(),
        _ => vec![],
    };
    if svcs.is_empty() {
        return Ok("kayıtlı servis yok (eklemek için: py/cops steward service add NAME --url URL --token-file PATH)\n".into());
    }
    svcs.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = format!("{}{}URL\n", pad("AD", 14), pad("EŞLEME", 8));
    for (n, r) in &svcs {
        let tf = match r.get("auth") {
            Some(Json::Object(a)) => match a.get("token_file") {
                None | Some(Json::Null) => String::new(),
                Some(Json::Str(s)) => expanduser(s).ok_or("token yolu ~kullanıcı/HOME yok")?,
                Some(v) if !v.truthy() => String::new(),
                Some(_) => return Err(ERR),
            },
            _ => String::new(),
        };
        let m = match r.get("match") {
            None | Some(Json::Null) => "prefix".to_string(),
            Some(Json::Str(s)) if !s.is_empty() => s.clone(),
            Some(v) if !v.truthy() => "prefix".to_string(),
            Some(_) => return Err(ERR),
        };
        let url = match r.get("url") {
            None | Some(Json::Null) => "None".to_string(),
            Some(Json::Str(s)) => s.clone(),
            Some(_) => return Err(ERR),
        };
        out.push_str(&format!(
            "{}{}{url}   token: {}\n",
            pad(n, 14),
            pad(&m, 8),
            if tf.is_empty() { "-" } else { &tf }
        ));
        if tf.is_empty() {
            continue;
        }
        let warn = match std::fs::metadata(&tf) {
            Ok(md) if md.permissions().mode() & 0o077 != 0 => format!(
                "token dosyası 0o{:o} izinli (başkaları okuyabilir): chmod 600 {tf}",
                md.permissions().mode() & 0o777
            ),
            _ => String::new(),
        };
        if !warn.is_empty() {
            out.push_str(&format!("  uyarı: {warn}\n"));
        } else if !std::fs::metadata(&tf).is_ok_and(|m| m.is_file()) {
            out.push_str("  uyarı: token dosyası YOK\n");
        }
    }
    Ok(out)
}

type Row = (Json, serde_json::Map<String, Value>);

/// `jobs.json` satırları (Json + serde karşılığı); kök dizi değilse boş; nesne olmayan öğe atlanır.
fn load(docs: &StateDocs, sid: &str) -> Result<Vec<Row>, &'static str> {
    let path = store::root(docs, sid).join("jobs.json");
    let Some(Json::Array(rows)) = b::doc(docs, &path).ok_or("jobs.json okunamadı/bozuk")? else {
        return Ok(vec![]);
    };
    let mut out = Vec::new();
    for r in rows {
        if matches!(r, Json::Object(_)) {
            let Some(Value::Object(m)) = e::to_value(&r) else {
                return Err("jobs.json satırı");
            };
            out.push((r, m));
        }
    }
    Ok(out)
}

fn job_line(j: &serde_json::Map<String, Value>, now: f64) -> Result<String, &'static str> {
    let stage = jobs::pending_stage(j).map_err(|_| ERR)?;
    let delivered = j.get("delivered").is_some_and(pyc::truthy);
    let done = if delivered {
        "iletildi"
    } else if !stage.is_empty() {
        "bekliyor"
    } else {
        "-"
    };
    let svc = str_or_none(j.get("service")).ok_or(ERR)?;
    let id = str_or_none(j.get("id")).ok_or(ERR)?;
    Ok(format!(
        "{}{}{}{}{}{}",
        pad(&format!("{svc}#{id}"), 16),
        pad(&or_default(j.get("state"), "?").ok_or(ERR)?, 18),
        pad(&or_default(j.get("project"), "-").ok_or(ERR)?, 14),
        pad(&or_default(j.get("kind"), "-").ok_or(ERR)?, 20),
        pad(done, 9),
        ago(stamp(j.get("created_at")).ok_or(ERR)?, now),
    ))
}

/// `Ok((stdout, çıkış kodu))`; `Err` = Python'a.
pub fn run(
    a: &JobsArgs,
    docs: &StateDocs,
    sid: &str,
    now: f64,
) -> Result<(String, i32), &'static str> {
    match a {
        JobsArgs::ServiceList => service_list(docs).map(|t| (t, 0)),
        JobsArgs::Ack { .. } => Err("ack yazar: run_ack"),
        JobsArgs::Kinds { service, kind } => crate::steward_cmd_kinds::run(docs, service, kind),
        JobsArgs::Show { id, service } => {
            let rows = load(docs, sid)?;
            let list: Vec<_> = rows.iter().map(|(_, m)| m.clone()).collect();
            match jobs::find_job(&list, &Value::String(id.clone()), service) {
                Some(f) => {
                    let i = list.iter().position(|d| std::ptr::eq(d, f)).ok_or(ERR)?;
                    Ok((format!("{}\n", rows[i].0.to_indented()), 0))
                }
                None => Ok((
                    format!(
                        "hata: iş bulunamadı: {id}{}\n",
                        if service.is_empty() {
                            String::new()
                        } else {
                            format!(" (servis {service})")
                        }
                    ),
                    1,
                )),
            }
        }
        JobsArgs::List { all, state } => {
            let rows = load(docs, sid)?;
            let list: Vec<_> = rows.iter().map(|(_, m)| m).collect();
            let mut pick: Vec<&serde_json::Map<String, Value>> = Vec::new();
            for j in &list {
                let keep = match state {
                    Some(s) => j.get("state").and_then(Value::as_str) == Some(s.as_str()),
                    None if *all => true,
                    None => {
                        jobs::is_open(j) || !jobs::pending_stage(j).map_err(|_| ERR)?.is_empty()
                    }
                };
                if keep {
                    pick.push(j);
                }
            }
            if pick.is_empty() {
                return Ok((
                    if list.is_empty() {
                        "iş yok\n".into()
                    } else {
                        "açık/iletilmemiş iş yok (hepsi için: --all)\n".to_string()
                    },
                    0,
                ));
            }
            let mut keyed = Vec::new();
            for j in pick {
                let k = stamp(j.get("created_at")).ok_or(ERR)?;
                keyed.push((-k, j));
            }
            keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let mut out = format!(
                "{}{}{}{}{}YAŞ\n",
                pad("İŞ", 16),
                pad("DURUM", 18),
                pad("PROJE", 14),
                pad("TÜR", 20),
                pad("İLETİM", 9)
            );
            for (_, j) in keyed {
                out.push_str(&job_line(j, now)?);
                out.push('\n');
            }
            Ok((out, 0))
        }
    }
}

/// `jobs ack`: Python `cmd_jobs` ack kolu + `mark_delivered(..., "result")`. `Err` = Python'a (hiçbir şey yazılmadan).
pub fn run_ack(
    claudeops_dir: &str,
    sid: &str,
    id: &str,
    service: &str,
) -> Result<(String, i32), &'static str> {
    use cops_state::fsutil::FileLock;
    use cops_state::{Map, StateDir};
    let ro = StateDocs::new(StateDir::at(claudeops_dir)).into_read_only();
    let rows = load(&ro, sid)?;
    let list: Vec<_> = rows.iter().map(|(_, m)| m.clone()).collect();
    let Some(found) = jobs::find_job(&list, &Value::String(id.to_string()), service) else {
        return Ok((
            format!(
                "hata: iş bulunamadı: {id}{}\n",
                if service.is_empty() {
                    String::new()
                } else {
                    format!(" (servis {service})")
                }
            ),
            1,
        ));
    };
    let jid = found.get("id").ok_or("id yok: Python KeyError")?;
    let jid = text_of(Some(jid)).ok_or(ERR)?;
    let svc = str_or_none(found.get("service")).ok_or(ERR)?;
    let terminal = matches!(found.get("state"), Some(Value::String(st)) if jobs::TERMINAL_STATES.contains(&st.as_str()));
    if !terminal {
        let st = or_default(found.get("state"), "?").ok_or(ERR)?;
        return Ok((
            format!("hata: iş {svc}#{jid} henüz açık ({st}); yalnız bitmiş/başarısız/iptal/kayıp iş iletildi sayılabilir\n"),
            1,
        ));
    }
    let found_svc = match found.get("service") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(x)) => x.clone(),
        Some(_) => return Err(ERR),
    };
    let clock = cops_ep_steward::posthook::clock_now().ok_or("saat okunamadı")?;
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let root = store::root(&docs, sid);
    let path = root.join("jobs.json");
    {
        let _l =
            FileLock::exclusive_within(&root.join(".lock"), std::time::Duration::from_secs(10))
                .map_err(|_| "kilit alınamadı")?;
        let cur = store::load(&docs, &path).ok_or("jobs.json okunamadı")?;
        let mut dicts: Vec<Map> = match cur {
            Some(j) if store::has_big_int(&j) => return Err("büyük tam sayı"),
            Some(Json::Array(a)) => a
                .into_iter()
                .filter_map(|r| {
                    if let Json::Object(m) = r {
                        Some(m)
                    } else {
                        None
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut pos = None;
        for (i, m) in dicts.iter().enumerate() {
            let same_id = match m.get("id") {
                Some(Json::Str(x)) => x == &jid,
                Some(Json::Int(n)) => n.to_string() == jid,
                None | Some(Json::Null) => jid == "None",
                _ => return Err(ERR),
            };
            let svc_ok = found_svc.is_empty()
                || match m.get("service") {
                    Some(Json::Str(x)) => x == &found_svc,
                    _ => false,
                };
            if same_id && svc_ok {
                pos = Some(i);
                break;
            }
        }
        if let Some(i) = pos {
            let m = &mut dicts[i];
            m.insert("delivered".into(), Json::Bool(true));
            m.insert("delivered_at".into(), Json::Float(clock.now));
            m.insert("attempts".into(), Json::Int(0));
            let out = Json::Array(dicts.into_iter().map(Json::Object).collect());
            let name = docs.name_for(&path);
            docs.write(&name, &path, &out, Some(0o600))
                .map_err(|_| "jobs.json yazılamadı")?;
        }
    }
    Ok((
        format!("✓ iş {svc}#{jid} iletildi sayıldı (yerel işaret)\n"),
        0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Option<JobsArgs> {
        parse(a)
    }

    #[test]
    fn parses_only_exact_forms() {
        assert_eq!(p(&["service"]), Some(JobsArgs::ServiceList));
        assert_eq!(p(&["service", "list"]), Some(JobsArgs::ServiceList));
        assert_eq!(p(&["service", "rm", "x"]), None);
        assert_eq!(
            p(&["jobs", "list", "--state", "done", "--all"]),
            Some(JobsArgs::List {
                all: true,
                state: Some("done".into())
            })
        );
        assert_eq!(p(&["jobs", "list", "--all", "--all"]), None);
        assert_eq!(p(&["jobs", "list", "--state", ""]), None);
        assert_eq!(
            p(&["jobs", "ack", "1", "--service", "v"]),
            Some(JobsArgs::Ack {
                id: "1".into(),
                service: "v".into()
            })
        );
        assert_eq!(p(&["jobs", "ack"]), None);
        assert_eq!(p(&["jobs", "ack", "-1"]), None);
        assert_eq!(
            p(&["jobs", "kinds"]),
            Some(JobsArgs::Kinds {
                service: String::new(),
                kind: String::new()
            })
        );
        assert_eq!(p(&["jobs", "kinds", "--kind"]), None);
        assert_eq!(p(&["jobs", "kinds", "--kind", "a", "--kind", "b"]), None);
        assert_eq!(p(&["jobs", "kinds", "--kind="]), None);
        assert_eq!(p(&["jobs", "kinds", "x"]), None);
        assert_eq!(
            p(&["jobs", "show", "--service", "v", "12"]),
            Some(JobsArgs::Show {
                id: "12".into(),
                service: "v".into()
            })
        );
        assert_eq!(p(&["jobs", "show"]), None);
        assert_eq!(p(&["jobs", "show", "-3"]), None);
    }

    #[test]
    fn expanduser_rules() {
        assert_eq!(expanduser("/a/b").as_deref(), Some("/a/b"));
        assert_eq!(expanduser("~root/x"), None);
    }
}
