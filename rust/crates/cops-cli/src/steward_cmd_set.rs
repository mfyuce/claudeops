//! `cops steward [-s SID] set NAME [--phase --kind --goal --priority --cadence --note --model --effort --only-task]`
//! (CLI-2 B sınıfı; Python `commands/steward.py` `cmd_set` yerel kolu = `sw.upsert_project`).
//!
//! Rust'ta YALNIZ: mevcut proje, tam uzun seçenek adları, değerler `-` ile başlamaz, `priority/cadence` = 1-6 ASCII rakam,
//! reviewer olmayan kimlik, adın başka kimlikte olmadığı, roster/`state.json` okunabilir. Yazım `.ownership.lock` +
//! kimlik kilidi altında; kalan kayıtlar `Project`e göre normalleşir (`post::normalize_project`, `note` ucuyla aynı).
//! Python'a devir (argv aynen, hiçbir şey yazılmadan): yeni proje (rezerve ad denetimi), `--host/--force/--append-note/
//! --port`, kısaltılmış/yinelenen seçenek, geçersiz faz/tür/`on|off`, faz değişince `no_work_paused` kaydı ya da
//! `paused|done -> planned|planning` (etiket temizliği), bozuk belge, kilit zaman aşımı.

use cops_ep_steward::post::{discover_ids, normalize_project, reviewer_ids};
use cops_ep_steward::{logwrite, store};
use cops_state::fsutil::FileLock;
use cops_state::roster::Roster;
use cops_state::{pycompat, Json, Map, StateDir, StateDocs};
use cops_steward_core::pyc;
use std::time::Duration;

const KINDS: [&str; 4] = ["book", "article", "software", "other"];
const MAX_NOTE_CHARS: usize = 4000;
const LOCK_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SetArgs {
    pub name: String,
    pub phase: Option<String>,
    pub kind: Option<String>,
    pub goal: Option<String>,
    pub priority: Option<i64>,
    pub cadence: Option<i64>,
    pub note: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub only_task: Option<bool>,
}

fn small_int(v: &str) -> Option<i64> {
    (!v.is_empty() && v.len() <= 6 && v.bytes().all(|b| b.is_ascii_digit()))
        .then(|| v.parse().ok())
        .flatten()
}

/// `args`: `set`ten SONRAKİ argümanlar. `None` = Python'a.
pub fn parse(args: &[&str]) -> Option<SetArgs> {
    let (name, mut rest) = args.split_first()?;
    if name.starts_with('-') || !crate::steward_cmd_b::valid_name(name) {
        return None;
    }
    let mut a = SetArgs {
        name: (*name).to_string(),
        ..SetArgs::default()
    };
    while let Some((opt, tail)) = rest.split_first() {
        let (val, tail) = tail.split_first()?;
        if val.starts_with('-') {
            return None; // argparse seçenek/negatif sayı yorumu
        }
        let v = (*val).to_string();
        let dup = match *opt {
            "--phase" => a.phase.replace(v).is_some(),
            "--kind" => a.kind.replace(v).is_some(),
            "--goal" => a.goal.replace(v).is_some(),
            "--note" => a.note.replace(v).is_some(),
            "--model" => a.model.replace(v).is_some(),
            "--effort" => a.effort.replace(v).is_some(),
            "--priority" => a.priority.replace(small_int(val)?).is_some(),
            "--cadence" => a.cadence.replace(small_int(val)?).is_some(),
            "--only-task" => a
                .only_task
                .replace(match *val {
                    "on" => true,
                    "off" => false,
                    _ => return None,
                })
                .is_some(),
            _ => return None,
        };
        if dup {
            return None;
        }
        rest = tail;
    }
    if a.phase
        .as_deref()
        .is_some_and(|p| !crate::steward_cmd_b::PHASES.contains(&p))
        || a.kind.as_deref().is_some_and(|k| !KINDS.contains(&k))
    {
        return None;
    }
    Some(a)
}

fn s(v: &str) -> Json {
    Json::from(v)
}

/// `None` = Python'a. `(stdout, çıkış kodu)`.
pub fn run(claudeops_dir: &str, sid: &str, a: &SetArgs, now: f64) -> Option<(String, i32)> {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let settings = store::settings(&docs)?;
    if reviewer_ids(&settings).contains(sid) {
        return None; // `ReviewerRefused`
    }
    let root = store::root(&docs, sid);
    let path = root.join("projects.json");
    // roster önceden okunur: okunamazsa HİÇBİR şey yazılmadan Python'a
    let roster_has = Roster::new(&docs)
        .entries()
        .ok()?
        .iter()
        .any(|e| e.name == a.name);
    let load_obj = |p: &std::path::Path| -> Option<Map> {
        match store::load(&docs, p)? {
            Some(Json::Object(m)) if !store::has_big_int(&Json::Object(m.clone())) => Some(m),
            _ => None,
        }
    };
    let host;
    let out_json;
    {
        let _o = FileLock::exclusive_within(&docs.dir().join("steward/.ownership.lock"), LOCK_WAIT)
            .ok()?;
        let _l = FileLock::exclusive_within(&root.join(".lock"), LOCK_WAIT).ok()?;
        // `project_owner(name, exclude=sid)`
        let reviewers = reviewer_ids(&settings);
        for other in discover_ids(&docs.dir().join("steward")) {
            if other == sid || reviewers.contains(&other) {
                continue;
            }
            let p = store::root(&docs, &other).join("projects.json");
            match store::load(&docs, &p)? {
                Some(Json::Object(m)) if m.contains_key(&a.name) => return None,
                _ => {}
            }
        }
        let cur = load_obj(&path)?;
        if !cur.get(&a.name).is_some_and(|v| v.as_object().is_some()) {
            return None; // yeni proje: rezerve ad denetimi Python'da
        }
        let old_phase = normalize_project(&a.name, cur.get(&a.name)?.as_object()?)?
            .get("phase")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(ph) = &a.phase {
            // `_drop_no_work_record` ve `auto_remove_labels` Python'da
            if (old_phase == "paused" || old_phase == "done")
                && (ph == "planned" || ph == "planning")
            {
                return None;
            }
            match store::load(&docs, &root.join("state.json"))? {
                None => {}
                Some(Json::Object(st)) => match st.get("no_work_paused") {
                    None | Some(Json::Null) => {}
                    Some(Json::Object(m)) if !m.contains_key(&a.name) => {}
                    _ => return None,
                },
                Some(_) => return None,
            }
        }
        let mut out = Map::new();
        let mut target = None;
        for (n, rec) in &cur {
            let Some(rec) = rec
                .as_object()
                .filter(|_| crate::steward_cmd_b::valid_name(n))
            else {
                continue;
            };
            let mut rec = normalize_project(n, rec)?;
            if *n == a.name {
                if let Some(v) = &a.phase {
                    rec.insert("phase".into(), s(v));
                }
                if let Some(v) = &a.kind {
                    rec.insert("kind".into(), s(v));
                }
                if let Some(v) = &a.goal {
                    rec.insert("goal".into(), s(v));
                }
                if let Some(v) = a.priority {
                    rec.insert("priority".into(), Json::Int(v.clamp(1, 5)));
                }
                if let Some(v) = a.cadence {
                    rec.insert("cadence_minutes".into(), Json::Int(v.max(0)));
                }
                if let Some(v) = &a.note {
                    rec.insert("notes".into(), s(pycompat::prefix_chars(v, MAX_NOTE_CHARS)));
                }
                if let Some(v) = &a.model {
                    rec.insert("model".into(), s(v));
                }
                if let Some(v) = &a.effort {
                    rec.insert("effort".into(), s(v));
                }
                if let Some(v) = a.only_task {
                    rec.insert("only_task".into(), Json::Bool(v));
                }
                rec.insert("updated_at".into(), Json::Float(now));
                target = Some(rec.clone());
            }
            out.insert(n.clone(), Json::Object(rec));
        }
        let target = target?;
        host = target
            .get("host")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        out_json = Json::Object(target).to_indented();
        let name = docs.name_for(&path);
        docs.write(&name, &path, &Json::Object(out), Some(0o600))
            .ok()?;
    }
    let fields: Vec<Json> = [
        ("phase", a.phase.is_some()),
        ("kind", a.kind.is_some()),
        ("goal", a.goal.is_some()),
        ("priority", a.priority.is_some()),
        ("cadence_minutes", a.cadence.is_some()),
        ("notes", a.note.is_some()),
        ("model", a.model.is_some()),
        ("effort", a.effort.is_some()),
        ("only_task", a.only_task.is_some()),
    ]
    .iter()
    .filter(|(_, set)| *set)
    .map(|(k, _)| s(k))
    .collect();
    let stamp = pyc::localtime(now).format("%Y-%m-%dT%H:%M:%S").to_string();
    logwrite::log_event(
        &docs,
        &root,
        "project_set",
        vec![
            ("name", s(&a.name)),
            ("fields", Json::Array(fields)),
            ("source", s("cli")),
        ],
        &stamp,
        now,
    );
    let mut text = format!("{out_json}\n");
    if !host.is_empty() {
        text.push_str(&format!(
            "not: '{}' uzak proje ({host}): roster'ı o host'ta, panel denetler (yerel roster'a bakılmadı).\n",
            a.name
        ));
    } else if !roster_has {
        text.push_str(&format!(
            "uyarı: '{}' roster'da yok — değnekçi oturum açamaz. Panelden kaydet ya da beyne steward_register_project yaptır (klasör + GOAL.md + roster).\n",
            a.name
        ));
    }
    Some((text, 0))
}
