//! C8d dilim 33: `_todo_record_directive` (gönderilen eylem taşıyan direktifi hedef projenin TODO.md'sine `- [ ] (tarih, direktif <id>) <özet>`
//! olarak yaz; yerel dosya ya da uzak host-routed `files/read`+`files/write`) ve onun uzak dosya yardımcıları: `_remote_files_gate`,
//! `_remote_ref`, `_remote_read_full`, `_remote_before`, `_remote_edit_doc`. Uzak G/Ç [`RemoteIo`] ile (sahte kapı, ağ yok). Anahtar KAPALI.
use crate::remotesess::{
    key_of, named_rows, project_rows, remote_post, RemoteIo, REMOTE_INPUT_TIMEOUT_SECONDS,
};
use cops_steward_core::types::{Project, World};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::PathBuf;

type Doc = Map<String, Value>;

/// py `REMOTE_READ_BUDGET_SECONDS`.
pub const REMOTE_READ_BUDGET_SECONDS: f64 = 10.0;
/// py `_REMOTE_CREATABLE`.
pub const REMOTE_CREATABLE: &[&str] = &["TODO.md", "TOBEDECIDED.md", "DONE.md"];
/// py `_TODO_DIRECTIVE_SKIP_REASONS`.
pub const TODO_DIRECTIVE_SKIP_REASONS: &[&str] = &["restart", "review_verify"];

/// Kapı girdileri (tick anlık görüntüsü).
pub struct DocEnv<'a> {
    pub world: &'a World,
    /// `steward_config(sid).remote_actions`
    pub remote_actions: bool,
    /// `hosts.json` kayıtlı host adları
    pub known_hosts: &'a HashSet<String>,
    /// `state.owned` (proje -> izlenen oturum adı)
    pub owned: &'a Map<String, Value>,
}

fn s(r: &Doc, k: &str) -> String {
    match r.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(v) if cops_steward_core::pyc::truthy(v) => cops_steward_core::pyc::str_of(v),
        _ => String::new(),
    }
}

fn truthy(r: &Doc, k: &str) -> bool {
    r.get(k).is_some_and(cops_steward_core::pyc::truthy)
}

/// py `_remote_files_gate`.
pub fn remote_files_gate(env: &DocEnv<'_>, io: &mut dyn RemoteIo, host: &str) -> bool {
    !host.is_empty()
        && env.known_hosts.contains(host)
        && env.remote_actions
        && io.status_fresh(host).is_some()
}

/// py `_remote_folder_of`.
fn folder_of(rows: &[&Doc]) -> String {
    let live: Vec<&&Doc> = rows.iter().filter(|r| truthy(r, "running")).collect();
    if !live.is_empty() {
        return if live.len() == 1 {
            s(live[0], "cwd")
        } else {
            String::new()
        };
    }
    let folders: HashSet<String> = rows
        .iter()
        .filter(|r| truthy(r, "cwd"))
        .map(|r| s(r, "cwd"))
        .collect();
    if folders.len() == 1 {
        folders.into_iter().next().unwrap_or_default()
    } else {
        String::new()
    }
}

fn list_of(st: &Doc, k: &str) -> Vec<Doc> {
    st.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|r| r.as_object().cloned()).collect())
        .unwrap_or_default()
}

/// py `_remote_ref(host, name, sid)`: (oturumun gerçek adı, klasörü); bulunamazsa ("", "").
pub fn remote_ref(
    env: &DocEnv<'_>,
    io: &mut dyn RemoteIo,
    host: &str,
    name: &str,
    with_sid: bool,
) -> (String, String) {
    let none = (String::new(), String::new());
    let Some(st) = io.status_fresh(host) else {
        return none;
    };
    let sessions = list_of(&st, "sessions");
    let closed = list_of(&st, "closed");
    if named_rows(&sessions, name).len() > 1 {
        return none;
    }
    let all: Vec<&Doc> = sessions.iter().chain(closed.iter()).collect();
    let exact: Vec<&Doc> = all
        .iter()
        .copied()
        .filter(|r| s(r, "name") == name)
        .collect();
    if exact
        .iter()
        .any(|r| truthy(r, "running") || truthy(r, "cwd"))
    {
        let cwd = folder_of(&exact);
        return if cwd.is_empty() {
            none
        } else {
            (name.to_string(), cwd)
        };
    }
    let tracked = if with_sid {
        env.owned
            .get(name)
            .filter(|v| cops_steward_core::pyc::truthy(v))
            .map(cops_steward_core::pyc::str_of)
            .unwrap_or_default()
    } else {
        String::new()
    };
    if !tracked.is_empty() {
        if named_rows(&sessions, &tracked).len() > 1 {
            return none;
        }
        let mine: Vec<&Doc> = all
            .iter()
            .copied()
            .filter(|r| s(r, "name") == tracked)
            .collect();
        if mine
            .iter()
            .any(|r| truthy(r, "running") || truthy(r, "cwd"))
        {
            let cwd = folder_of(&mine);
            return if cwd.is_empty() { none } else { (tracked, cwd) };
        }
    }
    let key = key_of(name, host, env.world);
    if key.is_empty() {
        return none;
    }
    let live = project_rows(&sessions, host, &key, env.world);
    if !live.is_empty() {
        return if live.len() == 1 {
            (s(live[0], "name"), s(live[0], "cwd"))
        } else {
            none
        };
    }
    let closed_rows: Vec<&Doc> = closed
        .iter()
        .chain(sessions.iter().filter(|r| !truthy(r, "running")))
        .filter(|r| {
            truthy(r, "cwd") && env.world.resolve(&s(r, "name")) == ("project", key.clone())
        })
        .collect();
    let folders: HashSet<String> = closed_rows.iter().map(|r| s(r, "cwd")).collect();
    if !closed_rows.is_empty() && folders.len() == 1 {
        return (s(closed_rows[0], "name"), s(closed_rows[0], "cwd"));
    }
    none
}

/// py `_remote_read_full`: dosyanın TAMAMI; `None` = okunamadı.
pub fn remote_read_full(
    io: &mut dyn RemoteIo,
    host: &str,
    name: &str,
    path: &str,
) -> Option<String> {
    let (parsed, _status) = io.get_raw(
        host,
        "/api/files/read",
        &json!({"name": name, "path": path}),
        REMOTE_READ_BUDGET_SECONDS,
    );
    let o = parsed.as_object()?;
    if !o.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
        return None;
    }
    o.get("text").and_then(Value::as_str).map(str::to_string)
}

/// py `_remote_before`: (içerik, create mı).
fn remote_before(
    io: &mut dyn RemoteIo,
    host: &str,
    name: &str,
    path: &str,
    fname: &str,
) -> (Option<String>, bool) {
    let before = remote_read_full(io, host, name, path);
    if before.is_none() && REMOTE_CREATABLE.contains(&fname) {
        let (parsed, status) = io.get_raw(
            host,
            "/api/files/read",
            &json!({"name": name, "path": path}),
            REMOTE_READ_BUDGET_SECONDS,
        );
        if let Some(o) = parsed.as_object() {
            let not_found = o.get("code").and_then(Value::as_str) == Some("files_not_found")
                || (status == 404 && !o.get("code").is_some_and(cops_steward_core::pyc::truthy));
            if o.get("ok") == Some(&Value::Bool(false)) && not_found {
                return (Some(String::new()), true);
            }
        }
        return (None, false);
    }
    (before, false)
}

/// py `_remote_edit_doc`: `written | already | remote_denied | no_folder | remote_unreadable | remote_conflict | remote_write_failed`.
pub fn remote_edit_doc(
    env: &DocEnv<'_>,
    io: &mut dyn RemoteIo,
    host: &str,
    name: &str,
    fname: &str,
    edit: &dyn Fn(&str) -> Option<String>,
) -> &'static str {
    if !remote_files_gate(env, io, host) {
        return "remote_denied";
    }
    let (real, cwd) = remote_ref(env, io, host, name, true);
    if cwd.is_empty() {
        return "no_folder";
    }
    let name2 = if real.is_empty() {
        name.to_string()
    } else {
        real.clone()
    };
    let path = format!("{}/{fname}", cwd.trim_end_matches('/'));
    let (before, create) = remote_before(io, host, &name2, &path, fname);
    let Some(before) = before else {
        return "remote_unreadable";
    };
    let Some(new) = edit(&before) else {
        return "already";
    };
    let again = remote_read_full(io, host, &name2, &path);
    if again != if create { None } else { Some(before.clone()) } {
        return "remote_conflict";
    }
    if remote_ref(env, io, host, name, true) != (real, cwd) {
        return "no_folder";
    }
    let mut body = json!({"name": name2, "path": path, "content": new});
    if create {
        body["create"] = json!(true);
    }
    let res = remote_post(
        io,
        host,
        "/api/files/write",
        &body,
        REMOTE_INPUT_TIMEOUT_SECONDS,
    );
    if res.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
        "written"
    } else {
        "remote_write_failed"
    }
}

/// Direktif kaydı isteği.
pub struct TodoReq<'a> {
    pub project: Option<&'a Project>,
    pub text: &'a str,
    pub did: &'a str,
    pub actor: &'a str,
    pub reason: &'a str,
    /// bugünün tarihi `YYYY-MM-DD` (yerel)
    pub date: &'a str,
    /// projenin yerel klasörü (`_cwd_resolver()(p.name)`)
    pub cwd: &'a str,
}

/// py `_todo_record_directive`: `added | duplicate | skipped:<neden> | error`.
pub fn todo_record_directive(env: &DocEnv<'_>, io: &mut dyn RemoteIo, r: &TodoReq<'_>) -> String {
    if TODO_DIRECTIVE_SKIP_REASONS
        .iter()
        .any(|x| r.reason.starts_with(x))
    {
        return "skipped:system".into();
    }
    let Some(p) = r.project.filter(|_| !r.text.trim().is_empty()) else {
        return "skipped:no_local_project".into();
    };
    if r.actor == "brain"
        && (!cops_steward_core::inserts::answer_has_action(r.text)
            || cops_steward_core::watchdecide::directive_is_nudge(r.text))
    {
        return "skipped:nudge".into();
    }
    let flat = cops_steward_core::pyc::collapse_ws(r.text);
    let summary = if flat.chars().count() <= 400 {
        flat
    } else {
        format!("{}...", flat.chars().take(397).collect::<String>())
    };
    if !p.host.is_empty() {
        let res = remote_edit_doc(env, io, &p.host, &p.name, "TODO.md", &|t| {
            cops_steward_core::inserts::todo_insert_directive(t, r.did, &summary, r.date)
        });
        return match res {
            "written" => "added",
            "already" => "duplicate",
            _ => "error",
        }
        .into();
    }
    let real: Option<PathBuf> = if r.cwd.is_empty() {
        None
    } else {
        crate::todofs::doc_path(r.cwd, "TODO.md")
    };
    let Some(real) = real else {
        return "skipped:no_todo".into();
    };
    let Ok(bytes) = std::fs::read(&real) else {
        return "error".into();
    };
    let body = String::from_utf8_lossy(&bytes).into_owned();
    let Some(new) =
        cops_steward_core::inserts::todo_insert_directive(&body, r.did, &summary, r.date)
    else {
        return "duplicate".into();
    };
    use std::io::Write;
    let appended = &new[body.len()..];
    match std::fs::OpenOptions::new()
        .append(true)
        .open(&real)
        .and_then(|mut f| f.write_all(appended.as_bytes()))
    {
        Ok(()) => "added".into(),
        Err(_) => "error".into(),
    }
}

/// `_advance_candidates`in `remote_todo_of` kapanışı: uzak projenin TODO.md'si BİR kez okunur (önbellek), satır durumu `(review <id>)`;
/// okunamazsa "" (tek iletim kuralı). Kapı + klasör çözümü `_remote_files_gate` + `_remote_ref` (sid'siz).
pub struct RemoteTodo<'a> {
    pub env: &'a DocEnv<'a>,
    pub io: std::cell::RefCell<&'a mut dyn RemoteIo>,
    pub host_of: &'a dyn Fn(&str) -> String,
    pub cache: std::cell::RefCell<std::collections::HashMap<String, Option<String>>>,
}

impl RemoteTodo<'_> {
    /// py `remote_todo_of(proj, fid)`.
    pub fn status(&self, proj: &str, fid: &str) -> String {
        if !self.cache.borrow().contains_key(proj) {
            let host = (self.host_of)(proj);
            let mut io = self.io.borrow_mut();
            let mut text = None;
            if !host.is_empty() && remote_files_gate(self.env, &mut **io, &host) {
                let (real, cwd) = remote_ref(self.env, &mut **io, &host, proj, false);
                if !cwd.is_empty() {
                    let name = if real.is_empty() {
                        proj.to_string()
                    } else {
                        real
                    };
                    text = remote_read_full(
                        &mut **io,
                        &host,
                        &name,
                        &format!("{}/TODO.md", cwd.trim_end_matches('/')),
                    );
                }
            }
            self.cache.borrow_mut().insert(proj.to_string(), text);
        }
        match self.cache.borrow().get(proj).cloned().flatten() {
            Some(t) => cops_steward_core::advance::todo_status_text(&t, fid).to_string(),
            None => String::new(),
        }
    }
}

/// py `REMOTE_CARD_BUDGET_SECONDS`.
pub const REMOTE_CARD_BUDGET_SECONDS: f64 = 10.0;
/// py `_EXPORT_HEADING`.
pub const IDEA_HEADING: &str = "## Değnekçi fikirleri";

/// py `_remote_file_head`: (metin[:max_chars], kesildi mi, okundu mu). Bütçe <= 0.2 sn ya da hata = ("", false, false).
pub fn remote_file_head(
    io: &mut dyn RemoteIo,
    host: &str,
    name: &str,
    path: &str,
    max_chars: usize,
    budget: f64,
) -> (String, bool, bool) {
    if budget <= 0.2 {
        return (String::new(), false, false);
    }
    let (parsed, _status) = io.get_raw(
        host,
        "/api/files/read",
        &json!({"name": name, "path": path}),
        budget,
    );
    let Some(o) = parsed.as_object() else {
        return (String::new(), false, false);
    };
    let ok = o.get("ok").is_some_and(cops_steward_core::pyc::truthy);
    let Some(text) = o.get("text").and_then(Value::as_str).filter(|_| ok) else {
        return (String::new(), false, false);
    };
    let n = text.chars().count();
    (text.chars().take(max_chars).collect(), n > max_chars, true)
}

/// py `_remote_raw_card`: uzak projenin ham kartı (`CARD_DOCS` başları host-routed okumadan, git YOK). `None` = bilinmiyor (klasör yok, bütçe
/// bitti ya da hiçbir belge okunamadı). `mono` = `time.monotonic()` (saniye).
pub fn remote_raw_card(
    env: &DocEnv<'_>,
    io: &mut dyn RemoteIo,
    host: &str,
    name: &str,
    budget: f64,
    mono: &mut dyn FnMut() -> f64,
) -> Option<cops_steward_core::cards::RawCard> {
    use cops_steward_core::consts_gen::{CARD_DOCS, CARD_DOC_CHARS};
    let (real, cwd) = remote_ref(env, io, host, name, false);
    if cwd.is_empty() {
        return None;
    }
    let name = if real.is_empty() {
        name.to_string()
    } else {
        real
    };
    let deadline = mono() + budget;
    let mut docs: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
    let mut reads = 0;
    for d in CARD_DOCS {
        let left = deadline - mono();
        if left <= 0.2 {
            return None;
        }
        let (text, _cut, ok) = remote_file_head(
            io,
            host,
            &name,
            &format!("{}/{d}", cwd.trim_end_matches('/')),
            CARD_DOC_CHARS as usize,
            left.min(REMOTE_CARD_BUDGET_SECONDS),
        );
        if ok {
            reads += 1;
            let t = cops_steward_core::pyc::strip(&text);
            if !t.is_empty() {
                docs.insert((*d).to_string(), t.to_string());
            }
        }
    }
    (reads > 0).then(|| cops_steward_core::cards::raw_card_from_docs(&docs))
}

/// py `_idea_appended`: `text`in sonuna fikir `- [ ]` maddesi; aynı fikir kimliği zaten varsa `None`.
pub fn idea_appended(text: &str, idea_id: &str, idea_text: &str, stamp: &str) -> Option<String> {
    if text.contains(idea_id) {
        return None;
    }
    let line = format!(
        "- [ ] (değnekçi fikri {idea_id}) {}",
        cops_steward_core::pyc::collapse_ws(idea_text)
    );
    let last_head = cops_steward_core::pyc::splitlines(text)
        .into_iter()
        .rev()
        .find(|l| l.starts_with("## "))
        .unwrap_or("");
    let body = text.trim_end_matches('\n');
    Some(if last_head.starts_with(IDEA_HEADING) {
        format!("{body}\n{line}\n")
    } else {
        let pre = if body.is_empty() {
            String::new()
        } else {
            format!("{body}\n\n")
        };
        format!("{pre}{IDEA_HEADING} ({stamp})\n{line}\n")
    })
}

/// py `_remote_append_idea`: `written | already | would | denied | no_folder | unreadable | remote_conflict | write_failed`.
#[allow(clippy::too_many_arguments)]
pub fn remote_append_idea(
    env: &DocEnv<'_>,
    io: &mut dyn RemoteIo,
    host: &str,
    name: &str,
    fname: &str,
    idea_id: &str,
    idea_text: &str,
    stamp: &str,
    dry: bool,
) -> &'static str {
    if !remote_files_gate(env, io, host) {
        return "denied";
    }
    let (real, cwd) = remote_ref(env, io, host, name, false);
    if cwd.is_empty() {
        return "no_folder";
    }
    let name2 = if real.is_empty() {
        name.to_string()
    } else {
        real.clone()
    };
    if fname.contains('/') || fname.contains("..") || fname.contains('\0') {
        return "unreadable";
    }
    let path = format!("{}/{fname}", cwd.trim_end_matches('/'));
    let (before, create) = remote_before(io, host, &name2, &path, fname);
    let Some(before) = before else {
        return "unreadable";
    };
    let Some(new) = idea_appended(&before, idea_id, idea_text, stamp) else {
        return "already";
    };
    if dry {
        return "would";
    }
    if remote_read_full(io, host, &name2, &path) != if create { None } else { Some(before.clone()) }
    {
        return "remote_conflict";
    }
    if remote_ref(env, io, host, name, false) != (real, cwd) {
        return "no_folder";
    }
    let mut body = json!({"name": name2, "path": path, "content": new});
    if create {
        body["create"] = json!(true);
    }
    let res = remote_post(
        io,
        host,
        "/api/files/write",
        &body,
        REMOTE_INPUT_TIMEOUT_SECONDS,
    );
    if res.get("ok").is_some_and(cops_steward_core::pyc::truthy) {
        "written"
    } else {
        "write_failed"
    }
}

/// py `DOCS` (`http_context` belge başları).
pub const CONTEXT_DOCS: &[&str] = &["PLAN.md", "TODO.md", "TOBEDECIDED.md", "GOAL.md"];
/// py `DOC_HEAD_CHARS`.
pub const DOC_HEAD_CHARS: usize = 1500;

/// py `_remote_last_exchange`: `GET /api/term/chat?mode=last` -> `{"user","assistant"}`; okunamazsa `{}`.
pub fn remote_last_exchange(io: &mut dyn RemoteIo, host: &str, name: &str, budget: f64) -> Value {
    if budget <= 0.2 {
        return json!({});
    }
    let (parsed, _status) = io.get_raw(
        host,
        "/api/term/chat",
        &json!({"name": name, "mode": "last"}),
        budget,
    );
    let Some(o) = parsed.as_object() else {
        return json!({});
    };
    let t = |k: &str| o.get(k).is_some_and(cops_steward_core::pyc::truthy);
    if !t("ok") || !t("supported") {
        return json!({});
    }
    let g = |k: &str| match o.get(k) {
        Some(v) if cops_steward_core::pyc::truthy(v) => cops_steward_core::pyc::str_of(v),
        _ => String::new(),
    };
    json!({"user": g("user"), "assistant": g("assistant")})
}

/// py `_remote_read_context`: `{"last_exchange","docs","remote_cwd"}`; toplam `REMOTE_READ_BUDGET_SECONDS`. `mono` = `time.monotonic()`.
#[allow(clippy::too_many_arguments)]
pub fn remote_read_context(
    env: &DocEnv<'_>,
    io: &mut dyn RemoteIo,
    host: &str,
    name: &str,
    want_docs: bool,
    docs: &[&str],
    head: usize,
    mono: &mut dyn FnMut() -> f64,
) -> Value {
    let deadline = mono() + REMOTE_READ_BUDGET_SECONDS;
    let (real, cwd) = remote_ref(env, io, host, name, false);
    if real.is_empty() {
        let rows = io.rows(host).unwrap_or_default();
        let key = key_of(name, host, env.world);
        let mine = if key.is_empty() {
            0
        } else {
            project_rows(&rows, host, &key, env.world).len()
        };
        let st = io.status_any(host).unwrap_or_default();
        let mut folders: HashSet<String> = HashSet::new();
        for k in ["sessions", "closed"] {
            for r in list_of(&st, k) {
                if s(&r, "name") == name && truthy(&r, "cwd") {
                    folders.insert(s(&r, "cwd"));
                }
            }
        }
        if named_rows(&rows, name).len() > 1 || mine > 1 || folders.len() > 1 {
            return json!({"last_exchange": {}, "docs": {}, "remote_cwd": ""});
        }
    }
    let name = if real.is_empty() {
        name.to_string()
    } else {
        real
    };
    let le = remote_last_exchange(io, host, &name, deadline - mono());
    let mut out_docs = Map::new();
    if want_docs && !cwd.is_empty() {
        for d in docs {
            let (text, _cut, ok) = remote_file_head(
                io,
                host,
                &name,
                &format!("{}/{d}", cwd.trim_end_matches('/')),
                head,
                deadline - mono(),
            );
            if ok && !text.is_empty() {
                out_docs.insert((*d).to_string(), Value::String(text));
            }
        }
    }
    json!({"last_exchange": le, "docs": out_docs, "remote_cwd": cwd})
}
