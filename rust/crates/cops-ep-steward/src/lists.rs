//! `GET /api/steward/{questions,ideas,card}` (web_steward.py `http_questions` / `http_ideas` / `http_card`): `steward.py`
//! `load_questions`/`load_ideas`/`load_card` + `dataclasses.asdict`. Python'a bırakma: zorunlu alanı eksik kayıt
//! (`TypeError`), `i64` dışı/sonlu olmayan sayı, bozuk/eşlenmemiş depo, bilinmeyen kimlik.
use crate::store;
use cops_state::{Json, Map, StateDocs};

/// Dataclass alanı: ad, varsayılan (`None` = zorunlu). Sıra = `dataclasses.asdict` sırası.
type Field = (&'static str, Option<fn() -> Json>);

fn s() -> Json {
    Json::from("")
}
fn f0() -> Json {
    Json::Float(0.0)
}
fn l() -> Json {
    Json::Array(vec![])
}
fn no() -> Json {
    Json::Bool(false)
}
fn zero() -> Json {
    Json::Int(0)
}
fn open() -> Json {
    Json::from("open")
}
fn new() -> Json {
    Json::from("new")
}

/// `steward.Question`.
const QUESTION: &[Field] = &[
    ("id", None),
    ("project", None),
    ("text", None),
    ("created_at", None),
    ("status", Some(open)),
    ("answer", Some(s)),
    ("answered_at", Some(f0)),
    ("delivered_at", Some(f0)),
    ("undeliverable", Some(s)),
    ("source", Some(s)),
    ("options", Some(l)),
    ("key", Some(s)),
    ("notified_at", Some(f0)),
    ("routine", Some(no)),
    ("repeats", Some(zero)),
    ("asked_again", Some(zero)),
    ("extra_texts", Some(l)),
    ("answered_by", Some(s)),
    ("deferred_until", Some(f0)),
    ("detail", Some(s)),
    ("prev_texts", Some(l)),
];

/// `steward.Idea`.
const IDEA: &[Field] = &[
    ("id", None),
    ("text", None),
    ("created_at", None),
    ("status", Some(new)),
    ("project", Some(s)),
    ("source", Some(s)),
    ("exported", Some(l)),
    ("reason", Some(s)),
];

/// Python'un farklı yazacağı sayı var mı (`i64` dışı, NaN/Inf: `1e400` Python'da `inf` olur ve `NaN`/`Infinity` yazılır).
fn unsafe_number(v: &Json) -> bool {
    match v {
        Json::Float(f) => !f.is_finite(),
        Json::BigInt(_) => true,
        Json::Array(a) => a.iter().any(unsafe_number),
        Json::Object(m) => m.values().any(unsafe_number),
        _ => false,
    }
}

/// `[ _from_dict(cls, d) for d in raw if isinstance(d, dict) and d.get("id") ]` + `asdict`. `None` = Python'a.
fn records(raw: Option<Json>, fields: &[Field]) -> Option<Vec<Map>> {
    let Some(Json::Array(items)) = raw else {
        return Some(vec![]); // belge yok ya da liste değil: `[]`
    };
    if unsafe_number(&Json::Array(items.clone())) {
        return None;
    }
    let mut out = Vec::new();
    for d in &items {
        let Json::Object(m) = d else { continue };
        if !m.get("id").is_some_and(Json::truthy) {
            continue;
        }
        let mut row = Map::new();
        for (name, default) in fields {
            match (m.get(*name), default) {
                (Some(v), _) => row.insert(name.to_string(), v.clone()),
                (None, Some(d)) => row.insert(name.to_string(), d()),
                (None, None) => return None, // TypeError: zorunlu alan yok
            };
        }
        out.push(row);
    }
    Some(out)
}

fn wrap(key: &str, rows: Vec<Map>) -> Json {
    store::object([
        ("ok", Json::Bool(true)),
        (key, Json::Array(rows.into_iter().map(Json::Object).collect())),
    ])
}

fn status_is(row: &Map, want: &str) -> bool {
    row.get("status").is_some_and(|v| v.py_eq(&Json::from(want)))
}

pub fn questions(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let status = store::param(raw_query, "status").unwrap_or_else(|| "open".into());
    let path = store::root(docs, &sid).join("questions.json");
    let mut rows = records(store::load(docs, &path)?, QUESTION)?;
    if status == "open" || status == "answered" {
        rows.retain(|r| status_is(r, &status));
    }
    Some(wrap("questions", rows))
}

pub fn ideas(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let status = store::param(raw_query, "status").unwrap_or_else(|| "new".into());
    let path = store::root(docs, &sid).join("ideas.json");
    let mut rows = records(store::load(docs, &path)?, IDEA)?;
    if !status.is_empty() && status != "all" {
        rows.retain(|r| status_is(r, &status));
    }
    Some(wrap("ideas", rows))
}

pub fn card(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let name = store::stripped(raw_query, "name");
    if !cops_ep_state::badge::valid_name(&name) {
        return Some(store::error("invalid name"));
    }
    if sid != "default" {
        return None; // `name not in load_projects(sid)`: proje sahipliği Python'da
    }
    let path = docs.dir().join("steward").join("cards").join(format!("{name}.json"));
    match store::load(docs, &path)? {
        Some(c @ Json::Object(_)) => {
            if unsafe_number(&c) {
                return None;
            }
            Some(store::object([
                ("ok", Json::Bool(true)),
                ("name", Json::from(name.as_str())),
                ("card", c),
            ]))
        }
        _ => Some(store::error("no card")),
    }
}
