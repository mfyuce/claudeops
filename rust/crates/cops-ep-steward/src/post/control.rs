//! G7 dilim 47: DENETİM POST uçları `POST /api/steward/{shutdown,tick,tour,up,job/submit,review/exclude}` (web_steward.py
//! `http_shutdown` + `shutdown_start`, `tick_once("manual")`, `run_tour(force=True)`, `http_up`, `http_job_submit`,
//! `http_review_exclude`). Belge/ayar yazımı [`crate::setwrite`] + `state.json`/`log.jsonl` (files/dual/db); motor, beyin ve
//! varaka tarafı [`CtlPorts`] arkasında. Emin olunamayan her durum `None` = Python'a (mümkün olduğunca HİÇBİR şey yazılmadan:
//! ayar/`state.json` yazımı yan etkiden ÖNCE denetlenir; yazımdan sonra port `None` verirse Python'un tekrar koşması idempotenttir:
//! `up`ta ayar `on` + `enable` günlük satırı bir daha).
//!
//! `_ctx(sid).lock` (Python süreç içi kilit) burada TUTULMAZ: Rust yalnız dosya kilidini (`steward_lock`) tutar, diğer uçlarla
//! (D sınıfı, ayar uçları) aynı kural. Süreç içi motor durumu ([`CtlPorts::note_dry`], `tick_manual`) portta.
use super::project::Mode;
use super::{brain, s, text, Cx};
use crate::ctlports::{CtlPorts, JobSubmit};
use crate::resolver::{name_host, owners_hosts};
use crate::setports::NoSetPorts;
use crate::setwrite::{self, Patch, StewardsOp};
use crate::store;
use crate::svcjobs;
use cops_ep_state::badge::valid_name;
use cops_state::{pycompat, Json, Map};
use std::path::{Path, PathBuf};

/// `MAX_SPEC_CHARS`.
const MAX_SPEC_CHARS: usize = 200_000;
/// `steward_jobs.MAX_FILES`.
const MAX_FILES: usize = 50;
/// `hosts.LOCAL_HOST_NAME`.
const LOCAL_HOST_NAME: &str = "local";

fn enabled_patch(sid: &str, on: bool) -> Patch {
    let mut fields = Map::new();
    fields.insert("enabled".into(), s(if on { "on" } else { "off" }));
    if sid == "default" {
        Patch {
            steward: Some(fields),
            ..Patch::default()
        }
    } else {
        Patch {
            stewards: vec![StewardsOp::Fields(sid.to_string(), fields)],
            ..Patch::default()
        }
    }
}

/// `os.path.realpath` (katı olmayan): `p` mutlak. Sembolik bağ döngüsü ya da aşırı bağ = `None` (Python'a).
fn realpath(p: &str) -> Option<String> {
    let mut resolved = PathBuf::from("/");
    let mut pending: Vec<String> = p.split('/').rev().map(str::to_string).collect();
    let mut hops = 0;
    while let Some(c) = pending.pop() {
        match c.as_str() {
            "" | "." => {}
            ".." => {
                resolved.pop();
            }
            name => {
                let cand = resolved.join(name);
                match std::fs::symlink_metadata(&cand) {
                    Ok(m) if m.file_type().is_symlink() => {
                        hops += 1;
                        if hops > 40 {
                            return None;
                        }
                        let target = std::fs::read_link(&cand).ok()?;
                        let t = target.to_str()?;
                        if t.starts_with('/') {
                            resolved = PathBuf::from("/");
                        }
                        pending.extend(t.split('/').rev().map(str::to_string));
                    }
                    _ => resolved = cand,
                }
            }
        }
    }
    Some(resolved.to_str()?.to_string())
}

/// `sj.resolve_local_files(cwd, files)`: `Ok(Ok(yollar))`, `Ok(Err(ileti))` = `ValueError`, `Err(())` = Python'a.
fn resolve_local_files(cwd: &str, files: &[Json]) -> Result<Result<Vec<String>, String>, ()> {
    if cwd.is_empty() || cwd.contains('\0') {
        return Ok(Err("project directory unknown".into()));
    }
    if !cwd.starts_with('/') {
        return Err(()); // göreli klasör: Python süreç çalışma dizinine göre çözer
    }
    if !Path::new(cwd).is_dir() {
        return Ok(Err("project directory unknown".into()));
    }
    let root = realpath(cwd).ok_or(())?;
    let mut out: Vec<String> = Vec::new();
    for f in files {
        let Json::Str(f) = f else {
            return Ok(Err("invalid file path".into()));
        };
        if f.is_empty() || f.contains('\0') {
            return Ok(Err("invalid file path".into()));
        }
        let joined = if f.starts_with('/') {
            f.clone()
        } else {
            format!("{}/{}", root.trim_end_matches('/'), f)
        };
        let full = realpath(&joined).ok_or(())?;
        let prefix = format!("{root}/");
        if full != root && !full.starts_with(&prefix) {
            return Ok(Err(format!("path outside the project directory: {f}")));
        }
        if !Path::new(&full).is_file() {
            return Ok(Err(format!("not a regular file: {f}")));
        }
        if !out.contains(&full) {
            out.push(full);
        }
    }
    if out.len() > MAX_FILES {
        return Ok(Err(format!("too many files (max {MAX_FILES})")));
    }
    Ok(Ok(out))
}

/// `_KIND_RE.fullmatch(kind)`: `[a-z][a-z0-9_]{0,47}`.
fn kind_ok(kind: &str) -> bool {
    let b = kind.as_bytes();
    !b.is_empty()
        && b.len() <= 48
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// `re.match(r"^[A-Za-z0-9_.:@/\-]+$", target)` (`target` kırpılmış: sondaki satır sonu yok).
fn target_ok(t: &str) -> bool {
    !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.:@/-".contains(c))
}

/// `data.get("only") or []` üzerinde yineleme: `str(n).strip()` boş olmayanlar; `None` = Python `TypeError` (sayı/bool).
pub(super) fn only_list(v: Option<&Json>) -> Option<Vec<String>> {
    let items: Vec<String> = match v {
        None | Some(Json::Null) => Vec::new(),
        Some(x) if !x.truthy() => Vec::new(),
        Some(Json::Array(a)) => a.iter().map(pycompat::str_of).collect(),
        Some(Json::Object(m)) => m.keys().cloned().collect(),
        Some(Json::Str(t)) => t.chars().map(|c| c.to_string()).collect(),
        Some(_) => return None,
    };
    Some(
        items
            .into_iter()
            .map(|n| pycompat::strip(&n).to_string())
            .filter(|n| !n.is_empty())
            .collect(),
    )
}

impl Cx<'_> {
    /// `state.get("shutdown") and not state["shutdown"].get("done")`: `Some(true)` = sürüyor. `None` = Python'un
    /// `AttributeError`ı (sözlük olmayan, doğru değerli `shutdown`).
    fn shutdown_running(st: &Map) -> Option<bool> {
        Some(match st.get("shutdown") {
            None | Some(Json::Null) => false,
            Some(v) if !v.truthy() => false,
            Some(Json::Object(sd)) => !sd.get("done").is_some_and(Json::truthy),
            Some(_) => return None,
        })
    }

    /// `http_shutdown`.
    pub(super) fn shutdown(&self, data: &Map) -> Option<Json> {
        if data.get("actor").and_then(Json::as_str) == Some("brain") {
            return Some(store::error("brain cannot shut the steward down"));
        }
        if data.get("status").is_some_and(Json::truthy) {
            let st = self.load_map(&self.file("state.json"))?;
            let sd: Map = match st.get("shutdown") {
                None | Some(Json::Null) => Map::new(),
                Some(v) if !v.truthy() => Map::new(),
                Some(Json::Object(m)) => m.clone(),
                Some(_) => return None,
            };
            let mut stages = Map::new();
            match sd.get("items") {
                None | Some(Json::Null) => {}
                Some(v) if !v.truthy() => {}
                Some(Json::Object(items)) => {
                    for (n, i) in items {
                        let Json::Object(i) = i else { return None };
                        stages.insert(n.clone(), i.get("stage").cloned().unwrap_or(Json::Null));
                    }
                }
                Some(_) => return None,
            }
            let done = sd.get("done").is_some_and(Json::truthy);
            return Some(store::object([
                ("ok", Json::Bool(true)),
                ("shutdown", Json::Object(sd)),
                ("items", Json::Object(stages)),
                ("done", Json::Bool(done)),
            ]));
        }
        let modes = match data.get("modes") {
            Some(Json::Object(m)) => Some(m),
            _ => None,
        };
        let only = only_list(data.get("only"))?;
        let res = self.shutdown_start(modes, &only)?;
        let ok = matches!(&res, Json::Object(m) if m.get("ok").is_some_and(Json::truthy));
        if ok && only.is_empty() {
            self.mark_human_off();
        }
        Some(res)
    }

    /// `_mark_human_off(sid)`: insan değnekçiyi KAPALI istedi; kota bekçisi o kimliği kendiliğinden açmaz. Yanıtı etkilemez, hata
    /// `diag.log`a yazılır (Python gibi `steward_human_off_failed`): iz yoksa bekçinin kimliği neden geri açtığı görülemez.
    pub(super) fn mark_human_off(&self) {
        if let Err(e) = self.write_human_off() {
            let mut m = Map::new();
            m.insert("sid".into(), s(&self.sid));
            m.insert("off".into(), Json::Bool(true));
            m.insert("error".into(), s(&e));
            self.docs.diag_log_with("steward_human_off_failed", m);
        }
    }

    fn write_human_off(&self) -> Result<(), String> {
        let _l = Self::lock_of(&self.root).ok_or("steward lock not acquired")?;
        let path = self.file("state.json");
        let mut st = self.load_map(&path).ok_or("state.json unreadable")?;
        st.insert("human_off".into(), Json::Float(self.clock.now));
        self.save(&path, &Json::Object(st))
            .ok_or("state.json could not be written")?;
        Ok(())
    }

    /// Süren kapatma yeni isteği karşılıyor mu: tam kapatma sürüyor ya da istenen `only` zaten kapsamda.
    fn shutdown_covers(cur: &Map, only: &[String]) -> bool {
        match cur.get("only") {
            Some(Json::Array(have)) if !have.is_empty() => {
                !only.is_empty()
                    && only
                        .iter()
                        .all(|n| have.iter().any(|h| h.as_str() == Some(n.as_str())))
            }
            _ => true,
        }
    }

    /// `shutdown_start(sid, modes=, only=)` (`stop_loop=True`). Python'daki sıra: kilit altında durum yazımı, kilit DIŞINDA
    /// `upsert_project(paused)`, ayar `enabled=off`, günlük. Süren KISMİ kapatmada yeni istek yutulmaz: tam istek onu tama
    /// yükseltir (süren adımlar korunur), yeni `only` listesi eklenir. Burada kilit dışı adımların Python'u istisnaya (500) düşürecek
    /// kolları yazımdan ÖNCE `Mode::Dry` ve `writable` ile elenir (`None`).
    fn shutdown_start(&self, modes: Option<&Map>, only: &[String]) -> Option<Json> {
        let state_path = self.file("state.json");
        let stop_loop = only.is_empty();
        // süren kapatma isteği karşılıyorsa projeler HİÇ okunmaz (Python `already`yi onlardan önce döndürür)
        let covered = {
            let st = self.load_map(&state_path)?;
            Self::shutdown_running(&st)? // bozuk `shutdown`: Python'a
                && matches!(st.get("shutdown"), Some(Json::Object(m)) if Self::shutdown_covers(m, only))
        };
        // yazımdan önce: kilit dışı adımlar (upsert/ayar) Python'da başarısız olacaksa Python'a
        if !only.is_empty() && !covered {
            let projs = self.projects_norm()?;
            if only.iter().all(|n| projs.contains_key(n)) {
                for n in only {
                    let f = [("phase".to_string(), s("paused"))];
                    if self.upsert(n, &f, &NoSetPorts, Mode::Dry).is_err() {
                        return None;
                    }
                }
            }
        }
        if stop_loop && !setwrite::writable(self.docs) {
            return None;
        }
        {
            let _l = Self::lock_of(&self.root)?;
            let mut st = self.load_map(&state_path)?;
            let cur: Option<Map> = if Self::shutdown_running(&st)? {
                match st.get("shutdown") {
                    Some(Json::Object(m)) => Some(m.clone()),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(m) = cur.as_ref().filter(|m| Self::shutdown_covers(m, only)) {
                let enabled = || {
                    let cfg = store::settings(self.docs)?.steward_config(&self.sid).ok()?;
                    Some(cfg.get("enabled").is_some_and(Json::truthy))
                };
                // kapanırken `steward up` denmiş: yeni tam istek yutulmasın
                if stop_loop && enabled()? {
                    setwrite::save(self.docs, &enabled_patch(&self.sid, false))?;
                }
                return Some(store::object([
                    ("ok", Json::Bool(true)),
                    ("already", Json::Bool(true)),
                    ("shutdown", Json::Object(m.clone())),
                ]));
            }
            if covered && !only.is_empty() {
                return None; // denetimden sonra kapatma bitti: ön denetim yapılmadı, yazmadan Python'a
            }
            let widening = cur.is_some();
            let mut sd = cur.unwrap_or_else(|| {
                let mut m = Map::new();
                m.insert("started".into(), Json::Float(self.clock.now));
                m.insert("items".into(), Json::Object(Map::new()));
                m
            });
            sd.shift_remove("init"); // yeni kapsamın oturumları da listeye girsin
            let keep: Map = modes
                .map(|m| {
                    m.iter()
                        .filter(|(_, v)| v.as_str() == Some("keep"))
                        .map(|(n, _)| (n.clone(), s("keep")))
                        .collect()
                })
                .unwrap_or_default();
            if !keep.is_empty() {
                let mut m = match sd.get("modes") {
                    Some(Json::Object(m)) => m.clone(),
                    _ => Map::new(),
                };
                m.extend(keep);
                sd.insert("modes".into(), Json::Object(m));
            }
            if !only.is_empty() {
                let projs = self.projects_norm()?;
                let bad: Vec<&str> = only
                    .iter()
                    .filter(|n| !projs.contains_key(n.as_str()))
                    .map(String::as_str)
                    .collect();
                if !bad.is_empty() {
                    return Some(store::error(&format!(
                        "unknown project(s): {}",
                        bad.join(", ")
                    )));
                }
                let mut all: std::collections::BTreeSet<String> = only.iter().cloned().collect();
                if let Some(Json::Array(have)) = sd.get("only") {
                    all.extend(have.iter().filter_map(Json::as_str).map(str::to_string));
                }
                sd.insert(
                    "only".into(),
                    Json::Array(all.iter().map(|n| s(n)).collect()),
                );
                let mut prev = Map::new();
                for n in only {
                    let phase = projs
                        .get(n.as_str())
                        .and_then(Json::as_object)
                        .and_then(|m| m.get("phase"))
                        .cloned()
                        .unwrap_or(Json::Null);
                    prev.insert(n.clone(), phase);
                }
                if let Some(Json::Object(old)) = sd.get("prev_phase") {
                    prev.extend(old.clone()); // ilk kapatmanın kaydettiği faz korunur
                }
                sd.insert("prev_phase".into(), Json::Object(prev));
            } else if widening {
                sd.shift_remove("only");
                sd.shift_remove("prev_phase");
                if let Some(Json::Object(items)) = sd.get_mut("items") {
                    items.retain(|_, i| {
                        let stage = i.as_object().and_then(|m| m.get("stage"));
                        !matches!(
                            stage.and_then(Json::as_str),
                            Some("busy_left" | "ho_timeout")
                        )
                    });
                }
            }
            if widening {
                // bekleme üst sınırı yeni istekten işler (yeni oturumlar hemen `busy_left` olmasın)
                sd.insert("started".into(), Json::Float(self.clock.now));
            }
            st.insert("shutdown".into(), Json::Object(sd));
            if stop_loop {
                // ayar durumdan ÖNCE: araya giren `shutdown_tick` açık görünen kimlikte yeni kapatmayı iptal etmesin
                setwrite::save(self.docs, &enabled_patch(&self.sid, false))?;
            }
            self.save(&state_path, &Json::Object(st))?;
        }
        for n in only {
            let f = [("phase".to_string(), s("paused"))];
            if self.upsert(n, &f, &NoSetPorts, Mode::Real).is_err() {
                return None; // yazım denetiminden sonra çıkan yarış: Python istisna verirdi
            }
        }
        self.log(&self.root, "shutdown_start", vec![]);
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("started", Json::Bool(true)),
        ]))
    }

    /// `http_up`.
    pub(super) fn up(&self, data: &Map, ports: &dyn CtlPorts) -> Option<Json> {
        if let Some(d) = brain(data, "start the steward") {
            return Some(d);
        }
        // yazımdan önce: ayar yazılabilir mi, projeler okunabilir mi
        if !setwrite::writable(self.docs) {
            return None;
        }
        let projects = self.projects_norm()?;
        setwrite::save(self.docs, &enabled_patch(&self.sid, true))?;
        self.log(&self.root, "enable", vec![("source", s("ui_up"))]);
        let mut names: Vec<&String> = projects.keys().collect();
        names.sort();
        let mut restored: Vec<Json> = Vec::new();
        for n in names {
            if ports.reopen_models(n)? {
                restored.push(s(n));
            }
        }
        let mut brain_out = Json::Object(Map::new());
        if !data.get("no_brain").is_some_and(Json::truthy) {
            brain_out = ports.brain_start(&self.sid)?;
        }
        Some(store::object([
            ("ok", Json::Bool(true)),
            ("restored", Json::Array(restored)),
            ("brain", brain_out),
        ]))
    }

    /// `http_review_exclude`.
    pub(super) fn review_exclude(&self, data: &Map) -> Option<Json> {
        if let Some(d) = brain(data, "exclude a review model") {
            return Some(d);
        }
        let cfg = store::settings(self.docs)?.steward_config(&self.sid).ok()?;
        if self.sid == "default" || cfg.str_of("role") != "reviewer" {
            return Some(store::error(&format!(
                "steward {} is not a reviewer",
                self.sid
            )));
        }
        let target = pycompat::strip(&text(data, "target")).to_string();
        let action = {
            let a = text(data, "action");
            if a.is_empty() {
                "exclude".to_string()
            } else {
                a
            }
        };
        if !["exclude", "include"].contains(&action.as_str())
            || !target_ok(&target)
            || !target.contains('/')
        {
            return Some(store::error(
                "target must look like mode/model and action exclude|include",
            ));
        }
        let new = cops_review_core::targets::toggle_excluded(
            cfg.str_of("review_excluded"),
            &target,
            action == "exclude",
        );
        let mut fields = Map::new();
        fields.insert("review_excluded".into(), s(&new));
        setwrite::save(
            self.docs,
            &Patch {
                stewards: vec![StewardsOp::Fields(self.sid.clone(), fields)],
                ..Patch::default()
            },
        )?;
        self.log(
            &self.root,
            "config",
            vec![
                ("key", s("review_excluded")),
                ("value", s(&new)),
                ("source", s("ui")),
                ("action", s(&action)),
                ("target", s(&target)),
            ],
        );
        Some(store::object([
            ("ok", Json::Bool(true)),
            (
                "excluded",
                Json::Array(new.split(',').filter(|x| !x.is_empty()).map(s).collect()),
            ),
        ]))
    }

    /// `http_job_submit`.
    pub(super) fn job_submit(&self, data: &Map, ports: &dyn CtlPorts) -> Option<Json> {
        let project = pycompat::strip(&text(data, "project")).to_string();
        let kind = pycompat::strip(&text(data, "kind")).to_string();
        if !valid_name(&project) {
            return Some(store::error("invalid project"));
        }
        if !kind_ok(&kind) {
            return Some(store::error("invalid kind"));
        }
        // `_owns_project`: sid'in kayıtlı projesi ve çakışmasız sahibi
        let own = self.projects_norm()?.contains_key(&project)
            && owners_hosts(self.docs, &self.sid)?.0.get(&project) == Some(&self.sid);
        if !own {
            let actor = {
                let a = text(data, "actor");
                if a.is_empty() {
                    "human".to_string()
                } else {
                    a
                }
            };
            self.log(
                &self.root,
                "target_denied",
                vec![
                    ("actor", s(&actor)),
                    ("kind", s("job_submit")),
                    ("name", s(&project)),
                ],
            );
            return Some(store::error("not a project of this steward"));
        }
        let given = |k: &str| match data.get(k) {
            None | Some(Json::Null) => None,
            Some(v) => Some(v.clone()),
        };
        let params = given("params").unwrap_or_else(|| Json::Object(Map::new()));
        let spec = given("spec_text").unwrap_or_else(|| s(""));
        let files = given("files").unwrap_or_else(|| Json::Array(Vec::new()));
        let (Json::Object(_), Json::Str(spec_text), Json::Array(files)) = (&params, &spec, &files)
        else {
            return Some(store::error(
                "params must be an object, spec_text a string, files a list",
            ));
        };
        if spec_text.chars().count() > MAX_SPEC_CHARS {
            return Some(store::error(&format!(
                "spec_text too long (max {MAX_SPEC_CHARS})"
            )));
        }
        let services = svcjobs::load_services(self.docs)?;
        let service = {
            let t = pycompat::strip(&text(data, "service")).to_string();
            if t.is_empty() {
                svcjobs::default_service(&services)
            } else {
                t
            }
        };
        if service.is_empty() || !services.contains_key(&service) {
            return Some(store::error(
                "no such registered service (a human registers one: py/cops steward service add)",
            ));
        }
        let resolved = if files.is_empty() {
            Vec::new()
        } else {
            let cwd = ports.project_cwd(&project)?;
            match resolve_local_files(&cwd, files).ok()? {
                Ok(v) => v,
                Err(e) => return Some(store::error(&e)),
            }
        };
        // `_brain_dry`: observe kipinde ve PANIC açıkken beynin çağrısı uygulanmaz
        if data.get("actor").and_then(Json::as_str) == Some("brain") {
            let cfg = store::settings(self.docs)?.steward_config(&self.sid).ok()?;
            let panic = self.panic_active();
            if panic || cfg.str_of("mode") == "observe" {
                let mode = if panic {
                    "PANIC (emergency stop)"
                } else {
                    "observe mode"
                };
                let detail = format!("{service}: {kind} for {project} ({} files)", resolved.len());
                let reason = format!(
                    "brain: {}",
                    pycompat::prefix_chars(&text(data, "reason"), 200)
                );
                let detail = pycompat::prefix_chars(&detail, 200).to_string();
                ports.note_dry(
                    &self.sid,
                    &store::object([
                        ("ts", Json::Float(self.clock.now)),
                        ("kind", s("job_submit")),
                        ("name", s(&project)),
                        ("reason", s(&reason)),
                        ("ok", Json::Bool(true)),
                        ("dry", Json::Bool(true)),
                        ("detail", s(&detail)),
                    ]),
                );
                self.log(
                    &self.root,
                    "would:job_submit",
                    vec![
                        ("name", s(&project)),
                        ("reason", s(&reason)),
                        ("detail", s(&detail)),
                    ],
                );
                return Some(store::object([
                    ("ok", Json::Bool(true)),
                    ("dry", Json::Bool(true)),
                    (
                        "note",
                        s(&format!(
                            "{mode}: recorded as would:job_submit, not applied"
                        )),
                    ),
                ]));
            }
        }
        let priority = match data.get("priority") {
            Some(Json::Int(n)) => Some(*n),
            Some(Json::BigInt(_)) => return None,
            _ => None,
        };
        let host = {
            let h = name_host(self.docs, &project)?;
            if h.is_empty() {
                LOCAL_HOST_NAME.to_string()
            } else {
                h
            }
        };
        let req = JobSubmit {
            sid: self.sid.clone(),
            project: project.clone(),
            kind,
            params,
            spec_text: spec_text.clone(),
            files: resolved,
            service,
            priority,
            approval_ref: text(data, "approval_ref"),
            host,
        };
        let mut res = ports.submit_job(&req)?;
        let awaiting = res.get("ok").is_some_and(Json::truthy)
            && res.get("state").and_then(Json::as_str) == Some("awaiting_approval");
        if awaiting {
            if let Some(m) = res.as_object_mut() {
                m.insert("awaiting_approval".into(), Json::Bool(true));
                m.insert(
                    "message".into(),
                    s("job is awaiting approval by a HUMAN admin in varaka: do not approve/reject it yourself; the owner has been notified and the project session will be told"),
                );
            }
            ports.notify_approvals(&self.sid);
        }
        Some(res)
    }
}
