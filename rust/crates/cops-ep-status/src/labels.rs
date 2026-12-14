//! `labels.py` okuma yolu: `definitions`, `assignments`, `attach`. Tek kaynak `<durum>/labels.json` (DB'ye girmez).
use crate::{load_json, object};
use cops_state::{pycompat, Json, Map, StateDocs};

const SYSTEM: &str = include_str!("system_labels.json");
const DEFAULT_COLOR: &str = "#6b7280";

fn system() -> Map {
    match Json::parse(SYSTEM) {
        Ok(Json::Object(m)) => m,
        _ => unreachable!("derleme zamanı sabiti"),
    }
}

/// `NAME_RE.fullmatch`: `[a-z0-9][a-z0-9_-]{0,31}`.
fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    let head = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    (1..=32).contains(&b.len())
        && head(&b[0])
        && b.iter().all(|c| head(c) || *c == b'_' || *c == b'-')
}

/// `_read_raw()[section]` (ham; süzgeç çağıranda).
fn section(docs: &StateDocs, key: &str) -> Map {
    load_json(&docs.dir().join("labels.json"))
        .and_then(|d| d.get(key).and_then(Json::as_object).cloned())
        .unwrap_or_default()
}

fn assign(docs: &StateDocs) -> Map {
    section(docs, "assign")
        .into_iter()
        .filter_map(|(key, v)| {
            let names: Vec<Json> = v
                .as_array()?
                .iter()
                .filter(|x| x.as_str().is_some_and(valid_name))
                .cloned()
                .collect();
            (!key.is_empty() && !names.is_empty()).then_some((key, Json::Array(names)))
        })
        .collect()
}

/// `definitions()`: sistem etiketleri önce, sonra dosyadaki geçerli tanımlar.
pub fn label_definitions(docs: &StateDocs) -> Json {
    let mut out = system();
    for (name, v) in section(docs, "defs") {
        if !valid_name(&name) || out.contains_key(&name) || v.as_object().is_none() {
            continue;
        }
        let color = v
            .get("color")
            .and_then(Json::as_str)
            .filter(|c| {
                c.strip_prefix('#')
                    .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            })
            .unwrap_or(DEFAULT_COLOR);
        let desc = pycompat::str_or_empty(v.get("desc"));
        out.insert(
            name,
            object([
                ("color", color.into()),
                ("desc", pycompat::prefix_chars(&desc, 200).into()),
                ("system", false.into()),
            ]),
        );
    }
    Json::Object(out)
}

/// `assignments()`.
pub fn label_assignments(docs: &StateDocs) -> Json {
    Json::Object(assign(docs))
}

/// `_DERIVED_RE.match(name)` birinci grubu: `^([a-z][a-z0-9]*?)(\d{8})([a-z0-9_]*)$` (`\d` Unicode; `$` sondaki tek
/// satır sonundan önce de eşleşir).
fn derived_head(name: &str) -> Option<&str> {
    let body = name.strip_suffix('\n').unwrap_or(name);
    let chars: Vec<(usize, char)> = body.char_indices().collect();
    if !chars.first()?.1.is_ascii_lowercase() {
        return None;
    }
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    for start in 1..chars.len() {
        let tail = &chars[start..];
        if tail.len() >= 8
            && tail[..8].iter().all(|(_, c)| pycompat::is_re_digit(*c))
            && tail[8..].iter().all(|(_, c)| plain(*c) || *c == '_')
        {
            return Some(&body[..chars[start].0]);
        }
        if !plain(chars[start].1) {
            return None;
        }
    }
    None
}

/// `key_for(name, blueprint)` (dize alanlar için).
pub fn label_key<'a>(name: &'a str, blueprint: Option<&'a str>) -> &'a str {
    match blueprint {
        Some(b) if !b.is_empty() => b,
        _ => derived_head(name).unwrap_or(name),
    }
}

/// `attach(rows)`: her satır nesnesine `labels` ve `label_key` ekler. Python `key_for` doğru (truthy) bir `blueprint`i
/// türüne bakmadan anahtar yapar: dize olmayan doğru skaler (sayı/true) `label_key`e AYNEN yazılır, `labels` boş kalır
/// (atama anahtarları hep dize). Doğru liste/nesne Python'da `TypeError` (unhashable) verir: Rust'ta tanımsız davranış,
/// blueprint yok sayılır. Dize olmayan doğru `name` de Python'da `TypeError`dır (Rust: boş ad).
pub fn attach_labels(docs: &StateDocs, rows: &mut [Json]) {
    let assign = assign(docs);
    for row in rows {
        let Some(m) = row.as_object_mut() else {
            continue;
        };
        let name = m.get("name").and_then(Json::as_str).unwrap_or("");
        let foreign = m
            .get("blueprint")
            .filter(|b| {
                b.as_str().is_none() && b.truthy() && !matches!(b, Json::Array(_) | Json::Object(_))
            })
            .cloned();
        let blueprint = m.get("blueprint").and_then(Json::as_str);
        let (key, labels) = match foreign {
            Some(k) => (k, Json::Array(Vec::new())),
            None => {
                let k = label_key(name, blueprint).to_string();
                let l = assign
                    .get(&k)
                    .cloned()
                    .unwrap_or_else(|| Json::Array(Vec::new()));
                (Json::from(k), l)
            }
        };
        m.insert("labels".into(), labels);
        m.insert("label_key".into(), key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_like_python() {
        for (name, want) in [
            ("ae20261101", "ae"),
            ("ae20261101_1", "ae"),
            ("a1234567890", "a"),
            ("ae20261101\n", "ae"),
            ("20261101", "20261101"),
            ("Ae20261101", "Ae20261101"),
            ("a-b20261101", "a-b20261101"),
            ("ae2026110", "ae2026110"),
            ("ae20261101X", "ae20261101X"),
        ] {
            assert_eq!(label_key(name, None), want, "{name:?}");
        }
        assert_eq!(label_key("ae20261101", Some("bp")), "bp");
        assert_eq!(label_key("ae20261101", Some("")), "ae");
    }
}
