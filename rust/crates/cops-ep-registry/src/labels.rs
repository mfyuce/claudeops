//! `labels.py` yazma yolu: `update`, `define`, `delete_def`, `api_action` (`POST /api/labels`). Tek dosya `<durum>/labels.json`
//! (0600, atomik, DB'ye girmez). Kilit: `FileLock::acquire(labels.json)` = Python `file_lock` (aynı `labels.json.lock`; iki süreçli
//! yarış testi `cops-state/tests/lock_e2e.rs`). Okuma, Python `_read_raw` gibi bozuk girdiyi sessizce ayıklar.
use crate::Reply;
use cops_state::fsutil::{atomic_write_json, FileLock};
use cops_state::{pycompat, Json, Map, StateDocs};
use std::path::PathBuf;

pub const SYSTEM: [&str; 7] = [
    "stuck",
    "waiting-owner",
    "waiting-external",
    "blocked-budget",
    "needs-review",
    "paused-by-owner",
    "periodic",
];
pub const DEFAULT_COLOR: &str = "#6b7280";
pub const MAX_LABELS_PER_PROJECT: usize = 24;
pub const MAX_DEFS: usize = 64;

/// Python `valid_name`: `NAME_RE.fullmatch` = `[a-z0-9][a-z0-9_-]{0,31}`.
pub fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    let head = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    (1..=32).contains(&b.len())
        && head(&b[0])
        && b.iter().all(|c| head(c) || *c == b'_' || *c == b'-')
}

/// `_COLOR_RE.fullmatch`: `#` + 6 onaltılık.
fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn path(docs: &StateDocs) -> PathBuf {
    docs.dir().root().join("labels.json")
}

/// `str(x)`.
fn pystr(v: &Json) -> String {
    match v {
        Json::Str(s) => s.clone(),
        other => pycompat::repr(other),
    }
}

/// `str(d.get(key) or "")`.
fn str_or_empty(d: &Json, key: &str) -> String {
    match d.get(key) {
        Some(v) if v.truthy() => pystr(v),
        _ => String::new(),
    }
}

struct Raw {
    defs: Map,
    assign: indexmap::IndexMap<String, Vec<String>>,
}

/// `_read_raw`: bozuk girdi ayıklanır; dosya yok/bozuk = boş.
fn read_raw(docs: &StateDocs) -> Raw {
    let empty = Raw {
        defs: Map::new(),
        assign: Default::default(),
    };
    let Some(Json::Object(d)) = std::fs::read_to_string(path(docs))
        .ok()
        .and_then(|t| Json::parse(&t).ok())
    else {
        return empty;
    };
    let defs = match d.get("defs") {
        Some(Json::Object(m)) => m
            .iter()
            .filter(|(k, v)| {
                valid_name(k) && !SYSTEM.contains(&k.as_str()) && v.as_object().is_some()
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        _ => Map::new(),
    };
    let assign = match d.get("assign") {
        Some(Json::Object(m)) => m
            .iter()
            .filter(|(k, _)| !k.is_empty())
            .filter_map(|(k, v)| {
                let list: Vec<String> = v
                    .as_array()?
                    .iter()
                    .filter_map(|x| x.as_str().filter(|s| valid_name(s)).map(String::from))
                    .collect();
                (!list.is_empty()).then(|| (k.clone(), list))
            })
            .collect(),
        _ => Default::default(),
    };
    Raw { defs, assign }
}

fn write(docs: &StateDocs, r: &Raw) -> std::io::Result<()> {
    let mut m = Map::new();
    m.insert("version".into(), Json::Int(1));
    m.insert("defs".into(), Json::Object(r.defs.clone()));
    let assign: Map = r
        .assign
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                Json::Array(v.iter().cloned().map(Json::from).collect()),
            )
        })
        .collect();
    m.insert("assign".into(), Json::Object(assign));
    atomic_write_json(&path(docs), &Json::Object(m), Some(0o600))
}

fn reply(ok: bool, mut body: Map) -> Reply {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(ok));
    m.append(&mut body);
    Reply {
        status: if ok { 200 } else { 400 },
        body: Json::Object(m),
        event: None,
    }
}

fn fail(msg: impl Into<String>) -> Reply {
    let mut m = Map::new();
    m.insert("error".into(), Json::from(msg.into()));
    reply(false, m)
}

fn io_fail(e: &dyn std::fmt::Display) -> Reply {
    let mut r = fail(format!("io: {e}"));
    r.status = 500;
    r
}

fn def_entry(color: &str, desc: &str) -> Json {
    let mut m = Map::new();
    m.insert("color".into(), Json::from(color.to_string()));
    m.insert("desc".into(), Json::from(desc.to_string()));
    Json::Object(m)
}

/// `update(key, add, remove)`; bilinmeyen geçerli etiket otomatik tanımlanır (`create_missing=True`, API yolu).
fn update(docs: &StateDocs, key: &str, add: &[String], remove: &[String]) -> Reply {
    let key = pycompat::strip(key);
    if key.is_empty() {
        return fail("proje adı boş");
    }
    if let Some(bad) = add.iter().chain(remove).find(|x| !valid_name(x)) {
        return fail(format!(
            "geçersiz etiket adı: {bad} (a-z 0-9 _ -, en çok 32, harf/rakamla başlar)"
        ));
    }
    let _lock = match FileLock::acquire(&path(docs)) {
        Ok(l) => l,
        Err(e) => return io_fail(&e),
    };
    let mut d = read_raw(docs);
    let mut cur: Vec<String> = d.assign.get(key).cloned().unwrap_or_default();
    for x in add {
        if !cur.contains(x) {
            if !SYSTEM.contains(&x.as_str()) && !d.defs.contains_key(x) {
                if d.defs.len() >= MAX_DEFS {
                    return fail("çok fazla etiket tanımı");
                }
                d.defs.insert(x.clone(), def_entry(DEFAULT_COLOR, ""));
            }
            cur.push(x.clone());
        }
    }
    cur.retain(|x| !remove.contains(x));
    if cur.len() > MAX_LABELS_PER_PROJECT {
        return fail("projede çok fazla etiket");
    }
    if cur.is_empty() {
        d.assign.shift_remove(key);
    } else {
        d.assign.insert(key.to_string(), cur.clone());
    }
    if let Err(e) = write(docs, &d) {
        return io_fail(&e);
    }
    let mut m = Map::new();
    m.insert(
        "labels".into(),
        Json::Array(cur.into_iter().map(Json::from).collect()),
    );
    reply(true, m)
}

/// Değnekçi projeye girince kaldırılan etiketler (py `AUTO_REMOVE_ON_ENTER`).
pub const AUTO_REMOVE_ON_ENTER: [&str; 2] = ["stuck", "waiting-owner"];

/// py: `labels.auto_remove`. Kaldırılanları döner; etiket yoksa kilit/yazım YOK; hata = boş (Python'da çağıran yutar).
pub fn auto_remove(docs: &StateDocs, key: &str, which: &[&str]) -> Vec<String> {
    if key.is_empty()
        || !read_raw(docs)
            .assign
            .get(key)
            .is_some_and(|c| c.iter().any(|x| which.contains(&x.as_str())))
    {
        return vec![];
    }
    let Ok(_lock) = FileLock::acquire(&path(docs)) else {
        return vec![];
    };
    let mut d = read_raw(docs);
    let cur = d.assign.get(key).cloned().unwrap_or_default();
    let gone: Vec<String> = cur
        .iter()
        .filter(|x| which.contains(&x.as_str()))
        .cloned()
        .collect();
    if gone.is_empty() {
        return vec![];
    }
    let left: Vec<String> = cur
        .into_iter()
        .filter(|x| !which.contains(&x.as_str()))
        .collect();
    if left.is_empty() {
        d.assign.shift_remove(key);
    } else {
        d.assign.insert(key.to_string(), left);
    }
    if write(docs, &d).is_err() {
        return vec![];
    }
    gone
}

fn define(docs: &StateDocs, name: &str, color: &str, desc: &str) -> Reply {
    if !valid_name(name) {
        return fail("geçersiz etiket adı (a-z 0-9 _ -, en çok 32)");
    }
    if SYSTEM.contains(&name) {
        return fail(format!("{name} sistem etiketi, değiştirilemez"));
    }
    let color = match pycompat::strip(color) {
        "" => DEFAULT_COLOR,
        c => c,
    };
    if !valid_color(color) {
        return fail("renk #rrggbb olmalı");
    }
    let _lock = match FileLock::acquire(&path(docs)) {
        Ok(l) => l,
        Err(e) => return io_fail(&e),
    };
    let mut d = read_raw(docs);
    if !d.defs.contains_key(name) && d.defs.len() >= MAX_DEFS {
        return fail("çok fazla etiket tanımı");
    }
    d.defs.insert(
        name.to_string(),
        def_entry(color, pycompat::prefix_chars(desc, 200)),
    );
    if let Err(e) = write(docs, &d) {
        return io_fail(&e);
    }
    reply(true, Map::new())
}

fn delete_def(docs: &StateDocs, name: &str) -> Reply {
    if SYSTEM.contains(&name) {
        return fail(format!("{name} sistem etiketi, silinemez"));
    }
    if !valid_name(name) {
        return fail("geçersiz etiket adı");
    }
    let _lock = match FileLock::acquire(&path(docs)) {
        Ok(l) => l,
        Err(e) => return io_fail(&e),
    };
    let mut d = read_raw(docs);
    let existed =
        d.defs.contains_key(name) || d.assign.values().any(|v| v.iter().any(|x| x == name));
    d.defs.shift_remove(name);
    d.assign = d
        .assign
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().filter(|x| x != name).collect::<Vec<_>>()))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    if existed {
        if let Err(e) = write(docs, &d) {
            return io_fail(&e);
        }
    }
    // Python: `{"ok": existed, "error": ""|"etiket yok: ad"}` (başarıda da `error` alanı var)
    let mut m = Map::new();
    m.insert(
        "error".into(),
        Json::from(if existed {
            String::new()
        } else {
            format!("etiket yok: {name}")
        }),
    );
    reply(existed, m)
}

/// `POST /api/labels` gövdesi: `{name, add:[], remove:[]}` | `{define:{name,color,desc}}` | `{delete:"ad"}`.
pub fn api_action(docs: &StateDocs, body: &Json) -> Reply {
    if let Some(d @ Json::Object(_)) = body.get("define") {
        return define(
            docs,
            &str_or_empty(d, "name"),
            &str_or_empty(d, "color"),
            &str_or_empty(d, "desc"),
        );
    }
    if let Some(v) = body.get("delete").filter(|v| v.truthy()) {
        return delete_def(docs, &pystr(v));
    }
    let list = |k: &str| -> Option<Vec<String>> {
        match body.get(k) {
            Some(v) if v.truthy() => v.as_array().map(|a| a.iter().map(pystr).collect()),
            _ => Some(vec![]),
        }
    };
    let (Some(add), Some(remove)) = (list("add"), list("remove")) else {
        return fail("add/remove liste olmalı");
    };
    update(docs, &str_or_empty(body, "name"), &add, &remove)
}
