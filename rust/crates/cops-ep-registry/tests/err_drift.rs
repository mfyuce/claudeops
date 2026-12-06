//! ERR kataloğu sürüklenme testi: gömülü `err_catalog.json` Python `web.ERR` ile aynı (anahtar sırası dahil) ve her
//! şablon her dilde Python `str.format` ile aynı metni üretir.
mod common;
use common::Env;
use cops_ep_registry::err::{err, keys, msg, ErrFmt};
use cops_state::Json;

const DUMP: &str = r#"
import re
from claudeops.commands import web as w
out = {"cat": w.ERR, "fmt": {}}
vals = {"limit_mb": "12.5", "timeout": "2.5"}
for k, v in w.ERR.items():
    for lang in ("tr", "en"):
        names = re.findall(r"\{([a-z_]+)(?::\.0f)?\}", v[lang])
        kw = {n: (float(vals[n]) if n in vals else "<" + n + "ş>") for n in names}
        out["fmt"][k + "|" + lang] = [{n: x for n, x in kw.items()}, v[lang].format(**kw)]
print(json.dumps(out, ensure_ascii=False))
"#;

#[test]
fn catalog_and_formatting_match_python() {
    let e = Env::new();
    let py = Json::parse(e.py("files", DUMP).trim_end()).unwrap();
    let cat = py.get("cat").unwrap();
    let embedded = Json::parse(include_str!("../src/err_catalog.json")).unwrap();
    assert_eq!(
        embedded.to_compact(),
        cat.to_compact(),
        "katalog sürüklendi: err.rs başlığındaki komutla yenile"
    );
    assert_eq!(keys().len(), cat.as_object().unwrap().len());
    let fmt = py.get("fmt").and_then(Json::as_object).unwrap();
    assert_eq!(fmt.len(), 2 * keys().len());
    for (id, ent) in fmt {
        let (key, lang) = id.split_once('|').unwrap();
        let arr = ent.as_array().unwrap();
        let kw = arr[0].as_object().unwrap();
        let owned: Vec<(String, String)> = kw
            .iter()
            .map(|(k, v)| {
                let s = match v.as_str() {
                    Some(s) => s.to_string(),
                    None => v.to_compact(),
                };
                (k.clone(), s)
            })
            .collect();
        let args: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            msg(lang, key, &args).unwrap(),
            arr[1].as_str().unwrap(),
            "{id}"
        );
    }
}

#[test]
fn err_shape_and_failures() {
    let r = err("en", "already_registered", &[("name", "a")]).unwrap();
    assert_eq!(
        r.get("code").and_then(Json::as_str),
        Some("already_registered")
    );
    assert_eq!(r.get("ok"), Some(&Json::Bool(false)));
    assert_eq!(
        err("tr", "yok-anahtar", &[]),
        Err(ErrFmt::UnknownKey("yok-anahtar".into()))
    );
    assert_eq!(
        msg("tr", "already_registered", &[]),
        Err(ErrFmt::MissingArg("name".into()))
    );
}
