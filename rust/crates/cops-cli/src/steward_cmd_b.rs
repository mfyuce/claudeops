//! `cops steward list|projects|cards|quota status` (CLI-2 dilim B; Python `commands/steward.py` `cmd_list`, `cmd_projects`,
//! `cmd_cards`, `cmd_quota` status kolu). YALNIZ salt okunur: Rust hiçbir dosya/DB yazmaz, alt süreç başlatmaz.
//!
//! Python'un normalizasyonu (`steward.load_projects`, `load_cards`, `ownership_index`, `steward_config`) burada birebir
//! izlenir; Python'un farklı davranabileceği her durum `None` (= Python'a devir) döner: alan türü uyuşmazlığı, bozuk belge
//! (Python kanıt yedeği yazar), `i64` dışı/sonlu olmayan sayı, dosya olmayan kart girdisi.
//!
//! Devredilenler: `cards --refresh` (API yazar), `quota check|mode|limit|...` (süreç koşar/yazar), `-s`, `-h`,
//! kısaltmalar, `--phase=X`, geçersiz faz, ek argüman.

use crate::steward_cmd::{ago, pad};
use cops_ep_steward::store;
use cops_state::json::py_float_repr;
use cops_state::settings::Settings;
use cops_state::{pycompat, Json, Map, StateDocs};
use cops_steward_core::prompts;
use std::collections::BTreeSet;
use std::path::Path;

/// `steward.PHASES`.
pub const PHASES: [&str; 5] = ["idea", "planning", "planned", "paused", "done"];
const ACTIVE_PHASES: [&str; 2] = ["planning", "planned"];

/// `steward.valid_name`: `^[a-z][a-z0-9_]*(?:-[a-z0-9_]+)*$`, en çok 48 karakter.
pub fn valid_name(name: &str) -> bool {
    let word = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_';
    let mut segs = name.split('-');
    let first = segs.next().unwrap_or("").as_bytes();
    name.len() <= 48
        && first.first().is_some_and(u8::is_ascii_lowercase)
        && first.iter().all(|c| word(*c))
        && segs.all(|s| !s.is_empty() && s.bytes().all(word))
}

/// Tek belge: `Some(None)` = yok; `None` = Python'a (bozuk/vekil/`i64` dışı/sonlu olmayan sayı/açılamayan DB).
pub(crate) fn doc(docs: &StateDocs, path: &Path) -> Option<Option<Json>> {
    let d = store::load(docs, path)?;
    if d.as_ref().is_some_and(store::unsafe_number) {
        return None;
    }
    Some(d)
}

/// Dosya yok mu (Python `os.stat` hatası)? `Err` = var ama düz dosya değil (devir).
fn exists_file(path: &Path) -> Result<bool, ()> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(()),
    }
}

/// `load_projects` ham girdileri: geçerli adlı, nesne değerli kayıtlar (sırası belge sırası). Kök nesne değilse boş.
pub(crate) fn project_entries(d: Option<Json>) -> Vec<(String, Map)> {
    let Some(Json::Object(m)) = d else {
        return vec![];
    };
    m.into_iter()
        .filter_map(|(k, v)| match v {
            Json::Object(o) if valid_name(&k) => Some((k, o)),
            _ => None,
        })
        .collect()
}

struct Proj {
    name: String,
    phase: String,
    host: String,
    priority: i64,
    cadence: i64,
    last_visit: f64,
    only_task: bool,
    goal: String,
}

fn plain_int(v: Option<&Json>, default: i64) -> Option<i64> {
    match v {
        None => Some(default),
        Some(Json::Int(i)) => Some(*i),
        Some(_) => None,
    }
}

/// `coerce_bool(x) is True`.
pub(crate) fn only_task(v: Option<&Json>) -> bool {
    match v {
        Some(Json::Bool(b)) => *b,
        Some(Json::Int(i)) => *i == 1,
        Some(Json::Str(s)) => matches!(
            pycompat::lower(pycompat::strip(s)).as_str(),
            "on" | "true" | "1"
        ),
        _ => false,
    }
}

/// `normalize_host(host)`: `str(host or "").strip()`, `local` = yerel. Dize/yanlış-benzeri dışı = devir.
pub(crate) fn host_of(v: Option<&Json>) -> Option<String> {
    let h = match v {
        None => String::new(),
        Some(j) if !j.truthy() => String::new(),
        Some(Json::Str(s)) => pycompat::strip(s).to_string(),
        Some(_) => return None,
    };
    Some(if h == "local" { String::new() } else { h })
}

fn proj(name: String, m: &Map) -> Option<Proj> {
    let phase = match m.get("phase") {
        Some(Json::Str(s)) if PHASES.contains(&s.as_str()) => s.clone(),
        _ => "planned".to_string(),
    };
    let last_visit = match m.get("last_visit") {
        None | Some(Json::Null) => 0.0,
        Some(Json::Int(i)) => *i as f64,
        Some(Json::Float(f)) if f.is_finite() => *f,
        Some(_) => return None,
    };
    if last_visit.abs() > 1e12 {
        return None;
    }
    let goal = match m.get("goal") {
        None => String::new(),
        Some(Json::Str(s)) => s.clone(),
        Some(_) => return None,
    };
    Some(Proj {
        name,
        phase,
        host: host_of(m.get("host"))?,
        priority: plain_int(m.get("priority"), 3)?,
        cadence: plain_int(m.get("cadence_minutes"), 240)?,
        last_visit,
        only_task: only_task(m.get("only_task")),
        goal,
    })
}

pub(crate) fn load_projects_of(docs: &StateDocs, sid: &str) -> Option<Vec<(String, Map)>> {
    let path = store::root(docs, sid).join("projects.json");
    Some(project_entries(doc(docs, &path)?))
}

/// `load_cards()`: ad -> kart (yalnız nesne içerikli, geçerli adlı `*.json`); ada göre sıralı.
pub(crate) fn load_cards(docs: &StateDocs) -> Option<Vec<(String, Map)>> {
    let dir = docs.dir().join("steward").join("cards");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Some(vec![]); // listdir OSError
    };
    let mut names = BTreeSet::new();
    for e in rd.flatten() {
        let fname = e.file_name();
        let Some(fname) = fname.to_str() else {
            continue; // geçerli ad olamaz
        };
        if let Some(stem) = fname.strip_suffix(".json") {
            if valid_name(stem) {
                names.insert(stem.to_string());
            }
        }
    }
    let mut out = Vec::new();
    for n in names {
        let p = dir.join(format!("{n}.json"));
        exists_file(&p).ok()?; // dizin/okunamayan girdi: Python'a
        if let Some(Json::Object(c)) = doc(docs, &p)? {
            out.push((n, c));
        }
    }
    Some(out)
}

/// `card_one_liner`: `str((card or {}).get("next_step") or "")`.
fn one_liner(card: Option<&Map>) -> Option<String> {
    match card.and_then(|c| c.get("next_step")) {
        None => Some(String::new()),
        Some(j) if !j.truthy() => Some(String::new()),
        Some(Json::Str(s)) => Some(s.clone()),
        Some(_) => None,
    }
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `ownership_index(steward_ids())` sahipleri: proje -> onu gösteren kimlikler (reviewer kimliklerin `projects.json`'u
/// hesaba katılmaz). `None` = Python'a (bozuk belge).
pub(crate) fn ownership_owners(
    docs: &StateDocs,
    settings: &Settings,
) -> Option<std::collections::BTreeMap<String, Vec<String>>> {
    let ids = settings.steward_ids();
    // ownership_index(ids): diskteki kimlikler + ayardakiler
    let mut all: BTreeSet<String> = BTreeSet::new();
    all.insert("default".into());
    if let Ok(rd) = std::fs::read_dir(docs.dir().join("steward").join("stewards")) {
        for e in rd.flatten() {
            let Some(n) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if n != "default"
                && !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_lowercase())
                && e.path().is_dir()
            {
                all.insert(n);
            }
        }
    }
    all.extend(ids.iter().cloned());
    let reviewers: BTreeSet<String> = settings
        .get("stewards")
        .and_then(Json::as_object)
        .map(|m| {
            m.iter()
                .filter(|(k, v)| {
                    v.as_object().is_some_and(|o| {
                        matches!(o.get("role"), Some(Json::Str(r)) if pycompat::strip(r) == "reviewer")
                    }) && cops_state::steward_settings::valid_custom_id(k)
                })
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    // services.json bozuksa Python kanıt yedeği yazar
    let svc = docs.dir().join("steward").join("services.json");
    if exists_file(&svc).ok()? {
        doc(docs, &svc)?;
    }
    let mut owners: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for sid in &all {
        if reviewers.contains(sid) {
            continue;
        }
        let path = store::root(docs, sid).join("projects.json");
        if !exists_file(&path).ok()? {
            continue;
        }
        for (n, _) in project_entries(doc(docs, &path)?) {
            let v = owners.entry(n).or_default();
            if !v.contains(sid) {
                v.push(sid.clone());
            }
        }
    }
    Some(owners)
}

pub fn list(docs: &StateDocs, settings: &Settings) -> Option<String> {
    let ids = settings.steward_ids();
    let owners = ownership_owners(docs, settings)?;
    let mut out = format!(
        "{}{}{}{}  {}LABEL\n",
        pad("ID", 14),
        pad("AÇIK", 7),
        pad("MOD", 9),
        format_args!("{:>6}", "PROJE"),
        pad("BEYİN", 22)
    );
    for sid in &ids {
        let cfg = settings.steward_config(sid).ok()?;
        let n = load_projects_of(docs, sid)?.len();
        out.push_str(&format!(
            "{}{}{}{n:>6}  {}{}\n",
            pad(sid, 14),
            pad(
                if cfg.bool_of("enabled") {
                    "açık"
                } else {
                    "kapalı"
                },
                7
            ),
            pad(cfg.str_of("mode"), 9),
            pad(cfg.str_of("brain_name"), 22),
            cfg.str_of("label"),
        ));
    }
    let conflicts: Vec<String> = owners
        .iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(n, v)| {
            let mut v = v.clone();
            v.sort();
            format!("{n} ({})", v.join("/"))
        })
        .collect();
    if !conflicts.is_empty() {
        out.push_str(&format!(
            "uyarı: sahiplik çakışması: {}\n",
            conflicts.join(", ")
        ));
    }
    Some(out)
}

pub fn projects(docs: &StateDocs, sid: &str, phase: Option<&str>, now: f64) -> Option<String> {
    let mut rows = Vec::new();
    for (n, m) in load_projects_of(docs, sid)? {
        rows.push(proj(n, &m)?);
    }
    rows.sort_by(|a, b| (a.priority, &a.phase, &a.name).cmp(&(b.priority, &b.phase, &b.name)));
    if let Some(ph) = phase {
        rows.retain(|p| p.phase == ph);
    }
    if rows.is_empty() {
        return Some("değnekçi projesi yok — `py/cops steward import` roster'dakileri alır, `set NAME --phase ...` tek tek ekler\n".into());
    }
    let cards = load_cards(docs)?;
    let remote = rows.iter().any(|p| !p.host.is_empty());
    let hcol = if remote {
        pad("HOST", 12)
    } else {
        String::new()
    };
    let mut out = format!(
        "{}{}{hcol}{:>2} {:>5} {:>6}  NEXT / GOAL\n",
        pad("NAME", 24),
        pad("PHASE", 10),
        "P",
        "CAD",
        "VISIT"
    );
    for p in &rows {
        let card = cards.iter().find(|(n, _)| *n == p.name).map(|(_, c)| c);
        let one = one_liner(card)?;
        let nxt = if one.is_empty() { p.goal.clone() } else { one };
        let h = if remote {
            pad(if p.host.is_empty() { "local" } else { &p.host }, 12)
        } else {
            String::new()
        };
        let flag = if p.only_task { "[yalnız görev] " } else { "" };
        out.push_str(&format!(
            "{}{}{h}{:>2} {:>5} {:>6}  {flag}{}\n",
            pad(&p.name, 24),
            pad(&p.phase, 10),
            p.priority,
            p.cadence,
            ago(p.last_visit, now),
            head(&nxt, 70),
        ));
    }
    Some(out)
}

/// `float(c.get("updated_at") or 0)`: yalnız makul sayı ya da yanlış-benzeri.
fn updated_at(c: &Map) -> Option<f64> {
    match c.get("updated_at") {
        None => Some(0.0),
        Some(j) if !j.truthy() => Some(0.0),
        Some(Json::Int(i)) => Some(*i as f64),
        Some(Json::Float(f)) if f.is_finite() && f.abs() <= 1e12 => Some(*f),
        Some(_) => None,
    }
}

/// `(text, exit_code)`.
pub fn cards(docs: &StateDocs, sid: &str, name: Option<&str>, now: f64) -> Option<(String, i32)> {
    if let Some(name) = name {
        let path = docs
            .dir()
            .join("steward")
            .join("cards")
            .join(format!("{name}.json"));
        let card = match exists_file(&path) {
            Ok(true) | Ok(false) => doc(docs, &path)?,
            Err(()) => return None,
        };
        let Some(Json::Object(card)) = card else {
            return Some((
                format!("'{name}' için kart yok — py/cops steward cards --refresh {name}\n"),
                1,
            ));
        };
        if store::has_big_int(&Json::Object(card.clone())) {
            return None;
        }
        let value = serde_json::to_value(Json::Object(card.clone())).ok()?;
        let serde_json::Value::Object(vmap) = value else {
            return None;
        };
        let lines = prompts::card_lines(&vmap, true, now).ok()?;
        return Some((
            format!(
                "{}\n\n{}\n",
                lines.join("\n"),
                Json::Object(card).to_indented()
            ),
            0,
        ));
    }
    let cards = load_cards(docs)?;
    let mut projects = Vec::new();
    for (n, m) in load_projects_of(docs, sid)? {
        projects.push((n, m));
    }
    let mut out = String::new();
    if cards.is_empty() {
        out.push_str(
            "kart yok — `py/cops steward cards --refresh` (panel çalışıyorsa) ya da bir sonraki tick üretir\n",
        );
    } else {
        out.push_str(&format!(
            "{}{:>5}  {}NEXT STEP\n",
            pad("NAME", 24),
            "AGE",
            pad("", 6)
        ));
        for (n, c) in &cards {
            let flag = if c.get("stale").is_some_and(Json::truthy) {
                "bayat"
            } else if !c.get("summarized").is_none_or(Json::truthy) {
                "ham"
            } else {
                ""
            };
            let next = match c.get("next_step") {
                None => "-".to_string(),
                Some(j) if !j.truthy() => "-".to_string(),
                Some(Json::Str(s)) => s.clone(),
                Some(_) => return None,
            };
            out.push_str(&format!(
                "{}{:>5}  {}{}\n",
                pad(n, 24),
                ago(updated_at(c)?, now),
                pad(flag, 6),
                head(&next, 80)
            ));
        }
    }
    let mut missing: Vec<&str> = Vec::new();
    for (n, m) in &projects {
        let phase = match m.get("phase") {
            Some(Json::Str(s)) if PHASES.contains(&s.as_str()) => s.as_str(),
            _ => "planned",
        };
        if ACTIVE_PHASES.contains(&phase) && !cards.iter().any(|(c, _)| c == n) {
            missing.push(n);
        }
    }
    missing.sort_unstable();
    if !missing.is_empty() {
        let shown: Vec<&str> = missing.iter().take(8).copied().collect();
        out.push_str(&format!(
            "\nkartı olmayan aktif proje: {} ({}{})\n",
            missing.len(),
            shown.join(", "),
            if missing.len() > 8 { "…" } else { "" }
        ));
    }
    Some((out, 0))
}

/// f-string biçimi (`{x}`): yalnız skaler türler; liste/sözlük = devir.
fn fstr(v: Option<&Json>) -> Option<String> {
    Some(match v {
        None | Some(Json::Null) => "None".into(),
        Some(Json::Bool(true)) => "True".into(),
        Some(Json::Bool(false)) => "False".into(),
        Some(Json::Int(i)) => i.to_string(),
        Some(Json::Float(f)) if f.is_finite() => py_float_repr(*f),
        Some(Json::Str(s)) => s.clone(),
        Some(_) => return None,
    })
}

/// `x or {}` ardından `.get`: yalnız nesne ya da yanlış-benzeri.
fn dict_or_empty(v: Option<&Json>) -> Option<Map> {
    match v {
        None => Some(Map::new()),
        Some(j) if !j.truthy() => Some(Map::new()),
        Some(Json::Object(m)) => Some(m.clone()),
        Some(_) => None,
    }
}

pub fn quota_status(docs: &StateDocs, settings: &Settings, now: f64) -> Option<String> {
    let cur = match settings.get("steward_quota") {
        None => None,
        Some(j) if !j.truthy() => None,
        Some(j @ Json::Object(_)) => Some(j.clone()),
        Some(_) => return None,
    };
    if cur
        .as_ref()
        .is_some_and(|c| store::has_big_int(c) || store::unsafe_number(c))
    {
        return None;
    }
    let mut out = match &cur {
        Some(c) => format!("kota bekçisi: {}\n", c.to_compact()),
        None => "kota bekçisi: ayar yok (mode=off)\n".to_string(),
    };
    let st = doc(docs, &docs.dir().join("steward/quota.json"))?;
    match st {
        None | Some(Json::Null) => out.push_str("son okuma yok (servis henüz okumadı)\n"),
        Some(Json::Object(st)) => {
            let at = match st.get("at") {
                None => 0.0,
                Some(j) if !j.truthy() => 0.0,
                Some(Json::Int(i)) => *i as f64,
                Some(Json::Float(f)) if f.is_finite() => *f,
                Some(_) => return None,
            };
            if !(0.0..=1e11).contains(&at) {
                return None;
            }
            #[allow(clippy::cast_possible_truncation)]
            let age = (((now - at) / 60.0) as i64).max(0);
            let stamp = cops_steward_core::pyc::localtime(at)
                .format("%d.%m %H:%M")
                .to_string();
            let usage = dict_or_empty(st.get("usage"))?;
            let d = dict_or_empty(st.get("decision"))?;
            let reason = match d.get("reason") {
                None => String::new(),
                v => fstr(v)?,
            };
            out.push_str(&format!(
                "son başarılı okuma: {stamp} ({age} dk önce)  kullanılan: %{}  karar: {} (tavan {}) {reason}  durduruldu: {}\n",
                fstr(usage.get("week_pct"))?,
                fstr(d.get("action"))?,
                fstr(d.get("cap"))?,
                fstr(st.get("stopped"))?,
            ));
        }
        Some(_) => return None,
    }
    Some(out)
}
