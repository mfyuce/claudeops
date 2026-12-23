//! `GET /api/steward/{questions,ideas,card}` (web_steward.py `http_questions` / `http_ideas` / `http_card`): `steward.py`
//! `load_questions`/`load_ideas`/`load_card` + `dataclasses.asdict`. Python'a bırakma: zorunlu alanı eksik kayıt
//! (`TypeError`), `i64` dışı/sonlu olmayan sayı, bozuk/eşlenmemiş depo, bilinmeyen kimlik.
use crate::store::{self, unsafe_number};
use cops_state::{Json, Map, StateDocs};

/// Dataclass alanı: ad, varsayılan (`None` = zorunlu). Sıra = `dataclasses.asdict` sırası.
pub(crate) type Field = (&'static str, Option<fn() -> Json>);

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
pub(crate) const QUESTION: &[Field] = &[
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
pub(crate) const IDEA: &[Field] = &[
    ("id", None),
    ("text", None),
    ("created_at", None),
    ("status", Some(new)),
    ("project", Some(s)),
    ("source", Some(s)),
    ("exported", Some(l)),
    ("reason", Some(s)),
];

/// `(source, metnin tanıtıcı kalıpları)`: `steward.MANUAL_ASK_MARKS`, `review_remote.ASK_MARKS`.
static ENGINE_MARKS: [(&str, [&str; 2]); 2] = [
    ("owned_adopt", ["sizin açtığınız '", "your own session '"]),
    (
        "reviewer-where",
        [
            " uzak host'unda. Reviewer üzerinde nerede çalışsın",
            "Where should the reviewer work on it",
        ],
    ),
];

/// `steward._own_source`: metni motorun sorusu olmayan kayıt oturum sorusudur, kaynağı boşalır (eski birleştirme ezmişti).
fn own_source(row: &mut Map) {
    let source = row.get("source").and_then(Json::as_str).unwrap_or("");
    let Some((_, marks)) = ENGINE_MARKS.iter().find(|(s, _)| *s == source) else {
        return;
    };
    let text = row.get("text").and_then(Json::as_str).unwrap_or("");
    if !marks.iter().any(|m| text.contains(m)) {
        row.insert("source".into(), Json::from(""));
    }
}

/// `[ _from_dict(cls, d) for d in raw if isinstance(d, dict) and d.get("id") ]` + `asdict`. `None` = Python'a.
pub(crate) fn records(raw: Option<Json>, fields: &[Field]) -> Option<Vec<Map>> {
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
        if row.contains_key("extra_texts") {
            own_source(&mut row); // yalnız `QUESTION`
        }
        out.push(row);
    }
    Some(out)
}

/// `load_questions` + `_question_public`: panele/beyne giden soru kayıtları, `/q/<id>?k=` anahtarı (`key`) OLMADAN. Anahtar token'sız
/// sahip-cevabı kapısıdır; yanıtta görünürse beyin sahip adına cevap verebilirdi (WS-1). Saklanan kaydı yazanlar `records` kullanır.
pub(crate) fn question_views(raw: Option<Json>) -> Option<Vec<Map>> {
    let mut rows = records(raw, QUESTION)?;
    for r in &mut rows {
        r.shift_remove("key");
    }
    Some(rows)
}

fn wrap(key: &str, rows: Vec<Map>) -> Json {
    store::object([
        ("ok", Json::Bool(true)),
        (
            key,
            Json::Array(rows.into_iter().map(Json::Object).collect()),
        ),
    ])
}

fn status_is(row: &Map, want: &str) -> bool {
    row.get("status")
        .is_some_and(|v| v.py_eq(&Json::from(want)))
}

pub fn questions(docs: &StateDocs, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let status = store::param(raw_query, "status").unwrap_or_else(|| "open".into());
    let path = store::root(docs, &sid).join("questions.json");
    let mut rows = question_views(store::load(docs, &path)?)?;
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
    let path = docs
        .dir()
        .join("steward")
        .join("cards")
        .join(format!("{name}.json"));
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

/// `load_ideas`: ham belge -> `Idea` kayıtları (`None` = Python'a: şekilsiz kayıt). CLI yazanları için.
pub fn ideas_records(raw: Option<Json>) -> Option<Vec<Map>> {
    records(raw, IDEA)
}

/// `load_questions`: ham belge -> `Question` kayıtları (`None` = Python'a: şekilsiz kayıt). CLI yazanları için.
pub fn questions_records(raw: Option<Json>) -> Option<Vec<Map>> {
    records(raw, QUESTION)
}
