//! C7 dilim 6: `model_watch` yürütücüsü (Python `model_watch.compare/scan/run` + `periodic.run_model_watch`). Günlük model kataloğu taraması:
//! yeni açılan modeller özette bildirilir, OTOMATİK eklenmez; ilk koşu yalnız taban çizgisi yazar; kaybolan model silinmez, `gone` olur.
//! Sağlayıcı listesi dışarıdan (`fetch`) gelir: gerçek bağ copsd'de (`cops-providers` `Providers::model_choices`), burada saf + dosya.
//! Bilinen fark: Python `merged` sözlüğü küme sırasıyla yazılır (rastgele); Rust model adlarını sıralı yazar (içerik aynı).
use cops_state::fsutil::atomic_write_json;
use cops_state::json::{Json, Map};
use cops_state::{StateDir, StateDocs};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const NAME: &str = "model_watch";
/// Python `SCAN_PROVIDERS` (sıra katalog anahtar sırasıdır).
pub const SCAN_PROVIDERS: [&str; 4] = ["agy", "codex", "ucli", "claude"];

#[derive(Debug, PartialEq)]
pub struct Compared {
    pub catalog: Json,
    pub new: BTreeMap<String, Vec<String>>,
    pub gone: BTreeMap<String, Vec<String>>,
}

fn s(v: &str) -> Json {
    Json::Str(v.to_string())
}

/// Python `x or {}` sonra `.get`: sözlük değil ama doğru değerli girdi Python'da `AttributeError` verir.
fn obj_or_empty<'a>(v: Option<&'a Json>, what: &str) -> Result<Option<&'a Map>, String> {
    match v {
        None => Ok(None),
        Some(j) if !j.truthy() => Ok(None),
        Some(Json::Object(m)) => Ok(Some(m)),
        Some(_) => Err(format!("{what} sözlük değil")),
    }
}

/// SAF: (önceki katalog, bu tarama) -> katalog + yeni + kaybolan. `prev` None = taban çizgisi (new boş).
/// Boş tarama (sağlayıcı yanıt vermedi) o sağlayıcının kaydını DEĞİŞTİRMEZ.
pub fn compare(
    prev: Option<&Json>,
    current: &[(String, Vec<String>)],
    now: f64,
) -> Result<Compared, String> {
    let old_provs: Option<&Map> = match prev {
        None => None,
        Some(p) => {
            let po = obj_or_empty(Some(p), "katalog")?;
            match po {
                None => None,
                Some(m) => obj_or_empty(m.get("providers"), "providers")?,
            }
        }
    };
    let mut providers = Map::new();
    let mut new = BTreeMap::new();
    let mut gone = BTreeMap::new();
    for (prov, models) in current {
        let old = obj_or_empty(old_provs.and_then(|m| m.get(prov)), "sağlayıcı kaydı")?;
        let known: Map = match old {
            Some(o) => obj_or_empty(o.get("models"), "models")?
                .cloned()
                .unwrap_or_default(),
            None => Map::new(),
        };
        if models.is_empty() {
            let mut e = Map::new();
            e.insert("models".into(), Json::Object(known));
            e.insert("ok".into(), Json::Bool(false));
            providers.insert(prov.clone(), Json::Object(e));
            continue;
        }
        let seen: BTreeSet<&String> = models.iter().collect();
        if prev.is_some() && old.is_some() {
            let fresh: Vec<String> = seen
                .iter()
                .filter(|m| !known.contains_key(m.as_str()))
                .map(|m| (*m).clone())
                .collect();
            if !fresh.is_empty() {
                new.insert(prov.clone(), fresh);
            }
            let mut lost: Vec<String> = known
                .iter()
                .filter(|(m, st)| st.as_str() == Some("present") && !seen.contains(m))
                .map(|(m, _)| m.clone())
                .collect();
            lost.sort();
            if !lost.is_empty() {
                gone.insert(prov.clone(), lost);
            }
        }
        let all: BTreeSet<&String> = known.keys().chain(seen.iter().copied()).collect();
        let mut merged = Map::new();
        for m in all {
            merged.insert(
                m.clone(),
                s(if seen.contains(m) { "present" } else { "gone" }),
            );
        }
        let mut e = Map::new();
        e.insert("models".into(), Json::Object(merged));
        e.insert("ok".into(), Json::Bool(true));
        providers.insert(prov.clone(), Json::Object(e));
    }
    let mut cat = Map::new();
    cat.insert("checked_at".into(), Json::Float(now));
    cat.insert("providers".into(), Json::Object(providers));
    Ok(Compared {
        catalog: Json::Object(cat),
        new,
        gone,
    })
}

fn join_map(m: &BTreeMap<String, Vec<String>>) -> String {
    m.iter()
        .map(|(p, v)| format!("{p}: {}", v.join(", ")))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Python `run_model_watch` iletisi.
pub fn message(
    baseline: bool,
    new: &BTreeMap<String, Vec<String>>,
    gone: &BTreeMap<String, Vec<String>>,
    apply: bool,
) -> String {
    let mut msg = if baseline {
        "taban çizgisi yazıldı (ilk tarama, bildirim yok)".to_string()
    } else if !new.is_empty() {
        format!(
            "YENİ MODEL: {} (otomatik eklenmedi: elle 'Reply OK' yoklaması + label kanıtı)",
            join_map(new)
        )
    } else {
        "yeni model yok".to_string()
    };
    if !gone.is_empty() {
        msg.push_str(" | kaybolan: ");
        msg.push_str(&join_map(gone));
    }
    if !apply {
        msg.push_str(" (plan)");
    }
    msg
}

#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub new: BTreeMap<String, Vec<String>>,
    pub gone: BTreeMap<String, Vec<String>>,
    pub baseline: bool,
    pub catalog: Json,
}

/// Python `model_watch.run`: katalog dosyasını okur, tarar, karşılaştırır; `apply` ise yazar (0600) ve `ucli` canlı listesinden
/// `instances` `model_gone` işaretini günceller (claude/agy/codex yanlış işaret üretir, yalnız Evren/ucli).
pub fn run(
    dir: &StateDir,
    fetch: &dyn Fn(&str) -> Vec<String>,
    apply: bool,
    now: f64,
) -> Result<Outcome, String> {
    let path = dir.join("model_catalog.json");
    let prev = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| Json::parse(&t).ok())
        .filter(|j| !matches!(j, Json::Null));
    let current: Vec<(String, Vec<String>)> = SCAN_PROVIDERS
        .iter()
        .map(|n| {
            let mut v: Vec<String> = fetch(n).into_iter().filter(|m| !m.is_empty()).collect();
            v.shrink_to_fit();
            ((*n).to_string(), v)
        })
        .collect();
    let res = compare(prev.as_ref(), &current, now)?;
    if apply {
        if let Err(e) = atomic_write_json(&path, &res.catalog, Some(0o600)) {
            eprintln!("copsd: model_watch katalog yazılamadı: {e}");
        }
        mark_gone(dir, &res.catalog);
    }
    Ok(Outcome {
        new: res.new,
        gone: res.gone,
        baseline: prev.is_none(),
        catalog: res.catalog,
    })
}

/// Yalnız `ucli` ve yalnız `ok` ise: `instances` kayıtlarına `model_gone` (silmez).
fn mark_gone(dir: &StateDir, catalog: &Json) {
    let Some(u) = catalog
        .get("providers")
        .and_then(|p| p.get("ucli"))
        .filter(|u| u.get("ok").and_then(Json::as_bool) == Some(true))
    else {
        return;
    };
    let present: HashSet<String> = u
        .get("models")
        .and_then(Json::as_object)
        .map(|m| {
            m.iter()
                .filter(|(_, st)| st.as_str() == Some("present"))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    let live: HashMap<String, HashSet<String>> = HashMap::from([("ucli".to_string(), present)]);
    let docs = StateDocs::new(dir.clone());
    if let Err(e) = cops_state::instances::Instances::new(&docs).mark_models_gone(&live) {
        eprintln!("copsd: model_watch instances işaretlenemedi: {e:?}");
    }
}

/// Python `run_model_watch`: iş sonucu.
pub fn exec(
    dir: &StateDir,
    fetch: &dyn Fn(&str) -> Vec<String>,
    apply: bool,
    now: f64,
) -> crate::exec::JobResult {
    match run(dir, fetch, apply, now) {
        Ok(o) => {
            if apply && !o.new.is_empty() {
                StateDocs::new(dir.clone())
                    .diag_log(&format!("model_watch_new {}", join_map(&o.new)));
            }
            crate::exec::JobResult {
                ok: true,
                msg: message(o.baseline, &o.new, &o.gone, apply),
                applied: apply,
            }
        }
        Err(e) => crate::exec::JobResult {
            ok: false,
            msg: format!("hata: {e}"),
            applied: apply,
        },
    }
}
