//! D+ `skip` için SALT OKUR oturum çözücüsü: `web_steward._resolved_local_name(name, sid)` (proje adı -> tek canlı yerel oturumun
//! GERÇEK adı; 0 ya da 2+ canlı oturumda `name` aynen). Python'daki `_live_sessions` + `_project_for_session` + `World`
//! (`resolve`, `session_class`, `is_manual`) + `ownership_index` + `Session.base` + instance blueprint'i taşınır; `cops-steward-core`a
//! BAĞLANMAZ (serde_json `preserve_order`, `docs/rs-b0.md` R1). Canlı oturum listesi (`_scan`) ÇAĞIRANDAN gelir (süreç taraması
//! `cops-procscan`; bağlama sonra). Hiçbir şey yazmaz. Python'un farklı davranabileceği her durum (okunamayan/bozuk belge, `i64` dışı
//! sayı, dize olmayan blueprint, geçersiz kimlik) `None` = Python'a.
use crate::post::{discover_ids, reviewer_ids};
use crate::store;
use cops_ep_state::badge::{derived_of, valid_name, BRAIN_PREFIX};
use cops_state::instances::Instances;
use cops_state::steward_settings::brain_name_for;
use cops_state::{pycompat, Json, Map, StateDocs};
use indexmap::IndexMap;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// `_FOREIGN` (`manual` dahil) ve `sw._DENY`.
const FOREIGN: [&str; 6] = [
    "other",
    "conflict",
    "service",
    "brain_other",
    "brain_own",
    "manual",
];
const DENY: [&str; 5] = ["other", "conflict", "service", "brain_other", "brain_own"];

/// `urllib` yerine: belge okuması + sayı denetimi (`Some(None)` = yok; `None` = Python'a).
fn load(docs: &StateDocs, path: &Path) -> Option<Option<Json>> {
    let v = store::load(docs, path)?;
    (!v.as_ref().is_some_and(store::unsafe_number)).then_some(v)
}

/// `normalize_host`: `str(host or "").strip()`, `local` ve boş = "" (yerel).
fn normalize_host(v: Option<&Json>) -> String {
    let h = pycompat::strip(&pycompat::str_or_empty(v)).to_string();
    if h == "local" {
        String::new()
    } else {
        h
    }
}

/// `_project_meta`: `projects.json` VARSA nesne değerli, `valid_name` anahtarlar + uzak projelerin host'ları.
pub fn project_meta(
    docs: &StateDocs,
    path: &Path,
) -> Option<(Vec<String>, HashMap<String, String>)> {
    if std::fs::metadata(path).is_err() {
        return Some((Vec::new(), HashMap::new()));
    }
    let Some(Json::Object(m)) = load(docs, path)? else {
        return Some((Vec::new(), HashMap::new()));
    };
    let mut names: Vec<String> = m
        .iter()
        .filter(|(n, d)| valid_name(n) && d.as_object().is_some())
        .map(|(n, _)| n.clone())
        .collect();
    names.sort();
    let hosts = names
        .iter()
        .filter_map(|n| {
            let h = normalize_host(m[n.as_str()].get("host"));
            (!h.is_empty()).then(|| (n.clone(), h))
        })
        .collect();
    Some((names, hosts))
}

/// `sw.World` (yalnız çözümleme için gereken alanlar).
struct World {
    sid: String,
    owners: IndexMap<String, String>,
    conflicts: HashSet<String>,
    brains: HashMap<String, String>,
    services: Vec<(String, bool)>, // (ad, kapsam `exact` mı)
    hosts: HashMap<String, String>,
    owned: HashMap<String, String>,
    /// `index["brains"]` anahtarları (TÜM kimliklerin beyin adları; `brains` alanı kimlik için süzülmüş görünümdür).
    all_brains: BTreeSet<String>,
}

#[derive(PartialEq)]
enum Kind {
    Brain,
    Service,
    Project,
    None,
}

impl World {
    fn resolve(&self, name: &str) -> (Kind, String) {
        if name.is_empty() {
            return (Kind::None, String::new());
        }
        if self.brains.contains_key(name) || name.starts_with(BRAIN_PREFIX) {
            return (Kind::Brain, name.to_string());
        }
        for (s, exact) in &self.services {
            if name == s || (!exact && name.starts_with(s.as_str())) {
                return (Kind::Service, s.clone());
            }
        }
        let mut best = "";
        for p in self.owners.keys().chain(self.conflicts.iter()) {
            if derived_of(name, p) && p.len() > best.len() {
                best = p;
            }
        }
        let key = if best.is_empty() {
            self.registered_project(name)
        } else {
            best.to_string()
        };
        if key.is_empty() {
            (Kind::None, key)
        } else {
            (Kind::Project, key)
        }
    }

    /// `World.registered_project(name)`: adı hiçbir projeden türemeyen ama `owned`da kayıtlı oturumun (bu kimliğin) projesi,
    /// yoksa `""`.
    fn registered_project(&self, name: &str) -> String {
        let derives = |p: &String| derived_of(name, p);
        if name.is_empty() || self.owners.keys().any(derives) || self.conflicts.iter().any(derives)
        {
            return String::new();
        }
        self.owned
            .iter()
            .filter(|(p, o)| o.as_str() == name && self.owns(p))
            .map(|(p, _)| p.as_str())
            .min()
            .unwrap_or_default()
            .to_string()
    }

    fn class_of(&self, kind: &Kind, key: &str) -> &'static str {
        match kind {
            Kind::Brain => {
                if self.brains.get(key).is_some_and(|s| *s == self.sid) {
                    "brain_own"
                } else {
                    "brain_other"
                }
            }
            Kind::Service => "service",
            Kind::Project => {
                if self.conflicts.contains(key) {
                    "conflict"
                } else {
                    match self.owners.get(key) {
                        Some(o) if *o == self.sid => "own",
                        Some(o) if !o.is_empty() => "other",
                        _ => "adhoc",
                    }
                }
            }
            Kind::None => "adhoc",
        }
    }

    fn name_class(&self, name: &str) -> &'static str {
        let (k, key) = self.resolve(name);
        self.class_of(&k, &key)
    }

    fn owns(&self, project: &str) -> bool {
        !project.is_empty()
            && !self.conflicts.contains(project)
            && self.owners.get(project).is_some_and(|o| *o == self.sid)
    }

    fn project_key(&self, name: &str) -> String {
        match self.resolve(name) {
            (Kind::Project, key) if self.owns(&key) => key,
            _ => String::new(),
        }
    }

    fn is_manual(&self, name: &str, blueprint: Option<&str>) -> bool {
        let key = match blueprint {
            Some(b) if !b.is_empty() && b != name && self.owns(b) => b.to_string(),
            _ => self.project_key(name),
        };
        !key.is_empty() && self.owned.get(&key).is_some_and(|o| o != name)
    }

    fn session_class(&self, name: &str, blueprint: Option<&str>) -> &'static str {
        let c = self.name_class(name);
        if matches!(c, "brain_own" | "brain_other" | "service") {
            return c;
        }
        let mut b = "adhoc";
        if let Some(bp) = blueprint.filter(|b| !b.is_empty() && *b != name) {
            if self.brains.contains_key(bp) {
                b = "brain_other";
            } else if self.services.iter().any(|(s, _)| s == bp) {
                b = "service";
            } else if self.owners.contains_key(bp) || self.conflicts.contains(bp) {
                b = self.class_of(&Kind::Project, bp);
            }
        }
        if DENY.contains(&c) {
            return c;
        }
        if DENY.contains(&b) {
            return b;
        }
        if c != "own" && b != "own" {
            return "adhoc";
        }
        if self.is_manual(name, blueprint) {
            "manual"
        } else {
            "own"
        }
    }
}

/// `ownership_index(ids, brains=...)` + `world_for(sid, ...)`; `None` = Python'a.
fn build_world(docs: &StateDocs, sid: &str) -> Option<World> {
    let settings = store::settings(docs)?;
    let steward_dir = docs.dir().join("steward");
    let ids_cfg = settings.steward_ids();
    let mut cfg_brain: BTreeMap<String, String> = BTreeMap::new();
    for s in &ids_cfg {
        if let Ok(c) = settings.steward_config(s) {
            cfg_brain.insert(s.clone(), c.str_of("brain_name").to_string());
        }
    }
    let mut ids = discover_ids(&steward_dir);
    for s in &ids_cfg {
        if !ids.contains(s) {
            ids.push(s.clone());
        }
    }
    let reviewers = reviewer_ids(&settings);
    let mut by_sid: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut hosts_by: HashMap<String, HashMap<String, String>> = HashMap::new();
    for s in &ids {
        if reviewers.contains(s) {
            by_sid.insert(s.clone(), Vec::new());
            continue;
        }
        let path = if s == "default" {
            steward_dir.join("projects.json")
        } else {
            steward_dir.join("stewards").join(s).join("projects.json")
        };
        let (names, hosts) = project_meta(docs, &path)?;
        by_sid.insert(s.clone(), names);
        hosts_by.insert(s.clone(), hosts);
    }
    let services = load_services(docs, &steward_dir)?;
    let mut seen: IndexMap<&str, Vec<&str>> = IndexMap::new();
    for (s, names) in &by_sid {
        for n in names {
            let l = seen.entry(n.as_str()).or_default();
            if !l.contains(&s.as_str()) {
                l.push(s);
            }
        }
    }
    let owners_all: IndexMap<String, String> = seen
        .iter()
        .filter(|(_, s)| s.len() == 1)
        .map(|(n, s)| (n.to_string(), s[0].to_string()))
        .collect();
    let conflicts: HashSet<String> = seen
        .iter()
        .filter(|(_, s)| s.len() > 1)
        .map(|(n, _)| n.to_string())
        .collect();
    let mut brain_map: HashMap<String, String> = HashMap::new();
    let all_sids: BTreeSet<&String> = by_sid.keys().chain(cfg_brain.keys()).collect();
    for s in all_sids {
        let name = cfg_brain
            .get(s)
            .filter(|b| !b.is_empty())
            .cloned()
            .unwrap_or_else(|| brain_name_for(s));
        brain_map.insert(name, s.clone());
    }
    let hosts: HashMap<String, String> = owners_all
        .iter()
        .filter_map(|(p, s)| {
            hosts_by
                .get(s)
                .and_then(|h| h.get(p))
                .map(|h| (p.clone(), h.clone()))
        })
        .collect();
    // world_for: bu kimliğin beyni (`_world`: `steward_config(sid).brain_name`)
    let cfg = settings.steward_config(sid).ok()?;
    let all_brains: BTreeSet<String> = brain_map.keys().cloned().collect();
    let mut brains: HashMap<String, String> =
        brain_map.into_iter().filter(|(_, s)| s != sid).collect();
    let own_brain = cfg.str_of("brain_name");
    brains.insert(
        if own_brain.is_empty() {
            brain_name_for(sid)
        } else {
            own_brain.to_string()
        },
        sid.to_string(),
    );
    // `state.owned`: `dict(load_state(sid).get("owned") or {})`
    let state = match load(docs, &store::root(docs, sid).join("state.json"))? {
        Some(Json::Object(m)) => m,
        _ => Map::new(),
    };
    let owned = match state.get("owned") {
        None | Some(Json::Null) => HashMap::new(),
        Some(Json::Object(m)) => m
            .iter()
            .map(|(k, v)| (k.clone(), pycompat::str_or_empty(Some(v))))
            .collect(),
        Some(v) if !v.truthy() => HashMap::new(),
        Some(_) => return None,
    };
    Some(World {
        sid: sid.to_string(),
        owners: owners_all,
        conflicts,
        brains,
        services,
        hosts,
        owned,
        all_brains,
    })
}

/// `services.json` -> (ad, kapsam `exact` mı), dosya sırasıyla (`valid_name` süzgeci). `None` = Python'a.
fn load_services(docs: &StateDocs, steward_dir: &Path) -> Option<Vec<(String, bool)>> {
    let svc_raw = match load(docs, &steward_dir.join("services.json"))? {
        Some(Json::Object(m)) => m,
        _ => Map::new(),
    };
    Some(
        svc_raw
            .iter()
            .filter(|(n, _)| valid_name(n))
            .map(|(n, r)| {
                let exact = r
                    .as_object()
                    .and_then(|m| m.get("match"))
                    .is_some_and(|v| v.as_str() == Some("exact"));
                (n.clone(), exact)
            })
            .collect(),
    )
}

/// Rezerve ad / önek denetimi için sahiplik indeksi görünümü (`web_steward._ownership_index()` ya da `steward.ownership_index()`).
pub(crate) struct Index {
    /// `index["owners"]` (çakışmasız projeler -> kimlik).
    pub owners: IndexMap<String, String>,
    /// `index["brains"]` anahtarları.
    pub brains: BTreeSet<String>,
    /// `index["services"]`: (ad, kapsam `exact` mı), dosya sırasıyla.
    pub services: Vec<(String, bool)>,
}

/// `web_steward._ownership_index()`: ayardaki kimlikler + `steward_config(s).brain_name` ile. `None` = Python'a.
pub(crate) fn web_index(docs: &StateDocs) -> Option<Index> {
    let w = build_world(docs, "default")?;
    Some(Index {
        owners: w.owners,
        brains: w.all_brains,
        services: w.services,
    })
}

/// `steward.ownership_index()` (argümansız: yalnız DİSKTEKİ kimlikler, beyin adları `brain_name_for`). `owners` boştur (yalnız
/// `reserved_reason` için). Python her kimliğin `projects.json`unu okur (bozuksa kanıt yedeği yazar): burada bozuk ya da
/// okunamayan belge `None` (= Python'a).
pub(crate) fn core_index(docs: &StateDocs) -> Option<Index> {
    let steward_dir = docs.dir().join("steward");
    let settings = store::settings(docs)?;
    let reviewers = reviewer_ids(&settings);
    let ids = discover_ids(&steward_dir);
    for s in &ids {
        if reviewers.contains(s) {
            continue;
        }
        let path = if s == "default" {
            steward_dir.join("projects.json")
        } else {
            steward_dir.join("stewards").join(s).join("projects.json")
        };
        project_meta(docs, &path)?;
    }
    Some(Index {
        owners: IndexMap::new(),
        brains: ids.iter().map(|s| brain_name_for(s)).collect(),
        services: load_services(docs, &steward_dir)?,
    })
}

impl Index {
    /// `steward.reserved_reason(name, index)`: neden ya da `""`.
    pub(crate) fn reserved_reason(&self, name: &str) -> String {
        let mut brains: BTreeSet<&str> = self.brains.iter().map(String::as_str).collect();
        brains.insert(BRAIN_PREFIX);
        for b in brains {
            if name == b || b.starts_with(name) || name.starts_with(b) {
                return format!("brain name {b}");
            }
        }
        for (s, exact) in &self.services {
            if name == s || (!exact && name.starts_with(s.as_str())) {
                return format!("service {s}");
            }
        }
        String::new()
    }
}

/// `Session.base`: `^([a-z]+)\d*(?:_\d+)*$` ile eşleşirse harf öneki, değilse ad.
fn session_base(name: &str) -> &str {
    let letters = name.bytes().take_while(u8::is_ascii_lowercase).count();
    if letters == 0 {
        return name;
    }
    let mut rest = name[letters..].chars().peekable();
    while rest.peek().is_some_and(|c| pycompat::is_re_digit(*c)) {
        rest.next();
    }
    while rest.peek() == Some(&'_') {
        rest.next();
        let mut n = 0;
        while rest.peek().is_some_and(|c| pycompat::is_re_digit(*c)) {
            rest.next();
            n += 1;
        }
        if n == 0 {
            return name;
        }
    }
    if rest.peek().is_some() {
        name
    } else {
        &name[..letters]
    }
}

pub(crate) struct Ctx {
    world: World,
    projects: Vec<String>,
    instances: Map,
}

impl Ctx {
    /// `(rec or {}).get("blueprint")`: dize ya da yok; başka tür (Python hashleme/karşılaştırma farkı) `None` = Python'a.
    fn blueprint(&self, name: &str) -> Option<Option<String>> {
        match self.instances.get(name).and_then(Json::as_object) {
            None => Some(None),
            Some(m) => match m.get("blueprint") {
                None | Some(Json::Null) => Some(None),
                Some(Json::Str(s)) => Some(Some(s.clone())),
                Some(_) => None,
            },
        }
    }

    fn project_key(&self, name: &str) -> Option<&String> {
        let mut best: Option<&String> = None;
        for p in &self.projects {
            if derived_of(name, p) && best.is_none_or(|b| p.len() > b.len()) {
                best = Some(p);
            }
        }
        best
    }

    /// `_project_for_session(name, projects, world)`: `Some(Some(proje))`, `Some(None)`, `None` = Python'a.
    pub(crate) fn project_for_session(&self, name: &str) -> Option<Option<String>> {
        let (kind, key) = self.world.resolve(name);
        if kind == Kind::Project && self.world.hosts.get(&key).is_some_and(|h| !h.is_empty()) {
            let known = self.projects.contains(&key);
            return Some(
                if !known || FOREIGN.contains(&self.world.name_class(name)) {
                    None
                } else {
                    Some(key)
                },
            );
        }
        let bp = self.blueprint(name)?;
        let p = if self.projects.iter().any(|p| p == name) {
            Some(name.to_string())
        } else if let Some(b) = bp.as_ref().filter(|b| self.projects.contains(b)) {
            Some(b.clone())
        } else {
            self.project_key(name).cloned().or_else(|| {
                let key = self.world.registered_project(name);
                self.projects.contains(&key).then_some(key)
            })
        };
        let Some(p) = p else { return Some(None) };
        let cls = self.world.session_class(name, bp.as_deref());
        if cls == "manual" && name == p {
            return Some(Some(p));
        }
        Some(if FOREIGN.contains(&cls) {
            None
        } else {
            Some(p)
        })
    }
}

/// `sid`in çözümleme bağlamı (`projects.json` adları + dünya + instance kayıtları); `None` = Python'a.
pub(crate) fn build_ctx(docs: &StateDocs, sid: &str) -> Option<Ctx> {
    let sid_root = store::root(docs, sid);
    let projects: Vec<String> = match load(docs, &sid_root.join("projects.json"))? {
        Some(Json::Object(m)) => m
            .iter()
            .filter(|(n, d)| valid_name(n) && d.as_object().is_some())
            .map(|(n, _)| n.clone())
            .collect(),
        _ => Vec::new(),
    };
    let world = build_world(docs, sid)?;
    let instances = match Instances::new(docs).read_strict().ok()? {
        Json::Object(m) => match m.get("instances") {
            Some(Json::Object(i)) => i.clone(),
            _ => Map::new(),
        },
        _ => Map::new(),
    };
    Some(Ctx {
        world,
        projects,
        instances,
    })
}

/// `_resolved_local_name(name, sid)`; `live` = `_scan()` oturum adları (sırayla). `None` = Python'a.
pub fn resolved_local_name(
    docs: &StateDocs,
    sid: &str,
    name: &str,
    live: &[String],
) -> Option<String> {
    if live.iter().any(|n| n == name) {
        return Some(name.to_string()); // `_running`: tam ad
    }
    if name.contains('\n') || live.iter().any(|n| n.contains('\n')) {
        return None;
    }
    let cx = build_ctx(docs, sid)?;
    let p = cx.project_for_session(name)?;
    let mut hits: Vec<&String> = Vec::new();
    for x in live {
        let keep = match &p {
            None => {
                if x == name {
                    false
                } else {
                    let bp_hit = match cx.instances.get(x.as_str()).and_then(Json::as_object) {
                        Some(m) => m.get("blueprint").and_then(Json::as_str) == Some(name),
                        None => false,
                    };
                    bp_hit || session_base(x) == name
                }
            }
            Some(p) => cx.project_for_session(x)?.is_some_and(|q| q == *p),
        };
        if keep {
            hits.push(x);
        }
    }
    Some(if hits.len() == 1 {
        hits[0].clone()
    } else {
        name.to_string()
    })
}

/// [`crate::post::handle_plus`]e verilecek çözücü: kimlik + ad -> çözülmüş ad (`None` = Python'a). `live` = `_scan()` adları.
pub fn live_resolver<'a>(
    docs: &'a StateDocs,
    live: &'a [String],
) -> impl Fn(&str, &str) -> Option<String> + 'a {
    move |sid, name| resolved_local_name(docs, sid, name, live)
}

/// `ownership()` (`ownership_index(steward_ids())`) `owners` + `hosts` bölümleri; `sid` geçerli kimlik olmalı (`None` = Python'a).
pub(crate) fn owners_hosts(
    docs: &StateDocs,
    sid: &str,
) -> Option<(IndexMap<String, String>, HashMap<String, String>)> {
    let w = build_world(docs, sid)?;
    Some((w.owners, w.hosts))
}

/// `web_steward._name_host(name)`: ad (varsayılan kimliğin dünyasında, GLOBAL çözümle) uzak host'lu bir projeye çözülüyorsa host'u,
/// değilse `""` (yerel). Python bozuk ayarda `""` yutar; burada okunamayan her şey `None` = Python'a.
pub(crate) fn name_host(docs: &StateDocs, name: &str) -> Option<String> {
    if name.contains('\n') {
        return None;
    }
    let w = build_world(docs, "default")?;
    Some(match w.resolve(name) {
        (Kind::Project, key) => w.hosts.get(&key).cloned().unwrap_or_default(),
        _ => String::new(),
    })
}

/// GET görünümlerinin (`projview`) kullandığı dünya soruları; hepsi `web_steward`in aynı adlı işlevleri.
impl Ctx {
    /// `world.host_of(project)`.
    pub(crate) fn host_of(&self, project: &str) -> String {
        self.world.hosts.get(project).cloned().unwrap_or_default()
    }

    /// `_name_host_in(name, projects, world)` = `_locate(...)[0]`: `world.host_of(key) or (p.host if p else "")`.
    /// `project_hosts`: bu kimliğin projeleri -> normalize `host` (`load_projects`).
    pub(crate) fn name_host_in(
        &self,
        name: &str,
        project_hosts: &IndexMap<String, String>,
    ) -> String {
        match self.world.resolve(name) {
            (Kind::Project, key) => {
                let h = self.host_of(&key);
                if !h.is_empty() {
                    h
                } else {
                    project_hosts.get(&key).cloned().unwrap_or_default()
                }
            }
            _ => String::new(),
        }
    }

    /// `_running_names_for(live, projects, world, remote)`; `live` = `(oturum adı)` sırayla. `None` = Python'a.
    pub(crate) fn running_names(
        &self,
        live: &[String],
        project_hosts: &IndexMap<String, String>,
        remote: &[String],
    ) -> Option<std::collections::HashSet<String>> {
        let kept: Vec<&String> = if self.world.hosts.is_empty() {
            live.iter().collect()
        } else {
            live.iter()
                .filter(|n| self.name_host_in(n, project_hosts).is_empty())
                .collect()
        };
        let mut out: HashSet<String> = kept.iter().map(|n| n.to_string()).collect();
        for n in &kept {
            let base = session_base(n);
            let known = self.world.owners.contains_key(base) || self.world.conflicts.contains(base);
            if !known || !FOREIGN.contains(&self.world.session_class(n, None)) {
                out.insert(base.to_string());
            }
            if let Some(p) = self.project_for_session(n)? {
                out.insert(p);
            }
        }
        for n in remote {
            out.insert(n.clone());
            if let Some(p) = self.project_for_session(n)? {
                out.insert(p);
            }
        }
        Some(out)
    }
}
