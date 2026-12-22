//! C7 dilim 3: `GET /api/periodic` (Python `periodic.overview`) ve `POST /api/periodic` (`api_action`: add|set|remove; `run` Python'da).
//! Kesin bilinmeyen her biçim [`Reply::Pass`] (hiçbir şey yazılmaz, Python baştan işler).
//! Bilinen fark: `running_since` Rust'ta hep `null` (Python süreç içi `_RUNNING` tablosu Rust'tan görünmez).
use crate::config::{self, defaults, load_config, Fail, Owners};
use crate::handover::{read_raw, write_raw, RawError};
use crate::schedule::{is_due, Env};
use crate::state::State;
use cops_state::fsutil::FileLock;
use cops_state::json::{Json, Map};
use cops_state::StateDir;

#[derive(Debug, PartialEq)]
pub enum Reply {
    Pass,
    Json { status: u16, body: String },
}

fn reply(status: u16, v: Json) -> Reply {
    Reply::Json {
        status,
        body: dumps(&v),
    }
}

/// Python `json.dumps` (ensure_ascii=True).
fn dumps(v: &Json) -> String {
    let compact = v.to_compact();
    let mut out = String::with_capacity(compact.len());
    let mut units = [0u16; 2];
    for c in compact.chars() {
        if (c as u32) < 0x7f {
            out.push(c);
        } else {
            for u in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out
}

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    Json::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// Python `_used_pct(shutil.disk_usage("/"))`: `df` yüzdesi (kullanılan*100/(kullanılan+boş)); `toplam` ayrılmış blokları da sayar, doluluğu
/// düşük gösterir. Okunamazsa `None`.
pub fn disk_used_pct() -> Option<f64> {
    // SAFETY: sıfırlanmış `statvfs` geçerli başlangıç; yol NUL'lu sabit.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c"/".as_ptr(), &mut s) } != 0 {
        return None;
    }
    let used = (s.f_blocks as f64 - s.f_bfree as f64) * s.f_frsize as f64;
    let room = used + s.f_bavail as f64 * s.f_frsize as f64;
    (room > 0.0).then(|| used * 100.0 / room)
}

pub struct Ctx<'a> {
    pub dir: &'a StateDir,
    pub state: &'a State,
    pub now: f64,
    pub env: Env,
}

pub fn overview(c: &Ctx) -> Reply {
    let raw = match read_raw(c.dir) {
        Ok(r) => r,
        // ayar bozuk: panel boş liste değil hata gösterir
        Err(RawError::Shape(m)) => {
            return reply(
                500,
                obj(vec![
                    ("ok", Json::Bool(false)),
                    ("error", Json::Str(m)),
                    ("jobs", Json::object()),
                    ("defaults_custom", Json::Object(defaults().custom.clone())),
                ]),
            )
        }
        Err(RawError::Unreadable(_)) => return Reply::Pass,
    };
    let Ok(owners) = c.state.owners() else {
        return Reply::Pass;
    };
    let Ok(pystate) = crate::state_json(c.dir) else {
        return Reply::Pass;
    };
    let mut jobs = Map::new();
    for (name, cfg) in load_config(&raw, &owners) {
        let entry: Map = if owners.contains_key(&name) {
            match c.state.get(&name) {
                Ok(e) => e.unwrap_or_default(),
                Err(_) => return Reply::Pass,
            }
        } else {
            match pystate.get(&name) {
                None | Some(Json::Null) => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(x) if !x.truthy() => Map::new(),
                _ => return Reply::Pass,
            }
        };
        let Ok(due) = is_due(&cfg, &entry, c.now, &c.env) else {
            return Reply::Pass;
        };
        let st: Map = entry
            .iter()
            .filter(|(k, _)| *k != "manifest")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let public: Map = cfg
            .iter()
            .filter(|(k, _)| !k.starts_with('_'))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        jobs.insert(
            name,
            obj(vec![
                ("config", Json::Object(public)),
                (
                    "builtin",
                    Json::Bool(cfg.get("_builtin") == Some(&Json::Bool(true))),
                ),
                ("state", Json::Object(st)),
                ("due", Json::Bool(due)),
                ("running_since", Json::Null),
            ]),
        );
    }
    reply(
        200,
        obj(vec![
            ("ok", Json::Bool(true)),
            ("jobs", Json::Object(jobs)),
            ("defaults_custom", Json::Object(defaults().custom.clone())),
        ]),
    )
}

fn err_reply(f: &Fail) -> Reply {
    match f.message() {
        Some(m) => reply(
            400,
            obj(vec![("ok", Json::Bool(false)), ("error", Json::Str(m))]),
        ),
        None => Reply::Pass,
    }
}

/// `str(data.get(k) or default)` (yalnız dize/boş).
fn text(data: &Map, k: &str) -> Option<String> {
    match data.get(k) {
        None | Some(Json::Null) => Some(String::new()),
        Some(Json::Str(s)) => Some(s.clone()),
        Some(v) if !v.truthy() && !matches!(v, Json::Bool(_)) => None,
        _ => None,
    }
}

pub fn post(c: &Ctx, body: &[u8]) -> Reply {
    let data: Map = if body.is_empty() {
        Map::new()
    } else {
        match std::str::from_utf8(body).ok().map(Json::parse) {
            Some(Ok(Json::Object(m))) => m,
            _ => return Reply::Pass, // Python 400 "invalid JSON" / dict olmayan: Python cevaplasın
        }
    };
    let (Some(act), Some(cid)) = (text(&data, "action"), text(&data, "id")) else {
        return Reply::Pass;
    };
    let fields = match data.get("fields") {
        None | Some(Json::Null) => Map::new(),
        Some(Json::Object(m)) => m.clone(),
        _ => return Reply::Pass,
    };
    if !matches!(act.as_str(), "add" | "set" | "remove") {
        return if act == "run" {
            Reply::Pass
        } else {
            reply(
                400,
                obj(vec![
                    ("ok", Json::Bool(false)),
                    (
                        "error",
                        Json::Str("action add|set|remove|run olmalı".into()),
                    ),
                ]),
            )
        };
    }
    if act == "remove" && config::builtin(&cid).is_some() {
        return reply(
            400,
            obj(vec![
                ("ok", Json::Bool(false)),
                (
                    "error",
                    Json::Str("yerleşik iş silinmez (enabled=off yap)".into()),
                ),
            ]),
        );
    }
    let Ok(_lock) = FileLock::acquire(&crate::handover::config_path(c.dir)) else {
        return Reply::Pass;
    };
    let mut raw = match read_raw(c.dir) {
        Ok(r) => r,
        // üstüne yazılmaz; Python `add_custom` kimliği dosyadan önce denetler
        Err(RawError::Shape(m)) => {
            let id_err = (act == "add")
                .then(|| config::check_new_id(&cid).err())
                .flatten();
            return err_reply(&id_err.unwrap_or(Fail::Value(m)));
        }
        Err(RawError::Unreadable(_)) => return Reply::Pass,
    };
    let Ok(owners) = c.state.owners() else {
        return Reply::Pass;
    };
    let mut raw_before = raw.clone();
    match act.as_str() {
        "add" => match config::add_custom(&mut raw, &cid, &fields) {
            Ok(cfg) => {
                if write_raw(c.dir, &raw).is_err() {
                    return Reply::Pass;
                }
                reply(
                    200,
                    obj(vec![
                        ("ok", Json::Bool(true)),
                        ("config", Json::Object(cfg)),
                    ]),
                )
            }
            Err(f) => err_reply(&f),
        },
        "set" => match config::set_config(&mut raw, &owners, &cid, &fields) {
            Ok(owner_enabled) => {
                if let Some(e) = owner_enabled {
                    if c.state.set_owner(&cid, &e).is_err() {
                        return Reply::Pass;
                    }
                }
                if raw != raw_before && write_raw(c.dir, &raw).is_err() {
                    return Reply::Pass;
                }
                raw_before = raw.clone();
                let cfg = load_config(&raw_before, &owners_after(c, &owners, &cid))
                    .shift_remove(&cid)
                    .unwrap_or_default();
                reply(
                    200,
                    obj(vec![
                        ("ok", Json::Bool(true)),
                        ("config", Json::Object(cfg)),
                    ]),
                )
            }
            Err(f) => err_reply(&f),
        },
        _ => {
            let ok = config::remove_custom(&mut raw, &cid);
            if ok && write_raw(c.dir, &raw).is_err() {
                return Reply::Pass;
            }
            reply(
                if ok { 200 } else { 400 },
                obj(vec![("ok", Json::Bool(ok))]),
            )
        }
    }
}

fn owners_after(c: &Ctx, before: &Owners, _cid: &str) -> Owners {
    c.state.owners().unwrap_or_else(|_| before.clone())
}
