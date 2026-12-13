//! `cops label` yazan kipler (CLI-2; Python `commands/label_cmd.py` + `labels.py`): `NAME +x -y`, `defs add NAME [#rrggbb] [açıklama...]`,
//! `defs rm NAME`. Yazım mantığı `cops-ep-registry::labels::api_action` (`POST /api/labels` ile AYNI kod: `labels.json.lock` flock,
//! atomik 0600 yazım, bozuk girdiyi ayıklama); burada yalnız argv ayrıştırma ve Python'un çıktı metinleri. Panele istek ATILMAZ (yerel dosya).
//!
//! Python'a devir (hiçbir şey yazılmaz): `+`/`-` ile başlamayan işlem, geçersiz etiket adı, boş/`-` ile başlayan/ASCII dışı ya da denetim
//! karakterli proje adı, `--` içeren argüman listesi, `defs` için başka biçim, UTF-8 olmayan argüman.

use cops_state::{Json, Map, StateDir, StateDocs};

#[derive(Debug, Clone, PartialEq)]
pub enum WriteArgs {
    Update {
        name: String,
        add: Vec<String>,
        rem: Vec<String>,
    },
    DefAdd {
        name: String,
        color: String,
        desc: String,
    },
    DefRm(String),
}

/// `None` = Python'a (okuma kipleri `label_cmd::parse`ta).
pub fn parse(args: &[String]) -> Option<WriteArgs> {
    if args.iter().any(|a| a == "--") || args.iter().any(|a| a.chars().any(char::is_control)) {
        return None;
    }
    match args {
        [d, rest @ ..] if d == "defs" => match rest {
            [a, name, tail @ ..] if a == "add" => {
                if !crate::label_cmd::valid_name(name) {
                    return None;
                }
                let (color, desc) = match tail.first() {
                    Some(c) if c.starts_with('#') => (c.clone(), tail[1..].join(" ")),
                    _ => (String::new(), tail.join(" ")),
                };
                Some(WriteArgs::DefAdd {
                    name: name.clone(),
                    color,
                    desc,
                })
            }
            [r, name] if r == "rm" && crate::label_cmd::valid_name(name) => {
                Some(WriteArgs::DefRm(name.clone()))
            }
            _ => None,
        },
        [name, ops @ ..] if !ops.is_empty() => {
            if name.is_empty()
                || name.starts_with('-')
                || name == "defs"
                || !name.bytes().all(|b| (0x20..0x7f).contains(&b))
                || name.trim() != name.as_str()
            {
                return None;
            }
            let (mut add, mut rem) = (vec![], vec![]);
            for o in ops {
                let (sign, l) = o.split_at(o.chars().next()?.len_utf8());
                if !crate::label_cmd::valid_name(l) {
                    return None;
                }
                match sign {
                    "+" => add.push(l.to_string()),
                    "-" => rem.push(l.to_string()),
                    _ => return None,
                }
            }
            Some(WriteArgs::Update {
                name: crate::label_cmd::key_for(name),
                add,
                rem,
            })
        }
        _ => None,
    }
}

fn strs(v: &[String]) -> Json {
    Json::Array(v.iter().map(|s| Json::from(s.as_str())).collect())
}

/// `(stdout, çıkış kodu)`; yazım `claudeops_dir/labels.json`a.
pub fn run(a: &WriteArgs, claudeops_dir: &str) -> (String, i32) {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let mut body = Map::new();
    match a {
        WriteArgs::Update { name, add, rem } => {
            body.insert("name".into(), Json::from(name.as_str()));
            body.insert("add".into(), strs(add));
            body.insert("remove".into(), strs(rem));
        }
        WriteArgs::DefAdd { name, color, desc } => {
            let mut d = Map::new();
            d.insert("name".into(), Json::from(name.as_str()));
            d.insert("color".into(), Json::from(color.as_str()));
            d.insert("desc".into(), Json::from(desc.as_str()));
            body.insert("define".into(), Json::Object(d));
        }
        WriteArgs::DefRm(n) => {
            body.insert("delete".into(), Json::from(n.as_str()));
        }
    }
    let body = Json::Object(body);
    let r = cops_ep_registry::labels::api_action(&docs, &body);
    let ok = r.body.get("ok").is_some_and(Json::truthy);
    let err = r
        .body
        .get("error")
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string();
    match a {
        WriteArgs::Update { name, .. } => {
            if !ok {
                return (format!("hata: {err}\n"), 2);
            }
            let l: Vec<&str> = r
                .body
                .get("labels")
                .and_then(Json::as_array)
                .map(|v| v.iter().filter_map(Json::as_str).collect())
                .unwrap_or_default();
            let l = if l.is_empty() {
                "(etiket yok)".to_string()
            } else {
                l.join(" ")
            };
            (format!("{name}: {l}\n"), 0)
        }
        _ if ok => ("tamam\n".into(), 0),
        _ => (format!("hata: {err}\n"), 1),
    }
}
