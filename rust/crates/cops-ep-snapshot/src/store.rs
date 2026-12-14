//! `snapshot.py`: geçmiş listesi (`snapshots` belgesi), `save_snapshot`, `get_snapshot`, `load_latest_snapshot`.
use cops_state::fsutil::FileLock;
use cops_state::pycompat::{str_or_empty, strip};
use cops_state::statedocs::Read;
use cops_state::{Json, Map, StateDocs};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const MAX_SNAPSHOTS: usize = 50;
const DOC: &str = "snapshots";

pub(crate) fn path(docs: &StateDocs) -> PathBuf {
    docs.dir().join("snapshots.json")
}

/// `snapshot._load_all`: `None` = Python'a bırak (bozuk/okunamayan dosya, eski `last_snapshot.json` göçü).
pub fn load_all(docs: &StateDocs) -> Option<Vec<Json>> {
    let p = path(docs);
    match docs.read(DOC, &p) {
        Read::Value(Json::Array(a)) | Read::Lossy(Json::Array(a)) => {
            Some(a.into_iter().filter(|s| s.as_object().is_some()).collect())
        }
        Read::Missing if !p.exists() && !docs.dir().join("last_snapshot.json").exists() => {
            Some(Vec::new())
        }
        _ => None,
    }
}

/// `normalize_mirrors`: host+ada göre sıralı, tekil `(host, ad)` listesi. `None` = Python'da istisna/farklı yorum.
pub(crate) fn normalize_mirrors(v: Option<&Json>) -> Option<Vec<(String, String)>> {
    let rows = match v {
        None | Some(Json::Null) => &[][..],
        Some(Json::Array(a)) => a.as_slice(),
        _ => return None,
    };
    let mut found = BTreeMap::new();
    for m in rows {
        let Some(o) = m.as_object() else { continue };
        let text = |k: &str| -> Option<String> {
            match o.get(k) {
                None | Some(Json::Null) => Some(String::new()),
                Some(Json::Str(_)) => Some(strip(&str_or_empty(o.get(k))).to_string()),
                _ => None,
            }
        };
        let (host, name) = (text("host")?, text("name")?);
        if !host.is_empty() && !name.is_empty() {
            found.insert((host.clone(), name.clone()), (host, name));
        }
    }
    Some(found.into_values().collect())
}

pub(crate) fn mirrors_json(m: &[(String, String)]) -> Json {
    Json::Array(
        m.iter()
            .map(|(h, n)| {
                let mut o = Map::new();
                o.insert("host".into(), Json::Str(h.clone()));
                o.insert("name".into(), Json::Str(n.clone()));
                Json::Object(o)
            })
            .collect(),
    )
}

fn key(e: &Json) -> String {
    let f = |k: &str| e.get(k).cloned().unwrap_or(Json::Null).to_compact();
    [
        f("name"),
        f("cwd"),
        f("model"),
        f("permission_mode"),
        f("effort"),
        f("cli"),
    ]
    .join("\u{1}")
}

/// `_same_sessions`: çoklu küme eşitliği (sıradan bağımsız). Öğelerden biri nesne değilse `None`.
pub fn same_sessions(a: &[Json], b: &[Json]) -> Option<bool> {
    if a.iter().chain(b).any(|e| e.as_object().is_none()) {
        return None;
    }
    let mut x: Vec<String> = a.iter().map(key).collect();
    let mut y: Vec<String> = b.iter().map(key).collect();
    x.sort();
    y.sort();
    Some(x == y)
}

/// `save_snapshot`. `None` = Python'a bırak (bozuk geçmiş, kilit alınamadı, yazım hatası). Dönen: yazılan (ya da
/// "closing" ve aynıysa mevcut son) kayıt.
pub fn save_snapshot(
    docs: &StateDocs,
    sessions: Vec<Json>,
    kind: &str,
    mirrors: &[(String, String)],
    now: f64,
) -> Option<Json> {
    let p = path(docs);
    // `normalize_mirrors(mirrors)`: yinelenenler düşer, `(host, ad)` sıralı.
    let norm: BTreeMap<_, _> = mirrors.iter().map(|m| (m.clone(), ())).collect();
    let mirrors: Vec<(String, String)> = norm.into_keys().collect();
    let mirrors = mirrors.as_slice();
    let _lock = FileLock::acquire(&p).ok()?;
    let mut all = load_all(docs)?;
    if kind == "closing" {
        if let Some(last) = all.last() {
            if let Some(Json::Array(ls)) = last.get("sessions") {
                if ls.iter().all(|x| x.as_object().is_some())
                    && same_sessions(ls, &sessions) == Some(true)
                    && normalize_mirrors(last.get("mirrors"))?.as_slice() == mirrors
                {
                    return all.last().cloned();
                }
            }
        }
    }
    let mut e = Map::new();
    e.insert("saved_at".into(), Json::Float(now));
    e.insert("kind".into(), Json::Str(kind.into()));
    e.insert("sessions".into(), Json::Array(sessions));
    e.insert("mirrors".into(), mirrors_json(mirrors));
    let entry = Json::Object(e);
    all.push(entry.clone());
    if all.len() > MAX_SNAPSHOTS {
        all.drain(..all.len() - MAX_SNAPSHOTS);
    }
    docs.write(DOC, &p, &Json::Array(all), None).ok()?;
    Some(entry)
}
