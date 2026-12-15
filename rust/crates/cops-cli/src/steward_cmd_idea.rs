//! `cops steward [-s SID] idea "metin"` (Python `commands/steward.py` `cmd_idea` -> `sw.add_idea(source="cli")`): fikri
//! `ideas.json`a ekler (kimlik kilidi altında), `idea` günlüğü (`id`, `source=cli`), çıktı `✓ <id>`. Python'a devir: boş/`-`
//! ile başlayan metin, bozuk/şekilsiz `ideas.json`, kilit zaman aşımı, kimlik dizini yok.

use cops_ep_steward::lists::ideas_records;
use cops_ep_steward::{logwrite, posthook, store};
use cops_state::fsutil::FileLock;
use cops_state::{pycompat, Json, Map, StateDir, StateDocs};
use std::time::Duration;

const MAX_IDEA_CHARS: usize = 2000;

fn s(v: &str) -> Json {
    Json::from(v)
}

/// `None` = Python'a.
pub fn run(claudeops_dir: &str, sid: &str, text: &str) -> Option<(String, i32)> {
    if text.starts_with('-') {
        return None;
    }
    let t = pycompat::prefix_chars(pycompat::strip(text), MAX_IDEA_CHARS).to_string();
    if t.is_empty() {
        return None; // `ValueError("empty idea")`: Python izi
    }
    let docs = StateDocs::new(StateDir::at(claudeops_dir));
    let root = store::root(&docs, sid);
    if !root.is_dir() {
        return None;
    }
    let clock = posthook::clock_now()?;
    let id = format!("i{}", clock.id_suffix);
    let path = root.join("ideas.json");
    {
        let _l = FileLock::exclusive_within(&root.join(".lock"), Duration::from_secs(10)).ok()?;
        let cur = store::load(&docs, &path)?;
        let mut rows = match cur {
            None => Vec::new(),
            Some(j) if !store::has_big_int(&j) => ideas_records(Some(j))?,
            _ => return None,
        };
        let mut idea = Map::new();
        idea.insert("id".into(), s(&id));
        idea.insert("text".into(), s(&t));
        idea.insert("created_at".into(), Json::Float(clock.now));
        idea.insert("status".into(), s("new"));
        idea.insert("project".into(), s(""));
        idea.insert("source".into(), s("cli"));
        idea.insert("exported".into(), Json::Array(vec![]));
        idea.insert("reason".into(), s(""));
        rows.push(idea);
        let out = Json::Array(rows.into_iter().map(Json::Object).collect());
        let name = docs.name_for(&path);
        docs.write(&name, &path, &out, Some(0o600)).ok()?;
    }
    logwrite::log_event(
        &docs,
        &root,
        "idea",
        vec![("id", s(&id)), ("source", s("cli"))],
        &clock.stamp,
        clock.now,
    );
    Some((format!("✓ {id}\n"), 0))
}
