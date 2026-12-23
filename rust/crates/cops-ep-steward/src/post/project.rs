//! G7 dilim 46: PROJE KAYIT uçları `POST /api/steward/{project,register}` (web_steward.py `http_project_upsert`, `http_register`,
//! `_register_remote`, `_resource_blocked`, `_prefix_warning`) ve ikisinin ortak çekirdeği `steward.upsert_project`.
//!
//! Tasarım (Python `register` yan etkili olduğundan): önce HER karar bellekte hesaplanır (`upsert(.., dry = true)`: sahip taraması,
//! rezerve ad, alan türleri, durum/fikir belgeleri); hesapta tek belirsizlik `None` (= Python'a) ve HİÇBİR yan etki yapılmaz.
//! Yan etkiler (klasör, `git init`, kaynak kopyası, `GOAL.md`, roster kaydı) Python'la AYNI sırada; en sonda gerçek yazım
//! (`dry = false`). Dış dünya [`SetPorts`]. Python'a bırakılanlar (yazım yok): çalışan oturumlu/`force` host DEĞİŞİMİ
//! (`_project_running_anywhere` + `_clear_project_state`), beynin `paused` yapması (`brain_pause_verdict` + bildirim), generic
//! kimlikte beynin üst model onay sorusu (`_upper_model_gate`), `~kullanıcı` yolları, ASCII dışı kaynak dosya adı.
use super::{discover_ids, normalize_project, reviewer_ids, s, text, Cx, LOCK_WAIT};
use crate::lists::{records, IDEA};
use crate::projview::project_dict_single;
use crate::resolver::{core_index, name_host, web_index};
use crate::setports::SetPorts;
use crate::store;
use cops_ep_state::badge::valid_name;
use cops_state::fsutil::FileLock;
use cops_state::roster::Roster;
use cops_state::{pycompat, Json, Map};
use std::path::{Path, PathBuf};

const PHASES: [&str; 5] = ["idea", "planning", "planned", "paused", "done"];
const ACTIVE_PHASES: [&str; 2] = ["planning", "planned"];
const KINDS: [&str; 4] = ["book", "article", "software", "other"];
const MAX_NOTE_CHARS: usize = 4000;
/// `MAX_RESOURCE_BYTES`.
const MAX_RESOURCE_BYTES: u64 = 50 * 1024 * 1024;

/// `os.path.splitext` (dosya adı için): baştaki noktalar uzantı sayılmaz.
fn split_ext(base: &str) -> (&str, &str) {
    let lead = base.len() - base.trim_start_matches('.').len();
    match base.rfind('.') {
        Some(i) if i > lead => base.split_at(i),
        _ => (base, ""),
    }
}

/// `filecmp.cmp(a, b, shallow=False)`: boyut ve içerik aynı mı.
fn same_content(a: &Path, b: &Path) -> std::io::Result<bool> {
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    Ok(std::fs::read(a)? == std::fs::read(b)?)
}

/// py `_copy_resource`: `src`yi `dst_dir`e kopyalar, saklanan adı döndürür. Aynı adlı FARKLI dosyanın üstüne yazılmaz
/// (`ad-2.uzantı`); içerik aynıysa (kaynak hedefin kendisi ya da ona bağ dahil) kopya yinelenmez. Hedef sembolik bağsa `None`: bağ
/// izlenmez, çağıran yolu listeler.
fn copy_resource(src: &Path, dst_dir: &Path) -> std::io::Result<Option<String>> {
    let base = src
        .file_name()
        .map(|b| b.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, ext) = split_ext(&base);
    let (mut n, mut name) = (1u32, base.clone());
    loop {
        let dst = dst_dir.join(&name);
        match std::fs::symlink_metadata(&dst) {
            Ok(m) if m.file_type().is_symlink() => {
                if n == 1 {
                    return Ok(None);
                }
            }
            Ok(m) => {
                if m.is_file() && same_content(src, &dst)? {
                    return Ok(Some(name));
                }
            }
            Err(_) => {
                std::fs::copy(src, &dst)?;
                if let Ok(m) = std::fs::metadata(src).and_then(|m| m.modified()) {
                    let _ = std::fs::File::options()
                        .write(true)
                        .open(&dst)
                        .and_then(|f| f.set_modified(m));
                }
                return Ok(Some(name));
            }
        }
        n += 1;
        name = format!("{stem}-{n}{ext}");
    }
}

/// py `_SYSTEM_DIRS`: `/proc/self/environ` düzenli dosya görünür (servis ortamı).
const SYSTEM_DIRS: [&str; 3] = ["/proc/", "/sys/", "/dev/"];

/// [`Cx::upsert`] kipi.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// Yalnız karar (yazım yok).
    Dry,
    /// Karar + yazım.
    Real,
    /// Önceden `Dry` ile karar verilmiş: salt okuma kapıları (`host_known`) yeniden sorulmaz.
    RealAfterDry,
}

/// `steward.upsert_project` başarısızlığı.
pub(super) enum Up {
    /// Python `ValueError`: gövde `{"ok": false, "error": <ileti>}`.
    Refused(String),
    /// Rust emin değil: istek Python'a (hiçbir şey yazılmadı).
    Defer,
}

/// `upsert_project` sonucu: yazılan (ya da dry-run'da yazılacak) kayıt.
pub(super) struct Done {
    pub record: Map,
}

fn defer<T>(v: Option<T>) -> Result<T, Up> {
    v.ok_or(Up::Defer)
}

/// `normalize_host`.
fn normalize_host(v: &Json) -> String {
    let h = pycompat::strip(&pycompat::str_or_empty(Some(v))).to_string();
    if h == "local" {
        String::new()
    } else {
        h
    }
}

/// `coerce_bool`: `None` = bozuk tür.
fn coerce_bool(v: &Json) -> Option<bool> {
    match v {
        Json::Bool(b) => Some(*b),
        Json::Int(0) => Some(false),
        Json::Int(1) => Some(true),
        Json::Str(t) => match pycompat::lower(pycompat::strip(t)).as_str() {
            "on" | "true" | "1" => Some(true),
            "off" | "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// `int(v)` (Python): `Ok(None)` = `ValueError`/`TypeError`, `Err` = Python'a (`OverflowError` ya da dev kayan nokta).
fn py_int(v: &Json) -> Result<Option<pycompat::PyInt>, ()> {
    use pycompat::PyInt;
    Ok(match v {
        Json::Bool(b) => Some(PyInt::from_i64(i64::from(*b))),
        Json::Int(i) => Some(PyInt::from_i64(*i)),
        Json::BigInt(t) => pycompat::parse_int(t),
        Json::Float(f) if f.is_nan() => None,
        Json::Float(f) if f.is_infinite() || f.abs() >= 9.0e18 => return Err(()),
        Json::Float(f) => Some(PyInt::from_i64(f.trunc() as i64)),
        Json::Str(t) => pycompat::parse_int(t),
        _ => None,
    })
}

/// `sw.is_upper_tier(model, effort)`; `None` = emin değil (ASCII dışı: `re.I` katlama).
fn is_upper_tier(model: &str, effort: &str) -> Option<bool> {
    if !model.is_ascii() {
        return None;
    }
    let m = model.to_ascii_lowercase();
    Some(
        m.contains("opus")
            || m.contains("fable")
            || ["high", "xhigh", "max"]
                .contains(&pycompat::lower(pycompat::strip(effort)).as_str()),
    )
}

/// `_resource_blocked(src)` (`home` = `os.path.realpath(os.path.expanduser("~"))`). `None` = emin değil (ASCII dışı/yeni satırlı ad).
fn resource_blocked(src: &str, home: &str) -> Option<bool> {
    let abs = |p: &str| -> PathBuf {
        let base = std::env::current_dir().unwrap_or_default();
        normpath(&base.join(p))
    };
    let mut cands = vec![abs(src)];
    let real = std::fs::canonicalize(src)
        .ok()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| abs(src));
    if !cands.contains(&real) {
        cands.push(real);
    }
    for cand in &cands {
        let base = cand.file_name().map(|b| b.to_string_lossy().into_owned())?;
        if !base.is_ascii() || base.contains('\n') {
            return None;
        }
        if secret_name(&base) {
            return Some(true);
        }
        let cs = cand.to_string_lossy();
        // ev dizinindeki BÜTÜN nokta-dosyaları/dizinleri + sistem dosyaları
        if cs.starts_with(&format!("{home}/.")) || SYSTEM_DIRS.iter().any(|d| cs.starts_with(d)) {
            return Some(true);
        }
    }
    Some(false)
}

/// `os.path.abspath` normalleştirmesi (`..`/`.`/çift `/`).
fn normpath(p: &Path) -> PathBuf {
    let mut out: Vec<std::ffi::OsString> = Vec::new();
    for c in p.components() {
        use std::path::Component::*;
        match c {
            RootDir => out.clear(),
            CurDir => {}
            ParentDir => {
                out.pop();
            }
            Normal(x) => out.push(x.to_os_string()),
            Prefix(_) => {}
        }
    }
    let mut r = PathBuf::from("/");
    for x in out {
        r.push(x);
    }
    r
}

/// `_SECRET_NAME_RE.search(base)` (`re.I`; ad ASCII ve yeni satırsız).
fn secret_name(base: &str) -> bool {
    use regex::Regex;
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)(^\.env(\..*)?$|^\.(npmrc|pypirc|netrc|pgpass)$|\.(pem|key|p12|pfx|kdbx|keystore|jks)$|^id_(rsa|dsa|ecdsa|ed25519)|credential|secret|token|passw|api[_-]?key|\.credentials\.json$)")
            .expect("sabit kalıp")
    });
    re.is_match(base)
}

impl Cx<'_> {
    /// `project_owner(name, exclude)`: başka (reviewer olmayan) kimlikte aynı ad var mı (ilk sahip). `None` = okunamadı.
    fn owner_of(&self, exclude: &str, project: &str) -> Option<Option<String>> {
        let steward_dir = self.docs.dir().join("steward");
        let reviewers = reviewer_ids(&store::settings(self.docs)?);
        for sid in discover_ids(&steward_dir) {
            if sid == exclude || reviewers.contains(&sid) {
                continue;
            }
            let path = store::root(self.docs, &sid).join("projects.json");
            if let Some(Json::Object(m)) = self.load(&path)? {
                if m.contains_key(project) {
                    return Some(Some(sid));
                }
            }
        }
        Some(None)
    }

    /// `load_projects(sid)` + `asdict`: geçerli adlı nesne kayıtları, dosya sırasıyla, `Project`e göre normalleşmiş.
    pub(super) fn projects_norm(&self) -> Option<Map> {
        let mut out = Map::new();
        if let Some(Json::Object(cur)) = self.load(&self.file("projects.json"))? {
            for (n, rec) in &cur {
                let Some(rec) = rec.as_object().filter(|_| valid_name(n)) else {
                    continue;
                };
                out.insert(n.clone(), Json::Object(normalize_project(n, rec)?));
            }
        }
        Some(out)
    }

    /// `steward.upsert_project(name, paths=sid, **fields)` (`force` yok: host DEĞİŞİMİ Python'a). `dry`: yalnız karar, yazım yok.
    /// `fields`: Python'un `**fields` sırasıyla (değer `Null` = `None`: atlanır). Host alanı çağıranca normalleştirilmiş olmalı.
    pub(super) fn upsert(
        &self,
        name: &str,
        fields: &[(String, Json)],
        ports: &dyn SetPorts,
        mode: Mode,
    ) -> Result<Done, Up> {
        let dry = mode == Mode::Dry;
        let settings = defer(store::settings(self.docs))?;
        if reviewer_ids(&settings).contains(&self.sid) {
            return Err(Up::Refused(format!(
                "steward {} is a reviewer: it cannot own projects (use its review pool)",
                pycompat::repr_str(&self.sid)
            )));
        }
        if let Some((_, Json::Str(h))) = fields.iter().find(|(k, _)| k == "host") {
            if !h.is_empty() && mode != Mode::RealAfterDry && !defer(ports.host_known(h))? {
                return Err(Up::Refused(format!(
                    "unknown host: {} (not in hosts.json)",
                    pycompat::repr_str(h)
                )));
            }
        }
        let own_lock = self.docs.dir().join("steward/.ownership.lock");
        let _o = defer(FileLock::exclusive_within(&own_lock, LOCK_WAIT).ok())?;
        let _l = defer(Self::lock_of(&self.root))?;
        if let Some(other) = defer(self.owner_of(&self.sid, name))? {
            return Err(Up::Refused(format!(
                "project {} is owned by steward {}",
                pycompat::repr_str(name),
                pycompat::repr_str(&other)
            )));
        }
        let mut projects = defer(self.projects_norm())?;
        let existing = projects.get(name).and_then(Json::as_object).cloned();
        if existing.is_none() {
            let why = defer(core_index(self.docs))?.reserved_reason(name);
            if !why.is_empty() {
                return Err(Up::Refused(format!(
                    "project name {} is reserved ({why})",
                    pycompat::repr_str(name)
                )));
            }
        }
        let mut p = match &existing {
            Some(m) => m.clone(),
            None => {
                let mut m = defer(normalize_project(name, &Map::new()))?;
                m.insert("created_at".into(), Json::Float(self.clock.now));
                m
            }
        };
        // host DEĞİŞİMİ: çalışan oturum denetimi + `_clear_project_state` Python'da
        if let (Some(old), Some((_, Json::Str(h)))) =
            (&existing, fields.iter().find(|(k, _)| k == "host"))
        {
            if old.get("host").and_then(Json::as_str) != Some(h.as_str()) {
                return Err(Up::Defer);
            }
        }
        let old_phase = existing
            .as_ref()
            .and_then(|m| m.get("phase"))
            .and_then(Json::as_str)
            .map(str::to_string);
        for (k, v) in fields {
            if matches!(v, Json::Null) || k == "name" || k == "created_at" {
                continue;
            }
            let mut v = v.clone();
            match k.as_str() {
                "phase" => {
                    if !matches!(&v, Json::Str(t) if PHASES.contains(&t.as_str())) {
                        continue;
                    }
                }
                "kind" => {
                    if !matches!(&v, Json::Str(t) if KINDS.contains(&t.as_str()) || t.is_empty()) {
                        continue;
                    }
                }
                "priority" | "cadence_minutes" | "visits" => {
                    let Some(n) = py_int(&v).map_err(|()| Up::Defer)? else {
                        continue;
                    };
                    v = if k == "priority" {
                        Json::Int(if n.is_positive() {
                            n.saturating_i64().min(5)
                        } else {
                            1
                        })
                    } else if k == "cadence_minutes" {
                        if n.is_positive() {
                            n.to_json()
                        } else {
                            Json::Int(0)
                        }
                    } else {
                        n.to_json()
                    };
                }
                "notes" => {
                    v = s(pycompat::prefix_chars(
                        &pycompat::str_of(&v),
                        MAX_NOTE_CHARS,
                    ));
                }
                "goal" | "model" | "effort" | "last_directive" => {
                    if !matches!(v, Json::Str(_)) {
                        return Err(Up::Refused(format!(
                            "bad field type: {k} (expected a string)"
                        )));
                    }
                }
                "only_task" => match coerce_bool(&v) {
                    Some(b) => v = Json::Bool(b),
                    None => {
                        return Err(Up::Refused(
                            "bad field type: only_task (expected a boolean: on|off)".into(),
                        ));
                    }
                },
                _ => {}
            }
            p.insert(k.clone(), v);
        }
        p.insert("updated_at".into(), Json::Float(self.clock.now));
        projects.insert(name.to_string(), Json::Object(p.clone()));
        // `fields.get("phase") is not None` -> `_drop_no_work_record`
        let state_path = self.file("state.json");
        let mut state_new: Option<Map> = None;
        if fields
            .iter()
            .any(|(k, v)| k == "phase" && !matches!(v, Json::Null))
        {
            let mut st = defer(self.load_map(&state_path))?;
            let npz = match st.get("no_work_paused") {
                None | Some(Json::Null) => None,
                Some(Json::Object(m)) => Some(m.clone()),
                Some(v) if !v.truthy() => None,
                Some(_) => return Err(Up::Defer),
            };
            if let Some(mut npz) = npz {
                if npz.get(name).is_some_and(|v| !matches!(v, Json::Null)) {
                    npz.shift_remove(name);
                    if npz.is_empty() {
                        st.shift_remove("no_work_paused");
                    } else {
                        st.insert("no_work_paused".into(), Json::Object(npz));
                    }
                    state_new = Some(st);
                }
            }
        }
        let new_phase = p.get("phase").and_then(Json::as_str).map(str::to_string);
        if !dry {
            defer(self.save(&self.file("projects.json"), &Json::Object(projects)))?;
            if let Some(st) = state_new {
                defer(self.save(&state_path, &Json::Object(st)))?;
            }
            if let (Some(old), Some(new)) = (&old_phase, &new_phase) {
                if ["paused", "done"].contains(&old.as_str())
                    && ["planned", "planning"].contains(&new.as_str())
                {
                    // `auto_remove_labels`: istisna yutulur (`None`), etiket yoksa dosyaya/loga dokunulmaz
                    let gone = ports.remove_labels(name).unwrap_or_default();
                    if !gone.is_empty() {
                        self.log(
                            &self.root,
                            "label_auto_removed",
                            vec![
                                ("project", s(name)),
                                ("labels", Json::Array(gone.iter().map(|g| s(g)).collect())),
                                ("via", s(&format!("phase {old}->{new}"))),
                            ],
                        );
                    }
                }
            }
        }
        Ok(Done { record: p })
    }

    /// `_prefix_warning(name, sid, index)`; `owners` = `index["owners"]`.
    fn prefix_warning(&self, name: &str, owners: &indexmap::IndexMap<String, String>) -> String {
        let mut hits: Vec<String> = owners
            .iter()
            .filter(|(p, o)| {
                **o != self.sid
                    && p.as_str() != name
                    && (p.starts_with(name) || name.starts_with(p.as_str()))
            })
            .map(|(p, o)| format!("{p} ({o})"))
            .collect();
        if hits.is_empty() {
            return String::new();
        }
        hits.sort();
        format!(
            "name shares a prefix with project(s) of other stewards: {}; sessions resolve to the longest matching project name across all stewards",
            hits.join(", ")
        )
    }

    /// `conservative` üst model kapısı: `actor == "brain"` + üst kademe + generic kimlik Python'da soru açar (yan etki): `Some(true)`
    /// = Python'a. `None` = emin değil (o da Python'a).
    fn gate_blocks(&self, actor: &str, model: &str, effort: &str) -> Option<bool> {
        if actor != "brain" || !is_upper_tier(model, effort)? {
            return Some(false);
        }
        let cfg = store::settings(self.docs)?.steward_config(&self.sid).ok()?;
        Some(cfg.str_of("role") == "generic")
    }

    /// `sw.update_idea(idea_id, status="project", project=name)`.
    fn idea_to_project(&self, idea_id: &str, name: &str) -> Option<()> {
        let path = self.file("ideas.json");
        let _l = Self::lock_of(&self.root)?;
        let mut rows = records(self.load(&path)?, IDEA)?;
        let Some(pos) = rows
            .iter()
            .position(|r| r.get("id").and_then(Json::as_str) == Some(idea_id))
        else {
            return Some(());
        };
        rows[pos].insert("status".into(), s("project"));
        rows[pos].insert("project".into(), s(name));
        self.save(&path, &super::rows_json(rows))
    }

    /// `http_project_upsert`.
    pub(super) fn project_upsert(&self, data: &Map, ports: &dyn SetPorts) -> Option<Json> {
        let name = pycompat::strip(&text(data, "name")).to_string();
        if !valid_name(&name) {
            return Some(store::error("invalid name"));
        }
        let actor_raw = data.get("actor");
        let is_brain = actor_raw.and_then(Json::as_str) == Some("brain");
        let actor = pycompat::str_or_empty(actor_raw);
        let projects = self.projects_norm()?;
        if is_brain && !projects.contains_key(&name) {
            self.log(
                &self.root,
                "project_denied",
                vec![("actor", s("brain")), ("name", s(&name))],
            );
            return Some(store::error(
                "brain cannot create a new project with steward_set_project; use steward_register_project (or ask the owner)",
            ));
        }
        let mut fields: Vec<(String, Json)> = Vec::new();
        for k in [
            "phase",
            "kind",
            "goal",
            "priority",
            "cadence_minutes",
            "notes",
            "model",
            "effort",
            "host",
            "only_task",
        ] {
            if let Some(v) = data.get(k) {
                fields.push((k.to_string(), v.clone()));
            }
        }
        let old = projects.get(&name).and_then(Json::as_object);
        let old_host = old
            .and_then(|m| m.get("host"))
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        if field(&fields, "model").is_some() || field(&fields, "effort").is_some() {
            let model = pycompat::str_or_empty(field(&fields, "model").as_ref());
            let effort = pycompat::str_or_empty(field(&fields, "effort").as_ref());
            if self.gate_blocks(&actor, &model, &effort)? {
                return None; // soru açar + bildirim: Python
            }
        }
        if field(&fields, "host").is_some() {
            if is_brain {
                self.log(
                    &self.root,
                    "project_denied",
                    vec![
                        ("actor", s("brain")),
                        ("name", s(&name)),
                        ("field", s("host")),
                    ],
                );
                return Some(store::error(
                    "brain cannot change a project's host (ask the owner)",
                ));
            }
            let nh = normalize_host(&field(&fields, "host")?);
            for f in &mut fields {
                if f.0 == "host" {
                    f.1 = s(&nh);
                }
            }
        }
        if field(&fields, "only_task").is_some() && is_brain {
            self.log(
                &self.root,
                "project_denied",
                vec![
                    ("actor", s("brain")),
                    ("name", s(&name)),
                    ("field", s("only_task")),
                ],
            );
            return Some(store::error(
                "brain cannot change a project's only_task setting (ask the owner)",
            ));
        }
        let phase = field(&fields, "phase");
        let phase_s = phase.as_ref().and_then(Json::as_str).map(str::to_string);
        let old_phase = old
            .and_then(|m| m.get("phase"))
            .and_then(Json::as_str)
            .map(str::to_string);
        if is_brain
            && old.is_some()
            && old_phase
                .as_deref()
                .is_some_and(|p| ACTIVE_PHASES.contains(&p))
            && phase_s
                .as_deref()
                .is_some_and(|p| ["idea", "paused", "done"].contains(&p))
        {
            if phase_s.as_deref() == Some("paused") {
                return None; // `brain_pause_verdict` + bildirim: Python
            }
            let ph = phase_s.clone().unwrap_or_default();
            self.log(
                &self.root,
                "project_denied",
                vec![
                    ("actor", s("brain")),
                    ("name", s(&name)),
                    ("field", s("phase")),
                    ("value", s(&ph)),
                    ("why", s("")),
                ],
            );
            return Some(store::error(&format!(
                "brain cannot set phase {ph} (owner decision); owner-blocked work stays 'planned' and the engine asks the owner once instead of opening the session"
            )));
        }
        let new_host = match field(&fields, "host") {
            Some(Json::Str(h)) => h,
            _ => old_host.clone(),
        };
        let active_new = phase_s
            .as_deref()
            .is_some_and(|p| ACTIVE_PHASES.contains(&p));
        if active_new {
            if !new_host.is_empty() {
                if !ports.in_remote_roster(&name, &new_host)? {
                    return Some(store::error(&format!(
                        "'{name}' is not in the roster of host {} (or the host is not reachable right now); register it there first or use phase idea/paused",
                        pycompat::repr_str(&new_host)
                    )));
                }
            } else {
                let roster = Roster::new(self.docs).entries().ok()?;
                if !roster.iter().any(|e| e.name == name) {
                    return Some(store::error(&format!(
                        "'{name}' is not in the roster; register it first (panel / steward_register_project) or use phase idea/paused"
                    )));
                }
            }
        }
        // karar (yazımsız): hata yanıtları Python'un okuduğu belgelerden FAZLASINI okumadan döner (dual/db aynası okumada da dolar)
        match self.upsert(&name, &fields, ports, Mode::Dry) {
            Ok(_) => {}
            Err(Up::Refused(m)) => return Some(store::error(&m)),
            Err(Up::Defer) => return None,
        }
        // yan etkiden önce: yanıtta gereken okumalar (kart, sahiplik indeksi) ve durum belgesi okunabilir mi
        let warning_owners = web_index(self.docs)?.owners;
        let probe = {
            let mut m = Map::new();
            m.insert("name".into(), s(&name));
            m
        };
        project_dict_single(self.docs, &probe)?;
        let pause = phase_s.as_deref() == Some("paused")
            && old.is_some()
            && old_phase
                .as_deref()
                .is_some_and(|p| ACTIVE_PHASES.contains(&p))
            && actor != "brain"
            && actor != "extension";
        let state_path = self.file("state.json");
        if pause {
            self.load_map(&state_path)?; // yazımdan önce okunabilir mi
        }
        let done = match self.upsert(&name, &fields, ports, Mode::RealAfterDry) {
            Ok(d) => d,
            Err(Up::Refused(m)) => return Some(store::error(&m)),
            Err(Up::Defer) => return None,
        };
        let mut sorted_keys: Vec<&str> = fields.iter().map(|(k, _)| k.as_str()).collect();
        sorted_keys.sort_unstable();
        self.log(
            &self.root,
            "project_set",
            vec![
                ("name", s(&name)),
                (
                    "fields",
                    Json::Array(sorted_keys.iter().map(|k| s(k)).collect()),
                ),
            ],
        );
        if active_new && new_host.is_empty() && actor != "brain" && actor != "extension" {
            // `close.uncomment_models(name) == "restored"`: istisna yutulur
            if ports.reopen_models(&name).unwrap_or(false) {
                self.log(&self.root, "models_reopened", vec![("name", s(&name))]);
            }
        }
        if pause {
            // `with steward_lock: st = load_state; request_pause_close; save_state`: istisna Python'da yutulur (kayıt/log yok)
            if let Some(_l) = Self::lock_of(&self.root) {
                if let Some(mut st) = self.load_map(&state_path) {
                    let pc = match st.get("pause_close") {
                        None | Some(Json::Null) => Some(Map::new()),
                        Some(Json::Object(m)) => Some(m.clone()),
                        Some(v) if !v.truthy() => Some(Map::new()),
                        Some(_) => None,
                    };
                    if let Some(mut pc) = pc {
                        pc.insert(name.clone(), Json::Float(self.clock.now));
                        st.insert("pause_close".into(), Json::Object(pc));
                        if self.save(&state_path, &Json::Object(st)).is_some() {
                            self.log(
                                &self.root,
                                "pause_close_requested",
                                vec![("name", s(&name))],
                            );
                        }
                    }
                }
            }
        }
        let rec = Json::Object(done.record);
        let mut out = Map::new();
        out.insert("ok".into(), Json::Bool(true));
        let row = rec.as_object()?;
        out.insert("project".into(), project_dict_single(self.docs, row)?);
        let warning = self.prefix_warning(&name, &warning_owners);
        if !warning.is_empty() {
            out.insert("warning".into(), s(&warning));
        }
        Some(Json::Object(out))
    }

    /// `_register_brain_phase`: beyin kayıtlı projenin fazını kayıt aracıyla değiştirirse değişiklik [`Cx::project_upsert`]in beyin
    /// kapılarından geçer. `Some(None)` = devam, `Some(Some(yanıt))` = ret, `None` = Python'a.
    fn register_brain_phase(
        &self,
        name: &str,
        known: Option<&Map>,
        data: &Map,
        ports: &dyn SetPorts,
    ) -> Option<Option<Json>> {
        let Some(known) =
            known.filter(|_| data.get("actor").and_then(Json::as_str) == Some("brain"))
        else {
            return Some(None);
        };
        let Some(phase) = register_phase(data).filter(|p| known.get("phase") != Some(&s(p))) else {
            return Some(None);
        };
        let mut change = Map::new();
        change.insert("name".into(), s(name));
        change.insert("phase".into(), s(&phase));
        change.insert("actor".into(), s("brain"));
        change.insert(
            "reason".into(),
            data.get("reason").cloned().unwrap_or(Json::Null),
        );
        let r = self.project_upsert(&change, ports)?;
        Some((!r.get("ok").is_some_and(Json::truthy)).then_some(r))
    }

    /// `_register_remote`.
    fn register_remote(
        &self,
        name: &str,
        host: &str,
        want_host: &str,
        known: Option<&Map>,
        data: &Map,
        ports: &dyn SetPorts,
    ) -> Option<Json> {
        let known_host = known.map(|m| m.get("host").and_then(Json::as_str).unwrap_or(""));
        let err = "remote project: register it on its host first (proxy /api/register on that host), then adopt it with `py/cops steward set NAME --host HOST`";
        if !want_host.is_empty() {
            if let Some(kh) = known_host.filter(|h| !h.is_empty() && *h != want_host) {
                return Some(store::error(&format!(
                    "remote project: {} is registered on host {}, not {}",
                    pycompat::repr_str(name),
                    pycompat::repr_str(kh),
                    pycompat::repr_str(want_host)
                )));
            }
        }
        if !ports.remote_files_gate(host, &self.sid)? {
            return Some(store::error(&format!(
                "{err} (adoption also needs steward.remote_actions on and a fresh host)"
            )));
        }
        if !ports.in_remote_roster(name, host)? {
            return Some(store::error(&format!(
                "{err} (no registered row named {} on {host})",
                pycompat::repr_str(name)
            )));
        }
        if let Some(other) = self.owner_of(&self.sid, name)? {
            return Some(store::error(&format!(
                "project {} is owned by steward {}",
                pycompat::repr_str(name),
                pycompat::repr_str(&other)
            )));
        }
        if !self.projects_norm()?.contains_key(name) {
            let why = web_index(self.docs)?.reserved_reason(name);
            if !why.is_empty() {
                return Some(store::error(&format!(
                    "project name {} is reserved ({why})",
                    pycompat::repr_str(name)
                )));
            }
        }
        let mut fields = register_fields(known.is_some(), data);
        fields.push(("host".to_string(), s(host)));
        let idea_id = text(data, "idea_id");
        if !idea_id.is_empty() {
            records(self.load(&self.file("ideas.json"))?, IDEA)?; // yazımdan önce okunabilir mi
        }
        if let Some(r) = self.register_brain_phase(name, known, data, ports)? {
            return Some(r);
        }
        let done = match self.upsert(name, &fields, ports, Mode::Real) {
            Ok(d) => d,
            Err(Up::Refused(m)) => return Some(store::error(&m)),
            Err(Up::Defer) => return None,
        };
        if !idea_id.is_empty() {
            let _ = self.idea_to_project(&idea_id, name);
        }
        self.log(
            &self.root,
            "project_register",
            vec![
                ("name", s(name)),
                ("host", s(host)),
                ("adopted", Json::Bool(true)),
            ],
        );
        let row = done.record;
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("project", project_dict_single(self.docs, &row)?),
            ("host", s(host)),
            ("adopted", Json::Bool(true)),
        ]))
    }

    /// `http_register`.
    pub(super) fn register(&self, data: &Map, ports: &dyn SetPorts) -> Option<Json> {
        let settings = store::settings(self.docs)?;
        let cfg = settings.steward_config(&self.sid).ok()?;
        if cfg.str_of("role") == "reviewer" {
            return Some(store::error(&format!(
                "steward {} is a reviewer: it cannot own projects",
                self.sid
            )));
        }
        let name = pycompat::strip(&text(data, "name")).to_string();
        let cwd = super::expanduser(pycompat::strip(&text(data, "cwd")))?;
        let goal = pycompat::strip(&text(data, "goal")).to_string();
        if !valid_name(&name) {
            return Some(store::error("invalid name"));
        }
        let actor = pycompat::str_or_empty(data.get("actor"));
        let model = pycompat::str_or_empty(data.get("model"));
        if self.gate_blocks(&actor, &model, "")? {
            return None;
        }
        if actor == "brain" && (cfg.str_of("mode") == "observe" || self.panic_active()) {
            return None; // `_brain_dry` (`would:register_project` + son eylemler): Python'a
        }
        let projects = self.projects_norm()?;
        let known_host = projects.get(&name).and_then(Json::as_object).map(|m| {
            m.get("host")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string()
        });
        let want_host = match data.get("host") {
            Some(v) => normalize_host(v),
            None => String::new(),
        };
        let host = if !want_host.is_empty() {
            want_host.clone()
        } else if let Some(h) = known_host.clone().filter(|h| !h.is_empty()) {
            h
        } else {
            name_host(self.docs, &name)?
        };
        if !host.is_empty() {
            return self.register_remote(
                &name,
                &host,
                &want_host,
                projects.get(&name).and_then(Json::as_object),
                data,
                ports,
            );
        }
        if cwd.is_empty() || !cwd.starts_with('/') {
            return Some(store::error("cwd must be an absolute path"));
        }
        if let Some(other) = self.owner_of(&self.sid, &name)? {
            return Some(store::error(&format!(
                "project {} is owned by steward {}",
                pycompat::repr_str(&name),
                pycompat::repr_str(&other)
            )));
        }
        let idx = web_index(self.docs)?;
        if !projects.contains_key(&name) {
            let why = idx.reserved_reason(&name);
            if !why.is_empty() {
                return Some(store::error(&format!(
                    "project name {} is reserved ({why})",
                    pycompat::repr_str(&name)
                )));
            }
        }
        let warning = self.prefix_warning(&name, &idx.owners);
        // Python sırası; buradan sonra Python'a bırakılırsa faz zaten yazılmıştır (tekrarı değişiklik yapmaz)
        let known = projects.get(&name).and_then(Json::as_object);
        if let Some(r) = self.register_brain_phase(&name, known, data, ports)? {
            return Some(r);
        }
        // kaynak listesi (yan etkisiz ön geçiş)
        let resources: Vec<String> = match data.get("resources") {
            None | Some(Json::Null) => Vec::new(),
            Some(Json::Str(t)) => t
                .replace('\n', ",")
                .split(',')
                .map(|x| pycompat::strip(x).to_string())
                .filter(|x| !x.is_empty())
                .collect(),
            Some(Json::Array(a)) => a.iter().map(pycompat::str_of).collect(),
            Some(v) if !v.truthy() => Vec::new(),
            Some(_) => return None,
        };
        let home_of = || -> Option<String> {
            let h = std::env::var("HOME").ok()?;
            Some(
                std::fs::canonicalize(h)
                    .ok()?
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        let mut srcs: Vec<(String, String, bool)> = Vec::new(); // (r, src, engelli)
        for r in resources.iter().take(50) {
            let r = pycompat::strip(r).to_string();
            if r.is_empty() {
                continue;
            }
            let src = super::expanduser(&r)?;
            let blocked = if Path::new(&src).is_file() {
                resource_blocked(&src, &home_of()?)?
            } else {
                false
            };
            srcs.push((r, src, blocked));
        }
        let idea_id = text(data, "idea_id");
        if !idea_id.is_empty() {
            records(self.load(&self.file("ideas.json"))?, IDEA)?;
        }
        let fleet_has = ports.fleet_has(&name)?;
        // `upsert_project` kararı (yan etkisiz): burada Defer = Python
        let fields = register_fields(projects.contains_key(&name), data);
        match self.upsert(&name, &fields, ports, Mode::Dry) {
            Ok(_) => {}
            Err(Up::Refused(m)) => {
                // Python bu hatayı yan etkilerden SONRA döndürür (yanıtta `cwd`/`copied`/`roster` var): Python'a
                let _ = m;
                return None;
            }
            Err(Up::Defer) => return None,
        }
        // ── yan etkiler (Python sırası) ──
        std::fs::create_dir_all(&cwd).ok()?;
        super::mark_applied();
        if !Path::new(&cwd).join(".git").is_dir() {
            ports.git_init(&cwd);
        }
        let (mut copied, mut listed): (Vec<String>, Vec<String>) = (vec![], vec![]);
        for (r, src, blocked) in &srcs {
            let sp = Path::new(src);
            if sp.is_file() && !blocked {
                let ok = (|| -> std::io::Result<Option<String>> {
                    if std::fs::metadata(sp)?.len() <= MAX_RESOURCE_BYTES {
                        let dst_dir = Path::new(&cwd).join("kaynaklar");
                        std::fs::create_dir_all(&dst_dir)?;
                        return copy_resource(sp, &dst_dir);
                    }
                    Ok(None)
                })();
                if let Ok(Some(stored)) = ok {
                    if !copied.contains(&stored) {
                        copied.push(stored);
                    }
                    continue;
                }
            }
            listed.push(r.clone());
        }
        let goal_path = Path::new(&cwd).join("GOAL.md");
        if !goal.is_empty() || !copied.is_empty() || !listed.is_empty() {
            let en = cfg.str_of("lang") == "en";
            let mut lines: Vec<String> = vec![
                if en {
                    format!("# {name} — goal")
                } else {
                    format!("# {name} — amaç")
                },
                String::new(),
                goal.clone(),
                String::new(),
            ];
            if !copied.is_empty() || !listed.is_empty() {
                lines.push(if en { "## Resources" } else { "## Kaynaklar" }.into());
                lines.extend(copied.iter().map(|c| format!("- kaynaklar/{c}")));
                lines.extend(listed.iter().map(|l| format!("- {l}")));
            }
            let appending = goal_path.exists();
            let body = lines.join("\n");
            let body = body.trim_end_matches(pycompat::is_space);
            let block = format!("{body}\n");
            let old = if appending {
                String::from_utf8_lossy(&std::fs::read(&goal_path).ok()?)
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
            } else {
                String::new()
            };
            // aynı kayıt yinelenirse aynı blok bir daha eklenmez
            if !old.contains(&block) {
                let text_out = format!("{}{block}", if appending { "\n" } else { "" });
                let wrote = std::fs::OpenOptions::new()
                    .create(true)
                    .append(appending)
                    .write(true)
                    .truncate(!appending)
                    .open(&goal_path)
                    .and_then(|mut f| std::io::Write::write_all(&mut f, text_out.as_bytes()));
                wrote.ok()?;
            }
        }
        let cli = pycompat::strip(&text(data, "cli")).to_string();
        let model_s = pycompat::strip(&model).to_string();
        let mut reg = store::object([("ok", Json::Bool(true)), ("skipped", Json::Bool(true))]);
        if !fleet_has {
            reg = ports.register_project(&name, &cwd, &model_s, &cli, cfg.str_of("lang"))?;
            if !reg.get("ok").is_some_and(Json::truthy) {
                return Some(reg);
            }
        }
        let done = match self.upsert(&name, &fields, ports, Mode::Real) {
            Ok(d) => d,
            Err(Up::Refused(m)) => {
                return Some(store::object([
                    ("ok", Json::Bool(false)),
                    ("error", s(&m)),
                    ("cwd", s(&cwd)),
                    ("copied", Json::Array(copied.iter().map(|c| s(c)).collect())),
                    ("roster", reg),
                ]));
            }
            Err(Up::Defer) => {
                return Some(store::error(
                    "project record could not be written (internal error)",
                ));
            }
        };
        if !idea_id.is_empty() {
            self.idea_to_project(&idea_id, &name);
        }
        self.log(
            &self.root,
            "project_register",
            vec![
                ("name", s(&name)),
                ("cwd", s(&cwd)),
                ("copied", Json::Array(copied.iter().map(|c| s(c)).collect())),
                ("listed", Json::Int(listed.len() as i64)),
            ],
        );
        let mut out = Map::new();
        out.insert("ok".into(), Json::Bool(true));
        out.insert(
            "project".into(),
            project_dict_single(self.docs, &done.record)?,
        );
        out.insert("cwd".into(), s(&cwd));
        out.insert(
            "copied".into(),
            Json::Array(copied.iter().map(|c| s(c)).collect()),
        );
        out.insert("roster".into(), reg);
        if !warning.is_empty() {
            out.insert("warning".into(), s(&warning));
        }
        Some(Json::Object(out))
    }
}

/// `fields` içinde alan (Python `fields.get(k)`; anahtar yoksa `None`).
fn field(fields: &[(String, Json)], k: &str) -> Option<Json> {
    fields.iter().find(|(f, _)| f == k).map(|(_, v)| v.clone())
}

/// `x or ""` (JSON değeri).
/// Kayıt gövdesindeki GEÇERLİ faz (yoksa/geçersizse `None`).
fn register_phase(data: &Map) -> Option<String> {
    match data.get("phase") {
        Some(Json::Str(p)) if PHASES.contains(&p.as_str()) => Some(p.clone()),
        _ => None,
    }
}

/// py `_register_fields`: kimlikte zaten kayıtlı projede (`known`) yalnız AÇIKÇA verilenler (`Null` = atlanır): verilmeyen faz
/// `planning`e dönmez, verilmeyen amaç/tür silinmez.
fn register_fields(known: bool, data: &Map) -> Vec<(String, Json)> {
    let goal = s(pycompat::strip(&text(data, "goal")));
    let or_null = |v: Json| {
        if known && !v.truthy() {
            Json::Null
        } else {
            v
        }
    };
    let phase = match register_phase(data) {
        Some(p) => s(&p),
        None if known => Json::Null,
        None => s("planning"),
    };
    let raw = |k: &str| data.get(k).cloned().unwrap_or(Json::Null);
    vec![
        ("phase".to_string(), phase),
        ("kind".to_string(), or_null(or_empty(data.get("kind")))),
        ("goal".to_string(), or_null(goal)),
        ("priority".to_string(), raw("priority")),
        ("cadence_minutes".to_string(), raw("cadence_minutes")),
    ]
}

fn or_empty(v: Option<&Json>) -> Json {
    match v {
        Some(x) if x.truthy() => x.clone(),
        _ => s(""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_names_match_python_regex() {
        for n in [
            ".env",
            ".env.local",
            "x.pem",
            "x.PEM",
            "a.p12",
            "k.jks",
            "id_rsa",
            "id_ed25519.pub",
            "my_Token.txt",
            "SECRET",
            "passwd",
            "api-key",
            "api_key.json",
            "apikey",
            "service.credentials.json",
            "Credentials.json",
        ] {
            assert!(secret_name(n), "{n}");
        }
        for n in [
            "notes.txt",
            "env",
            ".envrc2",
            "pem",
            "key.txt",
            "id_rsb",
            "plan.md",
        ] {
            assert!(!secret_name(n), "{n}");
        }
    }

    #[test]
    fn resource_blocked_checks_names_and_home_dirs() {
        let home = "/home/u";
        assert_eq!(resource_blocked("/tmp/x/.env", home), Some(true));
        assert_eq!(resource_blocked("/tmp/x/plan.md", home), Some(false));
        assert_eq!(resource_blocked("/home/u/.ssh/config", home), Some(true));
        assert_eq!(
            resource_blocked("/home/u/.config/gh/hosts.yml", home),
            Some(true)
        );
        assert_eq!(
            resource_blocked("/home/u/.local/share/keyrings/k", home),
            Some(true)
        );
        assert_eq!(
            resource_blocked("/home/u/belgeler/a.txt", home),
            Some(false)
        );
        assert_eq!(resource_blocked("/home/ux/.ssh/config", home), Some(false));
        for p in [
            "/home/u/.claude.json",
            "/home/u/.npmrc",
            "/home/u/.config/rclone/r.conf",
            "/proc/self/environ",
            "/tmp/x/.npmrc",
        ] {
            assert_eq!(resource_blocked(p, home), Some(true), "{p}");
        }
        assert_eq!(
            resource_blocked("/home/u/work/.gizli/not.md", home),
            Some(false)
        );
        // ASCII dışı ad: `re.I` katlaması Rust'ta aynı olmayabilir -> Python'a
        assert_eq!(resource_blocked("/tmp/x/ç.txt", home), None);
        assert_eq!(resource_blocked("/tmp/x/a\nb", home), None);
    }

    #[test]
    fn normpath_matches_abspath() {
        assert_eq!(
            normpath(Path::new("/a/./b//c/../d")),
            PathBuf::from("/a/b/d")
        );
        assert_eq!(normpath(Path::new("/../a")), PathBuf::from("/a"));
        assert_eq!(normpath(Path::new("/")), PathBuf::from("/"));
    }

    #[test]
    fn coerce_bool_and_int_follow_python() {
        assert_eq!(coerce_bool(&Json::Int(1)), Some(true));
        assert_eq!(coerce_bool(&Json::Int(2)), None);
        assert_eq!(coerce_bool(&Json::Float(1.0)), None);
        assert_eq!(coerce_bool(&Json::from(" Off ")), Some(false));
        assert_eq!(coerce_bool(&Json::from("belki")), None);
        assert_eq!(py_int(&Json::from(" 7 ")).unwrap().unwrap().as_str(), "7");
        assert!(py_int(&Json::Float(f64::NAN)).unwrap().is_none());
        assert!(py_int(&Json::Float(f64::INFINITY)).is_err());
        assert!(py_int(&Json::Array(vec![])).unwrap().is_none());
        assert_eq!(is_upper_tier("claude-Opus-5", ""), Some(true));
        assert_eq!(is_upper_tier("claude-sonnet", " HIGH "), Some(true));
        assert_eq!(is_upper_tier("claude-sonnet", "medium"), Some(false));
        assert_eq!(is_upper_tier("opuſ", ""), None);
    }
}
