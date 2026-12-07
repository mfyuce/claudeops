//! Kimlik görünümü (`World`), değnekçinin izlediği oturumlar, durum satırı seçimi ve teslim oturumu (grup 2). Hepsi SAF:
//! sahiplik indeksi, görünümler ve günlük olayları çağırandan gelir.

use crate::cards::BadValue;
use crate::consts_gen::*;
use crate::identity::{self, OwnershipIndex};
use crate::prompts::object_of;
use crate::pyc;
use crate::tour::OpenWork;
use crate::types::{Action, Config, Project, Question, SessionView, World};
use chrono::{Datelike, Local, NaiveDate, TimeZone};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::sync::LazyLock;

type Doc = Map<String, Value>;
type Fancy = LazyLock<Option<fancy_regex::Regex>>;

/// `time.strptime(s, "%Y-%m-%dT%H:%M:%S")` deseni (`_strptime`: büyük/küçük harf duyarsız, tek haneli alanlar geçerli).
static STAMP_RE: Fancy = LazyLock::new(|| {
    pyc::py_regex(concat!(
        r"(?i)^(\d\d\d\d)-(1[0-2]|0[1-9]|[1-9])-(3[01]|[12]\d|0[1-9]|[1-9]| [1-9])",
        r"T(2[0-3]|[0-1]\d|\d):([0-5]\d|\d):(6[01]|[0-5]\d|\d)$"
    ))
});

impl World {
    /// Proje bu tick'te başlatılamaz mı (host erişilemez ya da kota tutuyor).
    ///
    /// py: World.start_held
    pub fn start_held(&self, project: &str) -> bool {
        self.unavailable.contains(project) || self.quota_held.contains(project)
    }

    /// Projenin host'u ("" = yerel).
    ///
    /// py: World.host_of
    pub fn host_of(&self, project: &str) -> &str {
        self.hosts.get(project).map_or("", String::as_str)
    }

    /// Projenin sahibi ("" = sahipsiz ya da çakışmalı).
    ///
    /// py: World.owner_of
    pub fn owner_of(&self, project: &str) -> &str {
        if self.conflicts.contains(project) {
            return "";
        }
        self.owners.get(project).map_or("", String::as_str)
    }

    /// py: World.owns
    pub fn owns(&self, project: &str) -> bool {
        !project.is_empty() && self.owner_of(project) == self.sid
    }

    /// Yalnız bu kimliğin (çakışmasız) projeleri.
    ///
    /// py: World.own_projects
    pub fn own_projects(&self, projects: &IndexMap<String, Project>) -> IndexMap<String, Project> {
        projects.iter().filter(|(n, _)| self.owns(n)).map(|(n, p)| (n.clone(), p.clone())).collect()
    }

    /// py: World._owner_tag
    pub fn owner_tag(&self, project: &str) -> &str {
        if self.conflicts.contains(project) {
            return "!conflict";
        }
        self.owners.get(project).map_or("", String::as_str)
    }

    /// Oturum adı -> (tür, anahtar): tür `brain` | `service` | `project` | "".
    ///
    /// py: World.resolve
    pub fn resolve(&self, name: &str) -> (&'static str, String) {
        if name.is_empty() {
            return ("", String::new());
        }
        if self.brains.contains_key(name) || name.starts_with(BRAIN_PREFIX) {
            return ("brain", name.to_string());
        }
        for (s, rec) in &self.services {
            let exact = rec.get("match").and_then(Value::as_str) == Some("exact");
            if name == s || (!exact && name.starts_with(s.as_str())) {
                return ("service", s.clone());
            }
        }
        let names = self.owners.keys().chain(self.conflicts.iter()).map(String::as_str);
        match identity::project_key(name, names) {
            "" => ("", String::new()),
            key => ("project", key.to_string()),
        }
    }

    /// py: World._class
    pub fn class(&self, kind: &str, key: &str) -> &'static str {
        match kind {
            "brain" if self.brains.get(key) == Some(&self.sid) => "brain_own",
            "brain" => "brain_other",
            "service" => "service",
            "project" if self.conflicts.contains(key) => "conflict",
            "project" => match self.owners.get(key).map_or("", String::as_str) {
                owner if owner == self.sid => "own",
                "" => "adhoc",
                _ => "other",
            },
            _ => "adhoc",
        }
    }

    /// Yalnız ada göre sınıf.
    ///
    /// py: World.name_class
    pub fn name_class(&self, name: &str) -> &'static str {
        let (kind, key) = self.resolve(name);
        self.class(kind, &key)
    }

    /// Ad + (varsa) instance blueprint'i: `own` | `manual` | `other` | `conflict` | `adhoc` | `brain_own` |
    /// `brain_other` | `service`.
    ///
    /// py: World.session_class
    pub fn session_class(&self, name: &str, blueprint: Option<&str>) -> &'static str {
        let c = self.name_class(name);
        if matches!(c, "brain_own" | "brain_other" | "service") {
            return c;
        }
        let mut b = "adhoc";
        if let Some(bp) = blueprint.filter(|bp| !bp.is_empty() && *bp != name) {
            if self.brains.contains_key(bp) {
                b = "brain_other";
            } else if self.services.contains_key(bp) {
                b = "service";
            } else if self.owners.contains_key(bp) || self.conflicts.contains(bp) {
                b = self.class("project", bp);
            }
        }
        if P_DENY.contains(&c) {
            return c;
        }
        if P_DENY.contains(&b) {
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

    /// Oturumun ait olduğu (bu kimliğin) proje adı: blueprint öncelikli; yoksa "".
    ///
    /// py: World.owned_key
    pub fn owned_key(&self, name: &str, blueprint: Option<&str>) -> String {
        match blueprint {
            Some(bp) if bp != name && self.owns(bp) => bp.to_string(),
            _ => self.project_key(name),
        }
    }

    /// Projenin sahiplik kaydı var ve bu oturum kayıttaki ad değil: sahibin elle açtığı oturum.
    ///
    /// py: World.is_manual
    pub fn is_manual(&self, name: &str, blueprint: Option<&str>) -> bool {
        let key = self.owned_key(name, blueprint);
        !key.is_empty() && self.owned.get(&key).is_some_and(|o| o != name)
    }

    /// Ad bu kimliğin projesine çözülüyorsa proje adı, değilse "".
    ///
    /// py: World.project_key
    pub fn project_key(&self, name: &str) -> String {
        match self.resolve(name) {
            ("project", key) if self.owns(&key) => key,
            _ => String::new(),
        }
    }
}

/// `ownership_index()` çıktısından kimliğin görünümü. `owned`: `state.owned` (boş değer -> "").
///
/// py: world_for
pub fn world_for(
    sid: &str,
    index: &OwnershipIndex,
    brain_name: &str,
    starts_left: Option<i64>,
    owned: Option<&Map<String, Value>>,
) -> World {
    let mut brains: IndexMap<String, String> =
        index.brains.iter().filter(|(_, s)| *s != sid).map(|(n, s)| (n.clone(), s.clone())).collect();
    let mine = if brain_name.is_empty() { identity::brain_name_for(sid) } else { brain_name.to_string() };
    brains.insert(mine, sid.to_string());
    World {
        sid: sid.to_string(),
        owners: index.owners.clone(),
        conflicts: index.conflicts.keys().cloned().collect(),
        brains,
        services: index.services.clone(),
        is_adhoc_owner: sid == "default",
        starts_left,
        hosts: index.hosts.clone(),
        owned: owned
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), if pyc::truthy(v) { pyc::str_of(v) } else { String::new() }))
            .collect(),
        unavailable: BTreeSet::new(),
        quota_held: BTreeSet::new(),
        closed: BTreeSet::new(),
    }
}

// ── değnekçinin izlediği oturumlar ────────────────────────────────────────────

/// `str(d.get(key) or "")`
fn text_of(d: &Map<String, Value>, key: &str) -> String {
    d.get(key).filter(|v| pyc::truthy(v)).map(pyc::str_of).unwrap_or_default()
}

/// Yerel saatli olay damgasının epoch karşılığı (`time.mktime(time.strptime(..))`); biçim bozuksa `None`.
fn local_epoch(stamp: &str) -> Option<f64> {
    let caps = STAMP_RE.as_ref()?.captures(stamp).ok()??;
    let field = |i: usize| caps.get(i).and_then(|m| pyc::to_int(&Value::from(m.as_str())));
    let small = |i: usize| field(i).and_then(|v| u32::try_from(v).ok());
    let date = NaiveDate::from_ymd_opt(i32::try_from(field(1)?).ok()?, small(2)?, small(3)?)?;
    if date.year() < 1 {
        return None;
    }
    let second = field(6)?;
    let extra = (second - 59).max(0);
    let naive = date.and_hms_opt(small(4)?, small(5)?, u32::try_from(second - extra).ok()?)?;
    let local = Local.from_local_datetime(&naive).earliest().map(|t| t.timestamp()).or_else(|| {
        // yaz saati boşluğu: bir saat sonrasından geri hesapla
        let later = naive.checked_add_signed(chrono::TimeDelta::hours(1))?;
        Local.from_local_datetime(&later).earliest().map(|t| t.timestamp() - 3600)
    })?;
    Some((local + extra) as f64)
}

/// Değnekçi bu oturumu kendisi açtı ya da sürdü mü (olay günlüğünde kanıt)?
///
/// py: owned_evidence
pub fn owned_evidence(events: &[Map<String, Value>], name: &str, project: &str, started_at: f64) -> bool {
    for e in events {
        let Some(ev) = e.get("event").and_then(Value::as_str).filter(|ev| OWNED_EVIDENCE_EVENTS.contains(ev)) else {
            continue;
        };
        if e.get("ok") == Some(&Value::Bool(false)) {
            continue;
        }
        let kind_ok = e.get("kind").and_then(Value::as_str).is_some_and(|k| P_OWNED_EVIDENCE_KINDS.contains(&k));
        if ev == "action" && !kind_ok {
            continue;
        }
        if ev == "outcome" && e.get("result").and_then(Value::as_str) != Some("changed") {
            continue;
        }
        let n = text_of(e, "name");
        if n == name {
            return true;
        }
        if n == project && started_at != 0.0 {
            let ts = text_of(e, "ts");
            if local_epoch(pyc::head(&ts, 19)).is_some_and(|ts| ts >= started_at) {
                return true;
            }
        }
    }
    false
}

/// `manual_hold_step` sorusu: `{project, session, text}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldAsk {
    pub project: String,
    pub session: String,
    pub text: String,
}

/// `manual_hold_step` cevap çözümü: `{question_id, project, session, adopt}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldResolved {
    pub question_id: String,
    pub project: String,
    pub session: String,
    pub adopt: bool,
}

/// `manual_hold_step` dönüşü: (yeni `hold`, sorulacaklar, çözülenler).
pub type HoldStep = (Map<String, Value>, Vec<HoldAsk>, Vec<HoldResolved>);

/// L2 bayat izleme kaydı: kayıtlı ad kapalı + sahibin elle açtığı TEK oturum `MANUAL_HOLD_ASK_SECONDS` sürünce sahibe bir kez
/// "izleyeyim mi?"; açık olumlu cevapta benimse. Bozuk `since` Python'da `float()` istisnasıydı: `Err`.
///
/// py: manual_hold_step
pub fn manual_hold_step(
    hold: &Map<String, Value>,
    views: &[SessionView],
    world: &World,
    projects: &IndexMap<String, Project>,
    questions: &[Question],
    now: f64,
    lang: &str,
) -> Result<HoldStep, BadValue> {
    let mut out: Map<String, Value> =
        hold.iter().filter(|(_, v)| v.is_object()).map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut asks = Vec::new();
    let mut resolved: Vec<HoldResolved> = Vec::new();
    let mut manual: IndexMap<String, Vec<String>> = IndexMap::new();
    let running: BTreeSet<&str> = views.iter().filter(|v| v.running).map(|v| v.name.as_str()).collect();
    for v in views.iter().filter(|v| v.running) {
        if world.session_class(&v.name, v.blueprint.as_deref()) == "manual" {
            let key = world.owned_key(&v.name, v.blueprint.as_deref());
            if !key.is_empty() {
                manual.entry(key).or_default().push(v.name.clone());
            }
        }
    }
    for q in questions {
        if q.status != "answered" || q.delivered_at != 0.0 || q.source != OWNED_ADOPT_SOURCE {
            continue;
        }
        let sess = match out.get(&q.project).and_then(|r| r.get("session")) {
            Some(v) if pyc::truthy(v) => match v {
                Value::String(s) => s.clone(),
                Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
                other => other.to_string(),
            },
            _ => String::new(),
        };
        let only = manual.get(&q.project).is_some_and(|n| n.len() == 1 && n[0] == sess);
        let adopt = !sess.is_empty()
            && only
            && crate::idletext::is_open_answer(&q.answer)
            && !crate::idletext::is_negative_answer(&q.answer);
        resolved.push(HoldResolved { question_id: q.id.clone(), project: q.project.clone(), session: sess, adopt });
        if adopt {
            out.shift_remove(&q.project);
        }
    }
    let adopted: BTreeSet<&str> = resolved.iter().filter(|r| r.adopt).map(|r| r.project.as_str()).collect();
    let mut keep: BTreeSet<String> = BTreeSet::new();
    let mut keys: Vec<&String> = manual.keys().collect();
    keys.sort();
    for proj in keys {
        let names = &manual[proj];
        let reg = world.owned.get(proj).cloned().unwrap_or_default();
        let skip = match projects.get(proj) {
            None => true,
            Some(p) => matches!(p.phase.as_str(), "done" | "paused"),
        };
        if adopted.contains(proj.as_str())
            || skip
            || names.len() != 1
            || reg.is_empty()
            || running.contains(reg.as_str())
        {
            continue;
        }
        keep.insert(proj.clone());
        let mut r: Map<String, Value> = match out.get(proj) {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        if r.get("session") != Some(&Value::String(names[0].clone())) {
            r = Map::new();
            r.insert("since".into(), Value::from(now));
            r.insert("session".into(), Value::String(names[0].clone()));
        }
        let asked = r.get("asked").is_some_and(pyc::truthy);
        if !asked && now - crate::tick::float_or(r.get("since"), now)? >= MANUAL_HOLD_ASK_SECONDS as f64 {
            let hours = MANUAL_HOLD_ASK_SECONDS / 3600;
            let n = &names[0];
            let text = if lang == "en" {
                format!(
                    "{proj}: the registered session '{reg}' has not run for {hours}+ h while your own session '{n}' works on the \
                     project, so the steward gives it no tours. Should the steward track '{n}' (yes) or keep waiting (no)?"
                )
            } else {
                format!(
                    "{proj}: kayıtlı oturum '{reg}' {hours}+ saattir çalışmıyor, projede sizin açtığınız '{n}' çalışıyor; değnekçi \
                     bu yüzden projeye tur vermiyor. '{n}' izlensin mi (evet), yoksa beklensin mi (hayır)?"
                )
            };
            asks.push(HoldAsk { project: proj.clone(), session: n.clone(), text });
            r.insert("asked".into(), Value::Bool(true));
        }
        out.insert(proj.clone(), Value::Object(r));
    }
    out.retain(|k, _| keep.contains(k));
    Ok((out, asks, resolved))
}

// ── boşta kalan elle açılmış oturumu benimseme ───────────────────────────────

/// Sahibin `session` için "izlenmesin" kaydı mı: o adı anan (adı ayırt edilemeyen `owned_adopt` sorusu her ad için)
/// ertelenmiş ya da açıkça olumlu olmayan cevap almış izleme sorusu. Değnekçinin kendi kapatma cevabı sayılmaz.
///
/// py: _manual_refusal
pub fn manual_refusal(q: &Question, session: &str) -> bool {
    let texts = || std::iter::once(&q.text).chain(&q.prev_texts).chain(&q.extra_texts);
    let about = MANUAL_ASK_MARKS.iter().any(|m| {
        let mark = format!("{m}{session}'");
        texts().any(|t| t.contains(&mark))
    });
    let named = MANUAL_ASK_MARKS.iter().any(|m| texts().any(|t| t.contains(m)));
    if !about && (named || q.source != OWNED_ADOPT_SOURCE) {
        return false;
    }
    if q.status == "open" {
        return q.deferred_until != 0.0;
    }
    q.answer != OWNED_AUTO_ADOPT_ANSWER
        && !(crate::idletext::is_open_answer(&q.answer) && !crate::idletext::is_negative_answer(&q.answer))
}

/// `state.manual_block` ({proje: [ad]}): geri alınmış ad. Okunamayan kayıt = engelli.
///
/// py: manual_adopt_blocked
pub fn manual_adopt_blocked(state: &Doc, project: &str, session: &str) -> bool {
    match state.get("manual_block") {
        None | Some(Value::Null) => false,
        Some(Value::Object(block)) => match block.get(project) {
            None | Some(Value::Null) => false,
            Some(Value::Array(names)) => names.iter().any(|n| n.as_str() == Some(session)),
            Some(_) => true,
        },
        Some(_) => true,
    }
}

fn object_or_empty(v: Option<&Value>) -> Map<String, Value> {
    v.and_then(Value::as_object).cloned().unwrap_or_default()
}

/// `session`ı `state.manual_block`a ekler (en çok `MANUAL_BLOCK_KEEP` ad).
///
/// py: _block_manual
pub fn block_manual(state: &mut Doc, project: &str, session: &str) {
    let mut block = object_or_empty(state.get("manual_block"));
    let mut names: Vec<Value> = match block.get(project) {
        Some(Value::Array(old)) => old.iter().filter(|n| n.as_str() != Some(session)).cloned().collect(),
        _ => Vec::new(),
    };
    names.push(Value::String(session.to_string()));
    let skip = names.len().saturating_sub(MANUAL_BLOCK_KEEP as usize);
    block.insert(project.to_string(), Value::Array(names.split_off(skip)));
    state.insert("manual_block".into(), Value::Object(block));
}

/// `cops steward owned set|clear` (`session` yok = clear) -> (yeni durum, kendiliğinden benimsenmesi engellenen ad ya
/// da ""). Kendiliğinden benimsemeyi geri alırken `clear` kaydı silmez, "" yazar; o kayıt ikinci `clear` ile de silinmez.
///
/// py: owned_override
pub fn owned_override(state: &Doc, project: &str, session: Option<&str>) -> Result<(Doc, String), BadValue> {
    let mut st = state.clone();
    let mut owned = crate::tick::dict_of(st.get("owned"))?;
    let prev = owned.get(project).filter(|v| pyc::truthy(v)).map(pyc::str_of).unwrap_or_default();
    let mut adopted = object_or_empty(st.get("manual_adopted"));
    let changed = session != Some(prev.as_str());
    let undo = changed
        && !prev.is_empty()
        && adopted.get(project).and_then(|r| r.get("session")).and_then(Value::as_str) == Some(prev.as_str());
    let mut undone: Vec<Value> = st.get("manual_undone").and_then(Value::as_array).cloned().unwrap_or_default();
    let listed = undone.iter().any(|p| p.as_str() == Some(project));
    let keep = undo || (prev.is_empty() && owned.contains_key(project) && listed);
    match session {
        Some(s) => {
            owned.insert(project.to_string(), Value::String(s.to_string()));
        }
        None if keep => {
            owned.insert(project.to_string(), Value::String(String::new()));
        }
        None => {
            owned.shift_remove(project);
        }
    }
    let blocked = if !prev.is_empty() && changed && (session.is_none() || undo) { prev } else { String::new() };
    if !blocked.is_empty() {
        block_manual(&mut st, project, &blocked);
    }
    if changed && adopted.shift_remove(project).is_some() {
        st.insert("manual_adopted".into(), Value::Object(adopted));
    }
    let marked = session.is_none() && keep;
    if marked != listed {
        undone.retain(|p| p.as_str() != Some(project));
        if marked {
            undone.push(Value::String(project.to_string()));
        }
        st.insert("manual_undone".into(), Value::Array(undone));
    }
    st.insert("owned".into(), Value::Object(owned));
    Ok((st, blocked))
}

/// Sahibe tek bildirimin gövdesi (geri alma komutuyla).
///
/// py: manual_adopt_notice
pub fn manual_adopt_notice(project: &str, prev: &str, session: &str, open_work: i64, sid: &str, lang: &str) -> String {
    let hours = MANUAL_HOLD_ASK_SECONDS / 3600;
    let flag = if sid == "default" { String::new() } else { format!(" -s {sid}") };
    let cmd = format!("py/cops steward{flag} owned clear {project}");
    if lang == "en" {
        format!(
            "{project}: the registered session '{prev}' is not running; your own session '{session}' has been idle for {hours}+ h \
             and TODO has {open_work} open item(s), so the steward now tracks '{session}'.\n→ undo: {cmd}"
        )
    } else {
        format!(
            "{project}: kayıtlı oturum '{prev}' çalışmıyor; elle açtığınız '{session}' {hours}+ saattir boşta ve TODO'da {open_work} \
             açık iş var: değnekçi artık '{session}' oturumunu izliyor.\n→ geri al: {cmd}"
        )
    }
}

/// `idle_confirmed(oturum adı)`: uygulayıcının sıkı boşta doğrulaması.
pub type Confirm<'a> = &'a dyn Fn(&str) -> bool;

/// `manual_adopt_step` girdisi.
#[derive(Clone, Copy)]
pub struct AdoptInput<'a> {
    pub state: &'a Doc,
    pub views: &'a [SessionView],
    pub world: &'a World,
    pub questions: &'a [Question],
    pub now: f64,
    pub open_work: Option<OpenWork<'a>>,
    pub idle_confirmed: Option<Confirm<'a>>,
}

/// Tek proje denetimi: tüm koşullar kanıtlıysa `manual_adopt` eylemi. Bilinmeyen her değer "hayır"dır; geri çağrılar
/// yalnız ucuz koşulların hepsi sağlanınca sorulur.
///
/// py: _manual_adopt_candidate
pub fn manual_adopt_candidate(input: &AdoptInput<'_>, name: &str, proj: &Project) -> Option<Action> {
    let AdoptInput { state, views, world, questions, now, open_work, idle_confirmed } = *input;
    if matches!(proj.phase.as_str(), "done" | "paused")
        || proj.only_task
        || !proj.host.is_empty()
        || !world.host_of(name).is_empty()
        || world.unavailable.contains(name)
    {
        return None;
    }
    let reg = world.owned.get(name).filter(|r| !r.is_empty())?;
    let recorded = state.get("owned").and_then(Value::as_object)?.get(name).and_then(Value::as_str);
    if recorded != Some(reg.as_str()) || views.iter().any(|v| v.running && &v.name == reg) {
        return None;
    }
    let mine: Vec<&SessionView> = views
        .iter()
        .filter(|v| {
            v.running
                && (world.owned_key(&v.name, v.blueprint.as_deref()) == name
                    || world.project_key(&v.name) == name
                    || v.blueprint.as_deref() == Some(name))
        })
        .collect();
    let [v] = mine.as_slice() else { return None };
    if world.session_class(&v.name, v.blueprint.as_deref()) != "manual"
        || world.owned_key(&v.name, v.blueprint.as_deref()) != name
    {
        return None;
    }
    if v.cli != "claude"
        || !v.tmux
        || !identity::normalize_host(&Value::String(v.host.clone())).is_empty()
        || v.busy != Some(false)
    {
        return None;
    }
    if v.subagent_active || v.subagent_unknown || v.question_open || !v.waiting_for.is_empty() {
        return None;
    }
    let hold = state.get("manual_hold")?.get(name)?.as_object()?;
    if hold.get("session").and_then(Value::as_str) != Some(v.name.as_str()) {
        return None;
    }
    let since = hold.get("since").filter(|s| s.is_number()).and_then(Value::as_f64)?;
    let wait = MANUAL_HOLD_ASK_SECONDS as f64;
    if !(since > 0.0 && now - since >= wait) {
        return None;
    }
    let sent = match state.get("last_directive_at") {
        None => 0.0,
        Some(stamps) => match stamps.as_object()?.get(&v.name) {
            None => 0.0,
            Some(s) => s.as_f64().filter(|_| s.is_number())?,
        },
    };
    let seen = [v.last_activity, v.owner_input_at, v.started_at];
    if !seen.iter().all(|t| *t > 0.0) {
        return None;
    }
    let idle = now - seen.iter().fold(sent, |a, b| a.max(*b));
    if idle < wait || manual_adopt_blocked(state, name, &v.name) {
        return None;
    }
    let asked: Vec<&Question> = questions.iter().filter(|q| q.project == name).collect();
    let pending =
        asked.iter().any(|q| q.status == "answered" && q.delivered_at == 0.0 && q.source == OWNED_ADOPT_SOURCE);
    if pending || asked.iter().any(|q| manual_refusal(q, &v.name)) {
        return None;
    }
    let n = open_work.and_then(|f| f(name)).filter(|n| *n > 0)?;
    if !idle_confirmed.is_some_and(|f| f(&v.name)) {
        return None;
    }
    // yalnız saf izleme sorusu kapatılır
    let marked = |t: &String| MANUAL_ASK_MARKS.iter().any(|m| t.contains(m));
    let close: Vec<&str> = asked
        .iter()
        .filter(|q| {
            q.status == "open"
                && q.source == OWNED_ADOPT_SOURCE
                && q.extra_texts.is_empty()
                && std::iter::once(&q.text).chain(&q.prev_texts).all(marked)
        })
        .map(|q| q.id.as_str())
        .collect();
    let idle = idle as i64;
    let reason = format!("kayıtlı '{reg}' kapalı, elle açılan oturum {idle} sn boşta, {n} açık iş");
    let payload = json!({"project": name, "session": v.name, "prev": reg, "idle_secs": idle, "open_work": n,
                         "question_ids": close});
    Some(Action::new("manual_adopt", &v.name, reason, object_or_empty(Some(&payload))))
}

/// `manual_adopt_step` geri alma satırı.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptRevert {
    pub project: String,
    pub session: String,
    pub question_id: String,
    pub untracked: bool,
}

/// `manual_adopt_step` dönüşü: (yeni durum, uygulanan eylemler, kuru eylemler, geri almalar).
pub type AdoptStep = (Doc, Vec<Action>, Vec<Action>, Vec<AdoptRevert>);

/// "Elle açılan oturum sessizce benimsenmez" kuralının tek istisnası: kayıtlı ad kapalı + tek elle açılan oturum + açık
/// iş + 6 saattir boşta ve sahip girdisi yok. Sahip sonradan "hayır" derse geri alınır (her kipte); `drain`de yeni
/// benimseme yok, `observe`ta yalnız `would:`. Bozuk belge Python'da istisnaydı: `Err`.
///
/// py: manual_adopt_step
pub fn manual_adopt_step(
    input: &AdoptInput<'_>,
    projects: &IndexMap<String, Project>,
    mode: &str,
    drain: bool,
) -> Result<AdoptStep, BadValue> {
    let AdoptInput { state, world, questions, now, .. } = *input;
    let mut st = state.clone();
    let mut reverts = Vec::new();
    let adopted = object_or_empty(state.get("manual_adopted"));
    let mut names: Vec<&String> = adopted.keys().collect();
    names.sort();
    for name in names {
        let rec = adopted[name].as_object();
        let session =
            rec.and_then(|r| r.get("session")).filter(|v| pyc::truthy(v)).map(pyc::str_of).unwrap_or_default();
        if session.is_empty() || !world.owns(name) {
            continue;
        }
        let at = rec.and_then(|r| r.get("at")).filter(|v| v.is_number()).and_then(Value::as_f64).unwrap_or(0.0);
        let Some(no) = questions.iter().find(|q| {
            &q.project == name && q.status == "answered" && q.answered_at > at && manual_refusal(q, &session)
        }) else {
            continue;
        };
        let owned = crate::tick::dict_of(st.get("owned"))?;
        let untracked = owned.get(name).and_then(Value::as_str) == Some(session.as_str());
        if untracked {
            st = owned_override(&st, name, None)?.0;
        } else {
            block_manual(&mut st, name, &session);
            let mut records = object_or_empty(st.get("manual_adopted"));
            records.shift_remove(name);
            st.insert("manual_adopted".into(), Value::Object(records));
        }
        reverts.push(AdoptRevert { project: name.clone(), session, question_id: no.id.clone(), untracked });
    }
    if drain {
        return Ok((st, Vec::new(), Vec::new(), reverts));
    }
    let own = world.own_projects(projects);
    let mut keys: Vec<&String> = own.keys().collect();
    keys.sort();
    let now_input = AdoptInput { state: &st, ..*input };
    let actions: Vec<Action> =
        keys.into_iter().filter_map(|name| manual_adopt_candidate(&now_input, name, &own[name])).collect();
    if actions.is_empty() {
        return Ok((st, Vec::new(), Vec::new(), reverts));
    }
    let mode = if mode == "act" { "act" } else { "observe" };
    let (done, dry, mut st) = crate::observe::observe_filter(&actions, mode, &st, now)?;
    for a in &done {
        let Some(name) = a.payload.get("project").and_then(Value::as_str) else { continue };
        let mut owned = object_or_empty(st.get("owned"));
        owned.insert(name.to_string(), Value::String(a.name.clone()));
        st.insert("owned".into(), Value::Object(owned));
        let mut records = object_or_empty(st.get("manual_adopted"));
        let prev = a.payload.get("prev").cloned().unwrap_or(Value::Null);
        records.insert(name.to_string(), json!({"session": a.name, "prev": prev, "at": now}));
        st.insert("manual_adopted".into(), Value::Object(records));
        let mut hold = object_or_empty(st.get("manual_hold"));
        hold.shift_remove(name);
        st.insert("manual_hold".into(), Value::Object(hold));
    }
    Ok((st, done, dry, reverts))
}

/// `update_owned` değişiklik satırı.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedChange {
    pub project: String,
    pub name: String,
    /// `adopt` | `none` | `ambiguous` | `seed` | `seed_none` | `seed_manual`
    pub how: String,
    pub sessions: Vec<String>,
}

/// `(oturum adı, proje, açılış zamanı) -> değnekçinin sürdüğüne kanıt var mı`.
pub type Evidence<'a> = &'a dyn Fn(&str, &str, f64) -> bool;

/// Kaydı olmayan bu kimliğin projelerine sahiplik kaydı yazar. `evidence(ad, proje, açılış)` yalnız `seeding`de sorulur.
///
/// py: update_owned
pub fn update_owned(
    owned: &IndexMap<String, String>,
    views: &[SessionView],
    world: &World,
    projects: &IndexMap<String, Project>,
    seeding: bool,
    evidence: Option<Evidence<'_>>,
) -> (IndexMap<String, String>, Vec<OwnedChange>) {
    let mut out = owned.clone();
    let mut changes = Vec::new();
    let mut live: IndexMap<String, Vec<&SessionView>> = IndexMap::new();
    for v in views.iter().filter(|v| v.running) {
        let key = world.owned_key(&v.name, v.blueprint.as_deref());
        if !key.is_empty() {
            live.entry(key).or_default().push(v);
        }
    }
    for p in world.own_projects(projects).keys() {
        if out.contains_key(p) || world.unavailable.contains(p) {
            continue;
        }
        let vs: &[&SessionView] = live.get(p).map_or(&[], Vec::as_slice);
        let (pick, how) = match evidence.filter(|_| seeding) {
            Some(evidence) => {
                let ev: Vec<&&SessionView> = vs.iter().filter(|v| evidence(&v.name, p, v.started_at)).collect();
                let pick = match ev.as_slice() {
                    [only] => only.name.clone(),
                    _ => String::new(),
                };
                let how = if !pick.is_empty() {
                    "seed"
                } else if vs.is_empty() {
                    "seed_none"
                } else {
                    "seed_manual"
                };
                (pick, how)
            }
            None => {
                let pick = match vs {
                    [only] => only.name.clone(),
                    _ => String::new(),
                };
                let how = if !pick.is_empty() {
                    "adopt"
                } else if vs.is_empty() {
                    "none"
                } else {
                    "ambiguous"
                };
                (pick, how)
            }
        };
        out.insert(p.clone(), pick.clone());
        changes.push(OwnedChange {
            project: p.clone(),
            name: pick,
            how: how.to_string(),
            sessions: vs.iter().map(|v| v.name.clone()).collect(),
        });
    }
    (out, changes)
}

/// `/api/status` satırlarından değnekçinin göreceği oturumlar. `fresh_hosts` = durumu taze uzak host'lar.
///
/// py: select_rows
pub fn select_rows(
    rows: &[Map<String, Value>],
    world: &World,
    fresh_hosts: &BTreeSet<String>,
) -> Vec<Map<String, Value>> {
    let mut out = Vec::new();
    for r in rows {
        if text_of(r, "cli") == "shell" {
            continue;
        }
        let host = identity::normalize_host(r.get("host").unwrap_or(&Value::Null));
        let name = text_of(r, "name");
        let (kind, key) = world.resolve(&name);
        let proj_host = if kind == "project" { world.host_of(&key) } else { "" };
        if host.is_empty() {
            let instance = r.get("instance").is_some_and(pyc::truthy);
            let bp = r.get("blueprint").filter(|_| instance).and_then(Value::as_str);
            let remote_bp = bp.is_some_and(|bp| !bp.is_empty() && bp != name && !world.host_of(bp).is_empty());
            if !proj_host.is_empty() || remote_bp {
                continue;
            }
            out.push(r.clone());
        } else if kind == "project" && proj_host == host && fresh_hosts.contains(&host) {
            out.push(r.clone());
        }
    }
    out
}

/// `name`in projesinin başka bir çalışan oturumu var mı (beyin sayılmaz).
///
/// py: _sibling_running
pub fn sibling_running(
    views: &[SessionView],
    name: &str,
    projects: &IndexMap<String, Project>,
    cfg: &Config,
    world: Option<&World>,
) -> bool {
    let other = |x: &&SessionView| x.running && x.name != name && x.name != cfg.brain_name;
    if let Some(world) = world {
        let key = world.project_key(name);
        return !key.is_empty()
            && views.iter().filter(other).any(|x| world.resolve(&x.name) == ("project", key.clone()));
    }
    let names = || projects.keys().map(String::as_str);
    let key = identity::project_key(name, names());
    !key.is_empty() && views.iter().filter(other).any(|x| identity::project_key(&x.name, names()) == key)
}

/// Cevabın/direktifin gideceği çalışan oturum: önce `source`, yoksa en kısa (eşitse sözlük sırasında ilk) ad.
///
/// py: pick_delivery_view
pub fn pick_delivery_view<'a>(views: &'a [SessionView], project: &str, source: &str) -> Option<&'a SessionView> {
    let mine = || views.iter().filter(|x| x.running && x.project() == project);
    mine()
        .find(|x| !source.is_empty() && x.name == source)
        .or_else(|| mine().min_by_key(|x| (pyc::len(&x.name), x.name.as_str())))
}

/// Direktif teslim döngüsü: her `(proje, make)` için teslim oturumunu seçer; meşgul / alt ajanlı / alınmış oturumu atlar.
/// `taken` yerinde güncellenir; dönüş: (eylemler, yeni state). Eylem yoksa state aynen döner.
///
/// py: plan_deliveries
pub fn plan_deliveries<P, F>(
    entries: impl IntoIterator<Item = (P, F)>,
    mine: &[SessionView],
    taken: &mut BTreeSet<String>,
    state: &Map<String, Value>,
    now: f64,
    limit: i64,
) -> Result<(Vec<Action>, Map<String, Value>), BadValue>
where
    P: AsRef<str>,
    F: Fn(&SessionView) -> Action,
{
    let mut out: Vec<Action> = Vec::new();
    let mut lda: Option<Map<String, Value>> = None;
    if limit <= 0 {
        return Ok((out, state.clone()));
    }
    for (project, make) in entries {
        let Some(v) = pick_delivery_view(mine, project.as_ref(), "") else { continue };
        if v.busy == Some(true) || taken.contains(&v.name) || bg_blocks_message(v) {
            continue;
        }
        out.push(make(v));
        taken.insert(v.name.clone());
        if lda.is_none() {
            lda = Some(object_of(state.get("last_directive_at"))?.cloned().unwrap_or_default());
        }
        if let Some(map) = lda.as_mut() {
            map.insert(v.name.clone(), Value::from(now));
        }
        if i64::try_from(out.len()).unwrap_or(i64::MAX) >= limit {
            break;
        }
    }
    let mut st = state.clone();
    if let Some(map) = lda {
        st.insert("last_directive_at".to_string(), Value::Object(map));
    }
    Ok((out, st))
}

/// Arka plan işi oturuma mesaj (yönerge, dürtü, cevap teslimi) göndermeyi engelliyor mu. İstisna (TBD#442 a): tur bitmiş ve
/// yalnız kabuk/Monitor 30 dk'dan uzun açık (`shell_only_stale`). Devir/kapatma/yeniden açma bunu kullanmaz.
///
/// py: bg_blocks_message
pub fn bg_blocks_message(v: &SessionView) -> bool {
    v.subagent_unknown || (v.subagent_active && !v.shell_only_stale)
}

/// Oturum makine geneli (`max_active_total`) slotu yer mi: yalnız mesaj alan/meşgul oturum.
///
/// py: holds_total_slot
pub fn holds_total_slot(v: &SessionView, now: f64, last_directive_at: f64) -> bool {
    if !v.running {
        return false;
    }
    if v.busy != Some(false) || v.subagent_active || v.subagent_unknown {
        return true;
    }
    let mut last = v.last_activity;
    for x in [v.started_at, last_directive_at] {
        if x > last {
            last = x;
        }
    }
    last != 0.0 && (now - last) < SLOT_RECENT_SECONDS
}
