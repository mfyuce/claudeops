//! C8d dilim 37: `http_idea_export` (fikri projenin `TODO.md`/`TOBEDECIDED.md` dosyasına yaz) + yerel `_append_idea_item` + `_idea_project`.
//! Uzak projeler `tododoc::remote_append_idea` ile (host-routed okuma/yazma); yerel klasör `cwd_of` ile çözülür (uzak projede ASLA yerel
//! dosya). Durum yazımı `StoreWriter::record_idea_export` + olay günlüğü. Anahtar KAPALI: canlı bağ yok.
use crate::remotesess::RemoteIo;
use crate::storewrite::StoreWriter;
use crate::tododoc::{idea_appended, remote_append_idea, DocEnv};
use cops_state::Json;
use cops_steward_core::types::{Idea, Project};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::path::Path;

fn jv(v: &Value) -> Json {
    Json::parse(&v.to_string()).unwrap_or(Json::Null)
}

/// py `_EXPORT_FILES`.
pub fn export_file(kind: &str) -> Option<&'static str> {
    match kind {
        "todo" => Some("TODO.md"),
        "tbd" => Some("TOBEDECIDED.md"),
        _ => None,
    }
}

/// `re.match(r"^(.*?)\d{8}(?:_\d+)?$", cand)` grup 1 (`$` sondaki tek `\n`den önce de eşleşir).
fn derived_prefix(cand: &str) -> Option<&str> {
    for (i, _) in cand
        .char_indices()
        .chain(std::iter::once((cand.len(), ' ')))
    {
        if cand[..i].contains('\n') {
            return None;
        }
        let rest = &cand[i..];
        let rest = rest.strip_suffix('\n').unwrap_or(rest);
        let b = rest.as_bytes();
        if b.len() >= 8 && b[..8].iter().all(u8::is_ascii_digit) {
            let tail = &b[8..];
            let ok = tail.is_empty()
                || (tail[0] == b'_' && tail.len() > 1 && tail[1..].iter().all(u8::is_ascii_digit));
            if ok {
                return Some(&cand[..i]);
            }
        }
    }
    None
}

/// py `_idea_project`: fikrin bağlı olduğu değnekçi projesi ("" = yok).
pub fn idea_project(idea: &Idea, projects: &IndexMap<String, Project>) -> String {
    for cand in [&idea.project, &idea.source] {
        if projects.contains_key(cand.as_str()) {
            return cand.clone();
        }
        if let Some(p) = derived_prefix(cand) {
            if projects.contains_key(p) {
                return p.to_string();
            }
        }
    }
    String::new()
}

/// py `_append_idea_item`: `Ok(true)` = yazıldı, `Ok(false)` = fikir zaten var; `Err` = G/Ç hatası (py `OSError`).
pub fn append_idea_item(path: &Path, idea: &Idea, stamp: &str) -> Result<bool, String> {
    let text = match std::fs::read(path) {
        Ok(b) => String::from_utf8(b).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let Some(new) = idea_appended(&text, &idea.id, &idea.text, stamp) else {
        return Ok(false);
    };
    cops_state::fsutil::atomic_write_text(path, &new, None).map_err(|e| e.to_string())?;
    Ok(true)
}

/// `http_idea_export` girdileri.
pub struct ExportCtx<'a> {
    pub env: &'a DocEnv<'a>,
    pub writer: &'a StoreWriter,
    pub sid: &'a str,
    /// `steward_config(sid).mode == "observe"`
    pub observe: bool,
    /// `time.strftime("%Y-%m-%d")`
    pub stamp: &'a str,
    pub now: f64,
    /// `_project_cwd(name)` ("" = yerel klasör yok)
    pub cwd_of: &'a dyn Fn(&str) -> String,
}

fn strs(v: &[String]) -> Value {
    json!(v)
}

/// py `http_idea_export(data, sid)`.
pub fn idea_export(c: &ExportCtx<'_>, io: &mut dyn RemoteIo, data: &Value) -> Value {
    let get = |k: &str| match data.get(k) {
        Some(v) if cops_steward_core::pyc::truthy(v) => cops_steward_core::pyc::str_of(v),
        _ => String::new(),
    };
    let kind = get("kind");
    let target = {
        let t = get("target");
        if t.is_empty() {
            "project".to_string()
        } else {
            t
        }
    };
    let Some(fname) = export_file(&kind) else {
        return json!({"ok": false, "error": "kind must be todo or tbd"});
    };
    if target != "project" && target != "all" {
        return json!({"ok": false, "error": "target must be project or all"});
    }
    let reader = c.writer.reader();
    let Some(idea) = reader
        .ideas(c.sid)
        .unwrap_or_default()
        .into_iter()
        .find(|i| i.id == get("id"))
    else {
        return json!({"ok": false, "error": "unknown idea id"});
    };
    let projects = reader.projects(c.sid).unwrap_or_default();
    let mut names: Vec<String> = if target == "project" {
        Some(idea_project(&idea, &projects))
            .filter(|n| !n.is_empty())
            .into_iter()
            .collect()
    } else {
        let mut v: Vec<String> = projects.keys().cloned().collect();
        v.sort();
        v
    };
    if names.is_empty() && target == "project" && projects.len() == 1 {
        names = projects.keys().cloned().collect();
    }
    if names.is_empty() {
        return json!({"ok": false, "error": "idea has no steward project; choose target=all"});
    }
    let (mut written, mut present, mut skipped, mut would) = (vec![], vec![], vec![], vec![]);
    let mut problems = Map::new();
    let dry = get("actor") == "brain" && c.observe;
    for n in &names {
        let host = projects.get(n).map(|p| p.host.clone()).unwrap_or_default();
        if !host.is_empty() {
            let st = remote_append_idea(
                c.env, io, &host, n, fname, &idea.id, &idea.text, c.stamp, dry,
            );
            match st {
                "written" => written.push(n.clone()),
                "already" => present.push(n.clone()),
                "would" => would.push(n.clone()),
                _ => {
                    skipped.push(n.clone());
                    problems.insert(n.clone(), json!(st));
                }
            }
            continue;
        }
        let cwd = (c.cwd_of)(n);
        if cwd.is_empty() || !Path::new(&cwd).is_dir() {
            skipped.push(n.clone());
            continue;
        }
        match append_idea_item(&Path::new(&cwd).join(fname), &idea, c.stamp) {
            Ok(true) => written.push(n.clone()),
            Ok(false) => present.push(n.clone()),
            Err(_) => skipped.push(n.clone()),
        }
    }
    let remote = |mut v: Value| {
        if !problems.is_empty() {
            v["remote"] = Value::Object(problems.clone());
        }
        v
    };
    if !would.is_empty() && written.is_empty() && present.is_empty() {
        c.writer.log(
            "would:idea_export",
            vec![
                ("id", Json::from(idea.id.as_str())),
                ("kind", Json::from(kind.as_str())),
                ("target", Json::from(target.as_str())),
                ("would", jv(&strs(&would))),
                ("skipped", jv(&strs(&skipped))),
            ],
            c.now,
        );
        return remote(json!({"ok": true, "dry": true, "would": would, "skipped": skipped}));
    }
    if written.is_empty() && present.is_empty() {
        return remote(
            json!({"ok": false, "error": "no project directory found", "skipped": skipped}),
        );
    }
    let projs: Vec<String> = written.iter().chain(present.iter()).cloned().collect();
    let _ = c.writer.record_idea_export(
        &idea.id,
        &json!({"kind": kind, "target": target, "file": fname, "projects": projs, "at": c.now}),
    );
    c.writer.log(
        "idea_export",
        vec![
            ("id", Json::from(idea.id.as_str())),
            ("kind", Json::from(kind.as_str())),
            ("target", Json::from(target.as_str())),
            ("written", jv(&strs(&written))),
            ("present", jv(&strs(&present))),
            ("skipped", jv(&strs(&skipped))),
        ],
        c.now,
    );
    let mut out = json!({"ok": true, "written": written, "already": present, "skipped": skipped});
    out = remote(out);
    if !would.is_empty() {
        out["would"] = json!(would);
    }
    out
}
