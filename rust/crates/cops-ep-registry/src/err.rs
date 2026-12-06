//! `web.ERR` şablon kataloğu (tr/en) ve `_err`/`_msg` karşılığı. Katalog Python'dan üretilir (`err_catalog.json`);
//! `tests/err_drift.rs` tüm anahtarları ve biçimlemeyi Python kataloğuyla karşılaştırır (sürüklenme = kırmızı).
//! Yenileme: `python3 -c "import sys,json;sys.path.insert(0,'py');from claudeops.commands import web as w;
//! print(json.dumps(w.ERR,ensure_ascii=False,indent=0))" > rust/crates/cops-ep-registry/src/err_catalog.json`.
use cops_state::{Json, Map};
use std::sync::OnceLock;

fn catalog() -> &'static Map {
    static C: OnceLock<Map> = OnceLock::new();
    C.get_or_init(|| match Json::parse(include_str!("err_catalog.json")) {
        Ok(Json::Object(m)) => m,
        _ => unreachable!("derleme zamanı sabiti"),
    })
}

/// Anahtar sayısı (sürüklenme testi için).
pub fn keys() -> Vec<String> {
    catalog().keys().cloned().collect()
}

#[derive(Debug, PartialEq)]
pub enum ErrFmt {
    UnknownKey(String),
    MissingArg(String),
    BadSpec(String),
}

/// Python `tpl.format(**kw)`: `{ad}` ve `{ad:.0f}` (ondalık yuvarlama: yarıya çift, Python ile aynı); katalogda başka biçim yok.
/// `args` değerleri Python'da `str()`lenen düz metin ya da `.0f` için sayı metni.
pub fn msg(lang: &str, key: &str, args: &[(&str, &str)]) -> Result<String, ErrFmt> {
    let ent = catalog()
        .get(key)
        .and_then(Json::as_object)
        .ok_or_else(|| ErrFmt::UnknownKey(key.into()))?;
    let tpl = ent
        .get(if lang == "en" { "en" } else { "tr" })
        .and_then(Json::as_str)
        .ok_or_else(|| ErrFmt::UnknownKey(key.into()))?;
    let mut out = String::new();
    let mut rest = tpl;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let j = tail.find('}').ok_or_else(|| ErrFmt::BadSpec(tpl.into()))?;
        let (name, spec) = match tail[..j].split_once(':') {
            Some((n, s)) => (n, Some(s)),
            None => (&tail[..j], None),
        };
        let v = args
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| *v)
            .ok_or_else(|| ErrFmt::MissingArg(name.into()))?;
        match spec {
            None => out.push_str(v),
            Some(".0f") => {
                let f: f64 = v.parse().map_err(|_| ErrFmt::BadSpec(v.into()))?;
                out.push_str(&format!("{f:.0}"));
            }
            Some(s) => return Err(ErrFmt::BadSpec(s.into())),
        }
        rest = &tail[j + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `_err`: `{"ok":false,"error":<metin>,"code":<anahtar>}`.
pub fn err(lang: &str, key: &str, args: &[(&str, &str)]) -> Result<Json, ErrFmt> {
    let mut m = Map::new();
    m.insert("ok".into(), Json::Bool(false));
    m.insert("error".into(), Json::from(msg(lang, key, args)?));
    m.insert("code".into(), Json::from(key.to_string()));
    Ok(Json::Object(m))
}
