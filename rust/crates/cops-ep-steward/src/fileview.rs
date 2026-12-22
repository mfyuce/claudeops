//! G7 dilim 45: `GET /api/steward/{file,context,summary}` (web_steward.py `http_file`, `http_context`, `http_summary`,
//! `_read_denied`, `_safe_project_file`, `_read_head`). YEREL projeler; adı UZAK host'lu projeye çözülen istek (host-routed
//! `files/read`, `term/chat`) Python'a bırakılır (`None`). Hiçbir şey yazmaz.
use crate::getports::GetPorts;
use crate::projdir::{live_fleet, project_cwd, LiveCwd};
use crate::projview::{load_card, load_projects, project_dict_single};
use crate::resolver::{build_ctx, name_host};
use crate::store;
use cops_ep_state::badge::valid_name;
use cops_state::{pycompat, Json, Map, StateDocs};
use std::io::Read;
use std::path::Path;

const DOCS: [&str; 4] = ["PLAN.md", "TODO.md", "TOBEDECIDED.md", "GOAL.md"];
const DOC_HEAD_CHARS: usize = 1500;
const MAX_FILE_READ_CHARS: i64 = 20000;

fn not_own_project() -> Json {
    store::error("not a project of this steward")
}

/// `_read_denied(name, sid)`: `Some(Some(yanıt))` = red, `Some(None)` = serbest, `None` = Python'a.
fn read_denied(docs: &StateDocs, sid: &str, name: &str) -> Option<Option<Json>> {
    if sid == "default" {
        return Some(None);
    }
    if name.contains('\n') {
        return None;
    }
    let cx = build_ctx(docs, sid)?;
    Some(
        cx.project_for_session(name)?
            .is_none()
            .then(not_own_project),
    )
}

fn universal_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Metin kipinde (UTF-8, `errors="replace"`, evrensel satır sonu) ilk `n` karakter. `None` = açılamadı/okunamadı.
fn read_chars(path: &Path, n: usize) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None; // dizin/FIFO: Python hata verir ya da bloklar
    }
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(((n + 1) * 4 + 8) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    let text = universal_newlines(&String::from_utf8_lossy(&buf));
    Some(text.chars().take(n).collect())
}

/// `_read_head(cwd, rel)`: açılamayan = `""`.
fn read_head(cwd: &str, rel: &str) -> String {
    let p = if rel.starts_with('/') {
        rel.to_string()
    } else if cwd.ends_with('/') {
        format!("{cwd}{rel}")
    } else {
        format!("{cwd}/{rel}")
    };
    read_chars(Path::new(&p), DOC_HEAD_CHARS).unwrap_or_default()
}

/// `os.path.realpath` (var olmayan kuyruk sözcüksel).
fn realpath(p: &str) -> String {
    cops_review_core::py::realpath(p)
}

/// `_safe_project_file(cwd, rel)`: `Some(Some(yol))`, `Some(None)` = dışarı çıkıyor, `None` = Python'a (NUL).
fn safe_project_file(cwd: &str, rel: &str) -> Option<Option<String>> {
    if cwd.contains('\0') || rel.contains('\0') {
        return None;
    }
    if cwd.is_empty() || rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|c| c == "..")
    {
        return Some(None);
    }
    let root = realpath(cwd);
    let joined = if root.ends_with('/') {
        format!("{root}{rel}")
    } else {
        format!("{root}/{rel}")
    };
    let full = realpath(&joined);
    let inside = full == root || full.starts_with(&format!("{root}/"));
    Some(inside.then_some(full))
}

fn local_cwd(docs: &StateDocs, ports: &dyn GetPorts, name: &str) -> Option<String> {
    project_cwd(docs, name, live_fleet(docs), || {
        Some(
            ports
                .live()?
                .into_iter()
                .map(|s| LiveCwd {
                    name: s.name,
                    cwd: s.cwd,
                })
                .collect(),
        )
    })
}

pub fn file(docs: &StateDocs, ports: &dyn GetPorts, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let name = store::stripped(raw_query, "name");
    let rel = store::stripped(raw_query, "path");
    let max = match store::param(raw_query, "max") {
        None => MAX_FILE_READ_CHARS,
        Some(v) => pycompat::parse_int(&v).map_or(MAX_FILE_READ_CHARS, |n| n.saturating_i64()),
    }
    .clamp(1, MAX_FILE_READ_CHARS) as usize;
    // ad kalıbı geçersiz olsa da (rakamla başlayan roster adı) kapı atlanmaz (Python WS-3)
    if let Some(d) = read_denied(docs, &sid, &name)? {
        return Some(d);
    }
    if valid_name(&name) && !name_host(docs, &name)?.is_empty() {
        return None; // uzak proje: host-routed files/read
    }
    let cwd = local_cwd(docs, ports, &name)?;
    let full = if cwd.is_empty() {
        None
    } else {
        safe_project_file(&cwd, &rel)?
    };
    let Some(full) = full else {
        return Some(store::error("unknown project or path outside project"));
    };
    let text = read_chars(Path::new(&full), max + 1)?; // açılamadı: Python hata metnini yazar
    let truncated = text.chars().count() > max;
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("path", Json::from(rel.as_str())),
        (
            "text",
            Json::from(text.chars().take(max).collect::<String>()),
        ),
        ("truncated", Json::Bool(truncated)),
    ]))
}

pub fn context(docs: &StateDocs, ports: &dyn GetPorts, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let name = store::stripped(raw_query, "name");
    let want = matches!(
        store::param(raw_query, "docs").as_deref(),
        Some("1" | "true")
    );
    if !valid_name(&name) {
        return Some(store::error("invalid name"));
    }
    if let Some(d) = read_denied(docs, &sid, &name)? {
        return Some(d);
    }
    let projects = load_projects(docs, &sid)?;
    if !name_host(docs, &name)?.is_empty() {
        return None; // uzak proje: host-routed okumalar
    }
    let live = ports.live()?;
    let s = live.iter().find(|x| x.name == name);
    let cwd = match s.map(|x| x.cwd.clone()).filter(|c| !c.is_empty()) {
        Some(c) => c,
        None => local_cwd(docs, ports, &name)?,
    };
    let project = match projects.get(&name) {
        Some(p) => project_dict_single(docs, p)?,
        None => Json::Null,
    };
    let mut out = Map::new();
    out.insert("ok".into(), Json::Bool(true));
    out.insert("name".into(), Json::from(name.as_str()));
    out.insert("project".into(), project);
    out.insert("cwd".into(), Json::from(cwd.as_str()));
    out.insert("running".into(), Json::Bool(s.is_some()));
    if let Some(s) = s {
        let ex = ports.last_exchange(&s.cli, &s.cwd, s.sid.as_deref())?;
        out.insert(
            "last_exchange".into(),
            if ex.truthy() { ex } else { Json::object() },
        );
        out.insert("cli".into(), Json::from(s.cli.as_str()));
        out.insert(
            "model".into(),
            s.model.as_deref().map_or(Json::Null, Json::from),
        );
    }
    if name.contains('\n') {
        return None;
    }
    let owner = build_ctx(docs, &sid)?.project_for_session(&name)?;
    let card = load_card(docs, owner.as_deref().unwrap_or(&name))?;
    if let Some(c) = &card {
        out.insert("card".into(), Json::Object(c.clone()));
        out.insert(
            "card_stale".into(),
            Json::Bool(c.get("stale").is_some_and(Json::truthy)),
        );
    }
    if card.is_none() || want {
        let mut d = Map::new();
        if !cwd.is_empty() {
            for f in DOCS {
                let t = read_head(&cwd, f);
                if !t.is_empty() {
                    d.insert(f.into(), Json::from(t));
                }
            }
        }
        out.insert("docs".into(), Json::Object(d));
    }
    let git = if !cwd.is_empty() && Path::new(&cwd).join(".git").is_dir() {
        ports.git_short(&cwd)?
    } else {
        String::new()
    };
    out.insert("git".into(), Json::from(git));
    let qpath = store::root(docs, &sid).join("questions.json");
    let qs = crate::lists::records(store::load(docs, &qpath)?, crate::lists::QUESTION)?;
    let open = qs
        .into_iter()
        .filter(|q| {
            q.get("project")
                .is_some_and(|p| p.py_eq(&Json::from(name.as_str())))
                && q.get("status")
                    .is_some_and(|s| s.py_eq(&Json::from("open")))
        })
        .map(Json::Object)
        .collect();
    out.insert("questions".into(), Json::Array(open));
    Some(Json::Object(out))
}

/// `time.strptime(date, "%Y-%m-%d")` kabul ediyor mu? `None` = emin değil (ASCII dışı rakam, boşluk).
fn date_valid(d: &str) -> Option<bool> {
    if !d.is_ascii() || d.chars().any(char::is_whitespace) {
        return None;
    }
    let parts: Vec<&str> = d.split('-').collect();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if parts.len() != 3 || !parts.iter().all(|p| digits(p)) {
        return Some(false);
    }
    let (y, m, day) = (parts[0], parts[1], parts[2]);
    if y.len() != 4 || m.len() > 2 || day.len() > 2 {
        return Some(false);
    }
    let (y, m, day): (i32, u32, u32) = (y.parse().ok()?, m.parse().ok()?, day.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || y < 1 {
        return Some(false);
    }
    Some(chrono::NaiveDate::from_ymd_opt(y, m, day).is_some())
}

pub fn summary(docs: &StateDocs, ports: &dyn GetPorts, raw_query: &str) -> Option<Json> {
    let sid = store::sid(docs, raw_query)?;
    let date = store::stripped(raw_query, "date");
    let lang = store::stripped(raw_query, "lang");
    let cfg = store::settings(docs)?.steward_config(&sid).ok()?;
    let date = if date.is_empty() { ports.today() } else { date };
    if !date_valid(&date)? {
        return Some(store::error("date must be YYYY-MM-DD"));
    }
    let lang = if lang == "tr" || lang == "en" {
        lang
    } else {
        cfg.str_of("lang").to_string()
    };
    let path = store::root(docs, &sid)
        .join("daily")
        .join(format!("{date}.md"));
    let saved = path.is_file();
    let text = ports.summary_text(&sid, &date, &lang)?;
    Some(store::object([
        ("ok", Json::Bool(true)),
        ("date", Json::from(date.as_str())),
        ("text", Json::from(text)),
        ("saved", Json::Bool(saved)),
        (
            "path",
            Json::from(if saved {
                path.to_string_lossy().into_owned()
            } else {
                String::new()
            }),
        ),
    ]))
}
