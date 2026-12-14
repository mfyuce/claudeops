//! `cops steward [-s SID] import [--phase P] [--cadence N]` (Python `commands/steward.py` `cmd_import`): roster'daki, kimliğin
//! kaydında olmayan her projeyi `upsert_project(phase, cadence_minutes)` ile ekler; başka kimliğin projesi ya da rezerve ad
//! ATLANIR (sayılır). Rust'ta: tek kilit altında toplu yazım; `-s` reviewer, yinelenen roster adı, nesne olmayan kayıt,
//! `state.json` `no_work_paused` kaydı olan ad, bozuk belge/roster, `-` ile başlayan ya da 6 haneden uzun sayı: Python'a.

use crate::steward_cmd_set::reserved;
use cops_ep_steward::post::{discover_ids, normalize_project, reviewer_ids};
use cops_ep_steward::store;
use cops_state::fsutil::FileLock;
use cops_state::roster::Roster;
use cops_state::{Json, Map, StateDir, StateDocs};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct ImportArgs {
    pub phase: String,
    pub cadence: i64,
}

/// `args`: `import`tan SONRAKİ argümanlar.
pub fn parse(args: &[&str]) -> Option<ImportArgs> {
    let mut a = ImportArgs {
        phase: "planned".into(),
        cadence: 240,
    };
    let (mut seen_p, mut seen_c) = (false, false);
    let mut rest = args;
    while let Some((opt, tail)) = rest.split_first() {
        let (val, tail) = tail.split_first()?;
        match *opt {
            "--phase" if !seen_p && crate::steward_cmd_b::PHASES.contains(val) => {
                a.phase = (*val).to_string();
                seen_p = true;
            }
            "--cadence"
                if !seen_c
                    && !val.is_empty()
                    && val.len() <= 6
                    && val.bytes().all(|b| b.is_ascii_digit()) =>
            {
                a.cadence = val.parse().ok()?;
                seen_c = true;
            }
            _ => return None,
        }
        rest = tail;
    }
    Some(a)
}

/// `None` = Python'a.
pub fn run(claudeops_dir: &str, sid: &str, a: &ImportArgs, now: f64) -> Option<(String, i32)> {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let settings = store::settings(&docs)?;
    if reviewer_ids(&settings).contains(sid) {
        return None;
    }
    let root = store::root(&docs, sid);
    if !root.is_dir() {
        return None;
    }
    let path = root.join("projects.json");
    let entries = Roster::new(&docs).entries().ok()?;
    let mut names: Vec<&str> = Vec::new();
    for e in &entries {
        if names.contains(&e.name.as_str()) {
            return None; // yinelenen ad: Python iki kez yükseltir
        }
        names.push(&e.name);
    }
    let (mut added, mut skipped) = (0usize, 0usize);
    {
        let _o = FileLock::exclusive_within(
            &docs.dir().join("steward/.ownership.lock"),
            Duration::from_secs(10),
        )
        .ok()?;
        let _l = FileLock::exclusive_within(&root.join(".lock"), Duration::from_secs(10)).ok()?;
        let cur = match store::load(&docs, &path)? {
            None => Map::new(),
            Some(Json::Object(m)) if !store::has_big_int(&Json::Object(m.clone())) => m,
            _ => return None,
        };
        if cur.values().any(|v| v.as_object().is_none()) {
            return None;
        }
        let no_work = match store::load(&docs, &root.join("state.json"))? {
            None => Map::new(),
            Some(Json::Object(st)) => match st.get("no_work_paused") {
                None | Some(Json::Null) => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                _ => return None,
            },
            Some(_) => return None,
        };
        let reviewers = reviewer_ids(&settings);
        let others: Vec<String> = discover_ids(&docs.dir().join("steward"))
            .into_iter()
            .filter(|o| o != sid && !reviewers.contains(o))
            .collect();
        let mut other_names = std::collections::BTreeSet::new();
        for o in &others {
            let p = store::root(&docs, o).join("projects.json");
            if let Some(Json::Object(m)) = store::load(&docs, &p)? {
                other_names.extend(m.keys().cloned());
            }
        }
        let mut new_names = Vec::new();
        for e in &entries {
            if cur.contains_key(&e.name) || !crate::steward_cmd_b::valid_name(&e.name) {
                continue;
            }
            if other_names.contains(&e.name) || reserved(&docs, &settings, &e.name)? {
                skipped += 1;
                continue;
            }
            if no_work.contains_key(&e.name) {
                return None;
            }
            new_names.push(e.name.clone());
        }
        if !new_names.is_empty() {
            let mut out = Map::new();
            for (n, rec) in &cur {
                out.insert(
                    n.clone(),
                    Json::Object(normalize_project(n, rec.as_object()?)?),
                );
            }
            for n in &new_names {
                let mut rec = Map::new();
                rec.insert("created_at".into(), Json::Float(now));
                let mut rec = normalize_project(n, &rec)?;
                rec.insert("phase".into(), Json::from(a.phase.as_str()));
                rec.insert("cadence_minutes".into(), Json::Int(a.cadence));
                rec.insert("updated_at".into(), Json::Float(now));
                out.insert(n.clone(), Json::Object(rec));
                added += 1;
            }
            let pname = docs.name_for(&path);
            docs.write(&pname, &path, &Json::Object(out), Some(0o600))
                .ok()?;
        }
    }
    let flag = if sid == "default" {
        String::new()
    } else {
        format!(" -s {sid}")
    };
    let mut text = format!(
        "{added} proje eklendi (faz={}, cadence={} dk); amaç/tür için: py/cops steward{flag} set NAME --goal ...",
        a.phase, a.cadence
    );
    if skipped > 0 {
        text.push_str(&format!(
            "  ({skipped} proje başka kimliğin ya da rezerve: atlandı)"
        ));
    }
    text.push('\n');
    Some((text, 0))
}
