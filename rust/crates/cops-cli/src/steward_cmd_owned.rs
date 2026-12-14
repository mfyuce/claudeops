//! `cops steward [-s SID] owned [show | set PROJE OTURUM | clear PROJE]` (L2; Python `commands/steward.py` `cmd_owned` +
//! `steward.owned_override`). `state.json`daki `owned` kaydını gösterir/değiştirir; `clear` kaydı SİLMEZ, "" yazar.
//! Python'a devir: eksik/boş/`-` ile başlayan argüman (kullanım mesajları), şekilsiz `state.json` alanları (`owned`
//! sözlük değil, kayıt değeri dize değil, ...), bozuk belge, kilit zaman aşımı, kimlik dizini yok.

use cops_ep_steward::{logwrite, store};
use cops_state::fsutil::FileLock;
use cops_state::{Json, Map, StateDir, StateDocs};
use cops_steward_core::pyc;
use std::time::Duration;

const MANUAL_BLOCK_KEEP: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub enum OwnedArgs {
    Show,
    Set { project: String, session: String },
    Clear { project: String },
}

/// `args`: `owned`dan SONRAKİ argümanlar.
pub fn parse(args: &[&str]) -> Option<OwnedArgs> {
    let ok = |v: &&str| !v.is_empty() && !v.starts_with('-');
    match args {
        [] | ["show"] => Some(OwnedArgs::Show),
        ["set", p, s] if ok(p) && ok(s) => Some(OwnedArgs::Set {
            project: (*p).into(),
            session: (*s).into(),
        }),
        ["clear", p] if ok(p) => Some(OwnedArgs::Clear {
            project: (*p).into(),
        }),
        _ => None,
    }
}

fn s(v: &str) -> Json {
    Json::from(v)
}

/// `owned_override`: `Some((blocked))` ve `st` yerinde güncellenir; şekilsiz belgede `None`.
fn owned_override(st: &mut Map, project: &str, session: Option<&str>) -> Option<String> {
    let mut owned = match st.get("owned") {
        None | Some(Json::Null) => Map::new(),
        Some(Json::Object(m)) => m.clone(),
        _ => return None,
    };
    let prev = match owned.get(project) {
        None | Some(Json::Null) => String::new(),
        Some(Json::Str(p)) => p.clone(),
        _ => return None,
    };
    let mut adopted = match st.get("manual_adopted") {
        Some(Json::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let changed = session != Some(prev.as_str());
    let undo = changed
        && !prev.is_empty()
        && adopted
            .get(project)
            .and_then(Json::as_object)
            .and_then(|r| r.get("session"))
            .and_then(Json::as_str)
            == Some(prev.as_str());
    owned.insert(project.to_string(), s(session.unwrap_or("")));
    let blocked = if !prev.is_empty() && changed && (session.is_none() || undo) {
        prev
    } else {
        String::new()
    };
    if !blocked.is_empty() {
        let mut block = match st.get("manual_block") {
            Some(Json::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let mut names: Vec<Json> = match block.get(project) {
            Some(Json::Array(old)) => old
                .iter()
                .filter(|n| n.as_str() != Some(blocked.as_str()))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        names.push(s(&blocked));
        let skip = names.len().saturating_sub(MANUAL_BLOCK_KEEP);
        block.insert(project.to_string(), Json::Array(names.split_off(skip)));
        st.insert("manual_block".into(), Json::Object(block));
    }
    if changed && adopted.shift_remove(project).is_some() {
        st.insert("manual_adopted".into(), Json::Object(adopted));
    }
    st.insert("owned".into(), Json::Object(owned));
    Some(blocked)
}

/// `None` = Python'a. `(stdout, çıkış kodu)`.
pub fn run(claudeops_dir: &str, sid: &str, a: &OwnedArgs, now: f64) -> Option<(String, i32)> {
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let root = store::root(&docs, sid);
    if !root.is_dir() {
        return None;
    }
    let path = root.join("state.json");
    let mut blocked = String::new();
    let st;
    {
        let _l = FileLock::exclusive_within(&root.join(".lock"), Duration::from_secs(10)).ok()?;
        let mut cur = match store::load(&docs, &path)? {
            None => Map::new(),
            Some(Json::Object(m)) if !store::has_big_int(&Json::Object(m.clone())) => m,
            _ => return None,
        };
        match a {
            OwnedArgs::Show => {}
            OwnedArgs::Set { project, session } => {
                blocked = owned_override(&mut cur, project, Some(session))?;
            }
            OwnedArgs::Clear { project } => {
                blocked = owned_override(&mut cur, project, None)?;
            }
        }
        if !matches!(a, OwnedArgs::Show) {
            let name = docs.name_for(&path);
            docs.write(&name, &path, &Json::Object(cur.clone()), Some(0o600))
                .ok()?;
        }
        st = cur;
    }
    let owned = match st.get("owned") {
        None | Some(Json::Null) => Map::new(),
        Some(Json::Object(m)) => m.clone(),
        _ => return None,
    };
    let mut rows: Vec<(&String, String)> = Vec::new();
    for (p, v) in &owned {
        let text = match v {
            Json::Null => String::new(),
            Json::Str(t) => t.clone(),
            _ => return None,
        };
        rows.push((p, text));
    }
    rows.sort();
    let how_project = match a {
        OwnedArgs::Show => None,
        OwnedArgs::Set { project, .. } => Some((project, "human_set")),
        OwnedArgs::Clear { project } => Some((project, "human_clear")),
    };
    if let Some((project, how)) = how_project {
        let name = owned.get(project).and_then(Json::as_str).unwrap_or("");
        let stamp = pyc::localtime(now).format("%Y-%m-%dT%H:%M:%S").to_string();
        logwrite::log_event(
            &docs,
            &root,
            "owned",
            vec![("project", s(project)), ("name", s(name)), ("how", s(how))],
            &stamp,
            now,
        );
    }
    let seeded = if st.get("owned_seeded").is_some_and(Json::truthy) {
        "evet"
    } else {
        "hayır"
    };
    let mut out = String::new();
    if !blocked.is_empty() {
        out.push_str(&format!(
            "'{blocked}' bir daha boşta kaldı diye kendiliğinden izlemeye alınmaz\n"
        ));
    }
    out.push_str(&format!("tohumlandı: {seeded}\n"));
    for (p, v) in rows {
        let shown = if v.is_empty() {
            "- (izlenen yok; çalışan oturum sahibin)"
        } else {
            v.as_str()
        };
        out.push_str(&format!("  {p:20} {shown}\n"));
    }
    Some((out, 0))
}
