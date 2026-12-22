//! "İş yok" kapatma ve yeniden açma planlayıcısı, C8a: `py/claudeops/steward_nowork.py`nin birebir karşılığı.
//!
//! Sıradaki işi olmayan ve hiçbir şeyi BEKLEMEYEN kendi (own) yerel claude oturumu devredilip kapatılır (`idle_close`,
//! marker `no_work`); proje `paused` olur (done/paused projenin açık kalmış oturumunda faz değişmez). `iş yok` ile
//! durdurulmuş proje sahip cevabı, review bulgusu/ders ya da TODO değişimiyle yeniden açılır (`no_work_reopen`).
//! SAF: TODO sayısı ve TODO özeti geri çağrıyla, bekleyen-şey kümeleri `NoWorkCtx` ile, saat `now` ile gelir.

use crate::cards::BadValue;
use crate::idle::{IdleInput, IdlePlan, TextOf};
use crate::idletext::{next_none_stated, next_work_hint, owner_wait, turn_failed, waiting_for_gate};
use crate::markers::marker_next_work;
use crate::prompts::{bad, object_of};
use crate::pyc;
use crate::recovery::{dict_of, doc, float_of};
use crate::tour::OpenWork;
use crate::types::{Action, Config, Project, SessionView, World};
use crate::world::holds_total_slot;
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

type Doc = Map<String, Value>;

/// Kapanışın proje durdurma gerekçesi.
///
/// py: steward_nowork.NO_WORK_REASON
pub const NO_WORK_REASON: &str = "iş yok";
/// Hiç kapatılmayan oturum/proje adları.
///
/// py: steward_nowork.EXEMPT_NAMES
pub const EXEMPT_NAMES: [&str; 2] = ["line", "copsdev"];
/// Son yanıtta geçerse oturum bir şey bekliyor sayılır (alt dizge araması).
///
/// py: steward_nowork.SESSION_ASK_MARKERS
pub const SESSION_ASK_MARKERS: [&str; 4] = ["STEWARD-ASK", "STEWARD-BLOCKED", "STEWARD-ROUTINE", "STEWARD-JOB"];
/// Koşan review: kapatmayı engeller, yeniden açmaz.
///
/// py: steward_nowork.RUNNING_REVIEW
pub const RUNNING_REVIEW: &str = "review:kosuyor";
/// `verified` bulgu bu kadar ilerlemezse bayat (kapanışı engellemez).
///
/// py: steward_nowork.VERIFIED_STALE_SECS
pub const VERIFIED_STALE_SECS: i64 = 2 * 3600;

/// Bekleyen-şey kümeleri (`web_steward._close_ctx`): `open_q` {proje} (her açık soru), `open_q_since` {proje: en yeni
/// açık sorunun zamanı}, `answer_pending` {proje: soru kimliği}, `review` {proje: neden}, `jobs` {proje},
/// `review_stuck` {proje: [neden]}. Verilmeyen alan Python'daki eksik anahtar (`ctx.get(..) or {}`) gibi boştur;
/// `errors` planlayıcıda okunmaz (çağıran hata varsa planlayıcıyı hiç çağırmaz).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NoWorkCtx {
    pub open_q: BTreeSet<String>,
    pub open_q_since: IndexMap<String, f64>,
    pub answer_pending: IndexMap<String, String>,
    pub review: IndexMap<String, String>,
    pub jobs: BTreeSet<String>,
    pub review_stuck: Doc,
}

/// Kural denetimleri: `true` = kapatmaya engel YOK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoWorkChecks {
    /// İş yok (gerçek STEWARD-NEXT, sahipsiz açık TODO, notta `sıradaki:` yok ya da oturum "yok" diyor).
    pub no_work: bool,
    /// Kesin boşta ve en az `no_work_close_minutes` dk.
    pub idle: bool,
    pub no_subagent: bool,
    /// Açık/cevapsız soru, iletilmemiş cevap, ASK işareti, kapı/sahip beklemesi, başarısız tur yok.
    pub no_question: bool,
    /// İletilecek review bulgusu/ders, koşan review, açık varaka işi yok.
    pub no_review_item: bool,
}

impl NoWorkChecks {
    /// Python'daki `checks` sözlüğü.
    pub fn to_value(&self) -> Value {
        json!({
            "no_work": self.no_work, "idle": self.idle, "no_subagent": self.no_subagent,
            "no_question": self.no_question, "no_review_item": self.no_review_item
        })
    }
}

/// `check_session` sonucu.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionCheck {
    pub close: bool,
    /// İlk tutmayan denetimin adı ("" = kapatılır); review nedeni varsa `no_review_item:<neden>`.
    pub why: String,
    pub checks: NoWorkChecks,
    /// Python `round(x, 1)`.
    pub idle_min: f64,
    /// Son yanıttaki gerçek STEWARD-NEXT işi.
    pub next: String,
    pub open_todo: i64,
    pub inactive: bool,
}

impl SessionCheck {
    /// Python'daki sonuç sözlüğü.
    pub fn to_doc(&self) -> Doc {
        doc(json!({
            "close": self.close, "why": self.why, "checks": self.checks.to_value(), "idle_min": self.idle_min,
            "next": self.next, "open_todo": self.open_todo, "inactive": self.inactive
        }))
    }
}

/// "Sahipte" metni kayıtlı soru olmadan kapanışı engeller; ancak tek seferlik dürtme (`state.owner_claim_nudge[proje]`)
/// BU oturuma gittiyse ve oturum ondan sonra yine boşta ise engel değil. Bozuk tipli kayıt Python'daki gibi yalnız
/// okunduğu dalda `BadValue`.
fn owner_claim_blocks(
    v: &SessionView,
    txt: &str,
    only_task: bool,
    nudge: Option<&Value>,
    since: f64,
) -> Result<bool, BadValue> {
    if only_task || !owner_wait(txt) {
        return Ok(false);
    }
    let Some(rec) = object_of(nudge)? else { return Ok(true) };
    let same_session = rec.get("session").and_then(Value::as_str) == Some(v.name.as_str());
    let silenced = same_session && since > float_of(rec.get("at"))?;
    Ok(!silenced)
}

#[allow(clippy::too_many_arguments)] // Python imzası birebir
/// Bir oturum için kural denetimleri. `inactive` (done/paused projenin açık kalmış oturumu): iş ve review denetimi
/// yapılmaz, yalnız boşta + alt ajan yok + soru yok. `open_work`in `None` dönüşü (bilinmiyor: okunamayan TODO, Python
/// istisnası dahil) "iş yok" DEĞİLDİR, kapanışı engeller (P5-03; işlevin hiç verilmemesi 0 madde). KAYITLI açık soru `no_work_open_q_hours`ten eskiyse (ve iletilmemiş cevap yoksa) kapanışı
/// engellemez. Bozuk tipli `owner_claim_nudge` `BadValue` (Python `AttributeError`/`TypeError`/`ValueError`).
///
/// py: steward_nowork.check_session
pub fn check_session(
    v: &SessionView,
    proj: Option<&Project>,
    state: &Doc,
    cfg: &Config,
    now: f64,
    open_work: Option<OpenWork<'_>>,
    ctx: &NoWorkCtx,
    inactive: bool,
) -> Result<SessionCheck, BadValue> {
    let txt = v.last_assistant.as_str();
    let proj_name = v.project();
    let only_task = proj.is_some_and(|p| p.only_task);
    let sn = marker_next_work(txt);
    let counted = open_work.map_or(Some(0), |f| f(proj_name));
    let n_open = counted.unwrap_or(0);
    let note_hint = proj.map(|p| next_work_hint(p, None, true)).unwrap_or_default();
    let none_stated = next_none_stated(txt);
    // TBD#185: TODO'da sahipsiz açık madde varsa oturum 'yok' dese de kapatma; yalnız görevde iş hep yok
    let no_work =
        only_task || (sn.is_empty() && counted.is_some() && n_open <= 0 && (note_hint.is_empty() || none_stated));
    let since = v.last_activity;
    let idle_min = if since > 0.0 { (now - since) / 60.0 } else { 0.0 };
    let min_idle = if cfg.no_work_close_minutes == 0 { 30.0 } else { cfg.no_work_close_minutes as f64 };
    let review_why = if only_task { "" } else { ctx.review.get(proj_name).map_or("", String::as_str) };
    let mut session_asked = SESSION_ASK_MARKERS.iter().any(|m| txt.contains(*m));
    let nudge = object_of(state.get("owner_claim_nudge"))?.and_then(|n| n.get(proj_name));
    let claim_blocks = owner_claim_blocks(v, txt, only_task, nudge, since)?;
    let pending = ctx.answer_pending.contains_key(proj_name);
    let in_open_q = ctx.open_q.contains(proj_name);
    let q_since = ctx.open_q_since.get(proj_name).copied().unwrap_or(0.0);
    let hours = cfg.no_work_open_q_hours;
    let aged_q = hours > 0.0 && in_open_q && q_since > 0.0 && (now - q_since) >= hours * 3600.0 && !pending;
    if aged_q {
        session_asked = false;
    }
    let checks = NoWorkChecks {
        no_work,
        idle: v.busy == Some(false) && since > 0.0 && idle_min >= min_idle,
        no_subagent: !(v.subagent_active || v.subagent_unknown),
        no_question: !v.question_open
            && v.waiting_for.is_empty()
            && (!in_open_q || aged_q)
            && !pending
            && !session_asked
            && (aged_q || !waiting_for_gate(txt))
            && (aged_q || !claim_blocks)
            && !turn_failed(txt),
        no_review_item: review_why.is_empty() && !ctx.jobs.contains(proj_name),
    };
    let order = [
        ("no_work", checks.no_work),
        ("idle", checks.idle),
        ("no_subagent", checks.no_subagent),
        ("no_question", checks.no_question),
        ("no_review_item", checks.no_review_item),
    ];
    // done/paused projenin açık kalmış oturumu: iş/bulgu denetimi yok (proje zaten kapalı)
    let failed =
        order.iter().filter(|(k, _)| !inactive || !matches!(*k, "no_work" | "no_review_item")).find(|(_, ok)| !ok);
    let mut why = failed.map_or_else(String::new, |(k, _)| (*k).to_string());
    if why == "no_work" && counted.is_none() {
        why = "no_work:todo_unknown".to_string();
    }
    if why == "no_review_item" && !review_why.is_empty() {
        why = format!("no_review_item:{review_why}");
    }
    Ok(SessionCheck {
        close: why.is_empty(),
        why,
        checks,
        idle_min: pyc::round_to(idle_min, 1),
        next: sn,
        open_todo: n_open,
        inactive,
    })
}

/// Kapatılacak oturumlar için `idle_close` (marker `no_work`) + güncellenmiş state. `no_work_close` dry/act değilse ya
/// da drain'de hiçbir şey (state aynen). Aday oturumların denetim sonucu `state["no_work_report"][ad]`a yazılır (boş
/// rapor, anahtar önceden yoksa yazılmaz); `ctx.review_stuck` doluysa `state["review_stuck"]`a (boşsa var olan anahtar
/// `{}` olur). Aynı boşta dönemi için bir kez (`state["no_work_close"][ad] = {at, mode}`). `act` kipinde (observe
/// değilse) devir kuyruğu `ho_pending`/`ho_close`/`ho_pause` keepwarm zinciriyle aynı; done/paused projede `ho_pause`
/// yazılmaz. Bozuk tipli state alanında `BadValue`.
///
/// py: steward_nowork.plan_no_work_close
pub fn plan_no_work_close(
    input: IdleInput<'_>,
    open_work: Option<OpenWork<'_>>,
    ctx: &NoWorkCtx,
) -> Result<IdlePlan, BadValue> {
    let IdleInput { views, state, cfg, now, planned, world, .. } = input;
    let mode = cfg.no_work_close.as_str();
    if !matches!(mode, "dry" | "act") || cfg.drain {
        return Ok((Vec::new(), state.clone()));
    }
    let own = world.map(|w| w.own_projects(input.projects));
    let projects = own.as_ref().unwrap_or(input.projects);
    let touched: BTreeSet<&str> = planned.iter().map(|a| a.name.as_str()).collect();
    let mut rec_all = dict_of(state.get("no_work_close"))?;
    let mut report = Doc::new();
    let mut ho_pending = dict_of(state.get("ho_pending"))?;
    let mut ho_close = dict_of(state.get("ho_close"))?;
    let mut ho_pause = dict_of(state.get("ho_pause"))?;
    let queue = mode == "act" && cfg.mode != "observe";
    let mut out: Vec<Action> = Vec::new();
    for v in views {
        if v.cli != "claude" || !v.running || !v.tmux || !matches!(v.host.as_str(), "local" | "") {
            continue;
        }
        if v.name == cfg.brain_name
            || touched.contains(v.name.as_str())
            || ho_pending.contains_key(&v.name)
            || EXEMPT_NAMES.contains(&v.project())
            || EXEMPT_NAMES.contains(&v.name.as_str())
        {
            continue;
        }
        let Some(proj) = projects.get(v.project()) else { continue };
        let inactive = matches!(proj.phase.as_str(), "done" | "paused");
        if world.is_some_and(|w| w.session_class(&v.name, v.blueprint.as_deref()) != "own") {
            continue;
        }
        let res = check_session(v, Some(proj), state, cfg, now, open_work, ctx, inactive)?;
        let mut entry = res.to_doc();
        entry.insert("project".into(), json!(v.project()));
        entry.insert("at".into(), json!(now));
        entry.insert("mode".into(), json!(mode));
        report.insert(v.name.clone(), Value::Object(entry));
        if !res.close {
            continue;
        }
        let decided = match object_of(rec_all.get(&v.name))? {
            Some(rec) if rec.get("mode").and_then(Value::as_str) == Some(mode) => {
                float_of(rec.get("at"))? >= v.last_activity
            }
            _ => false,
        };
        if decided {
            continue; // bu boşta dönem için zaten karar verildi (dry'da son etkinlik değişmez)
        }
        let head =
            if inactive { format!("proje {}, oturum açık kalmış: ", proj.phase) } else { "iş yok: ".to_string() };
        let why = format!("{head}{} dk boşta, bekleyen bir şey yok", res.idle_min as i64);
        let payload = doc(json!({
            "project": v.project(), "idle_secs": (res.idle_min * 60.0) as i64,
            "threshold": cfg.no_work_close_minutes.saturating_mul(60), "n": 0, "mode": "handover", "pause": false,
            "marker": "no_work", "next": "", "pause_reason": NO_WORK_REASON, "inactive": inactive,
            "checks": res.checks.to_value()
        }));
        out.push(Action::new("idle_close", &v.name, why, payload));
        rec_all.insert(v.name.clone(), json!({"at": now, "mode": mode}));
        if queue && v.tmux {
            ho_pending.insert(v.name.clone(), json!(now));
            ho_close.insert(v.name.clone(), json!(v.project()));
            if !inactive {
                ho_pause.insert(v.name.clone(), json!(NO_WORK_REASON)); // paused/done proje: faz değişmez
            }
        }
    }
    let mut st = state.clone();
    if !report.is_empty() || st.contains_key("no_work_report") {
        st.insert("no_work_report".into(), Value::Object(report));
    }
    if !ctx.review_stuck.is_empty() {
        st.insert("review_stuck".into(), Value::Object(ctx.review_stuck.clone()));
    } else if st.contains_key("review_stuck") {
        st.insert("review_stuck".into(), json!({}));
    }
    if !out.is_empty() {
        st.insert("no_work_close".into(), Value::Object(rec_all));
        if queue {
            st.insert("ho_pending".into(), Value::Object(ho_pending));
            st.insert("ho_close".into(), Value::Object(ho_close));
            st.insert("ho_pause".into(), Value::Object(ho_pause));
        }
    }
    Ok((out, st))
}

/// `verified` bulgu `verdict_at`ten beri en az 2 sa ilerlemediyse bayat. Zaman damgası yoksa ya da sayıya
/// çevrilemiyorsa bayat SAYILMAZ (Python `TypeError`/`ValueError`ı yutar).
///
/// py: steward_nowork.verified_is_stale
pub fn verified_is_stale(rec: &Doc, now: f64) -> bool {
    float_of(rec.get("verdict_at")).is_ok_and(|va| va > 0.0 && (now - va) >= VERIFIED_STALE_SECS as f64)
}

/// Bulgu neden `verified`da kaldı (review_auto_approve teşhisi).
///
/// py: steward_nowork.verified_stuck_reason
pub fn verified_stuck_reason(level: i64, rec: &Doc, sensitive: bool) -> String {
    let sev = rec.get("severity").filter(|s| pyc::truthy(s)).map_or_else(|| "?".to_string(), pyc::str_of);
    if level <= 0 {
        return format!("{sev}: review_auto_approve=0 (otomatik onay kapalı)");
    }
    if sensitive {
        return format!("{sev}: başlık/gövdede parola/gizli değer, sahibe kalır");
    }
    let allowed: &[&str] = match level {
        1 => &["P3"],
        2 => &["P2", "P3"],
        3 => &["P1", "P2", "P3"],
        _ => &[],
    };
    if !allowed.contains(&sev.as_str()) {
        let list = if allowed.is_empty() { "-".to_string() } else { allowed.join("/") };
        return format!("{sev}: review_auto_approve={level} bu önemi kapsamaz ({list}), sahibe kalır");
    }
    format!("{sev}: otomatik onay kapsamında ama onaylanmadı (auto_approve çalışmıyor/başarısız olabilir)")
}

/// [`plan_no_work_reopen`]un başlatma sınırları için tick girdileri.
pub struct ReopenLimits<'a> {
    pub cfg: &'a Config,
    pub views: &'a [SessionView],
    pub now: f64,
    /// bu tick'te şimdiye kadar planlanan eylemler
    pub actions: &'a [Action],
    pub world: Option<&'a World>,
}

/// Bu tick'te kalan başlatma hakkı: `plan_tick`in başlatma sınırları (drain, `max_starts_per_tick`, `world.starts_left`,
/// `max_active`, `max_active_total`) eksi planlanan `start`lar.
///
/// py: steward_nowork._start_room
fn start_room(projects: &IndexMap<String, Project>, state: &Doc, l: &ReopenLimits<'_>) -> Result<i64, BadValue> {
    let (cfg, world) = (l.cfg, l.world);
    let starts = l.actions.iter().filter(|a| a.kind == "start").count() as i64;
    let mut left = if cfg.drain { 0 } else { cfg.max_starts_per_tick };
    if let Some(n) = world.and_then(|w| w.starts_left) {
        left = left.min(n);
    }
    let owned = world.map(|w| w.own_projects(projects));
    let own = owned.as_ref().unwrap_or(projects);
    let class =
        |v: &SessionView, want: &str| world.is_some_and(|w| w.session_class(&v.name, v.blueprint.as_deref()) == want);
    let mine: Vec<&SessionView> = l
        .views
        .iter()
        .filter(|v| v.running && own.contains_key(v.project()) && (world.is_none() || class(v, "own")))
        .collect();
    let mut active: BTreeSet<String> = mine.iter().map(|v| v.project().to_string()).collect();
    if let Some(w) = world {
        active.extend(
            l.views
                .iter()
                .filter(|v| v.running && class(v, "manual"))
                .map(|v| w.owned_key(&v.name, v.blueprint.as_deref()))
                .filter(|k| !k.is_empty()),
        );
    }
    left = left.min(cfg.max_active - active.len() as i64);
    if let Some(w) = world.filter(|_| cfg.max_active_total > 0) {
        let last = dict_of(state.get("last_directive_at"))?;
        let pend = dict_of(state.get("ho_pending"))?;
        let mut busy: BTreeSet<&str> = BTreeSet::new();
        for v in &mine {
            if pend.contains_key(&v.name) || holds_total_slot(v, l.now, float_of(last.get(&v.name))?) {
                busy.insert(v.project());
            }
        }
        let mut others: BTreeSet<String> = BTreeSet::new();
        for v in l.views.iter().filter(|v| holds_total_slot(v, l.now, 0.0)) {
            let key = match v.blueprint.as_deref() {
                Some(bp) if !bp.is_empty() && w.owners.contains_key(bp) => bp.to_string(),
                _ => match w.resolve(&v.name) {
                    ("project", key) => key,
                    _ => continue,
                },
            };
            let owner = w.owner_of(&key);
            if !owner.is_empty() && owner != w.sid {
                others.insert(key);
            }
        }
        left = left.min(cfg.max_active_total - busy.len() as i64 - others.len() as i64);
    }
    Ok((left - starts).max(0))
}

/// `iş yok` ile durdurulmuş projeleri (`state["no_work_paused"][proje] = {at, sha}`) yeniden açma kararı, ad sırasıyla:
/// (1) iletilmemiş sahip cevabı, (2) yalnız görevde başka tetik yok, (3) iletilecek review bulgusu/ders (koşan review
/// DEĞİL), (4) TODO sha değişimi (`todo_sha`in `None`/boş dönüşü = bilinmiyor). Yalnız hâlâ `paused` olan proje.
/// Python'daki `now` parametresi kullanılmadığı için yok. Bozuk tipli `no_work_paused` ya da sha okunurken sözlük
/// olmayan kayıt `BadValue`. `limits` verilirse her yeniden açma bir BAŞLATMADIR ve `plan_tick`in sınırlarına uyar
/// ([`start_room`]; kota/erişilemeyen host/`cops close` süzülür): sığmayan proje sonraki tick'te yeniden değerlendirilir.
///
/// py: steward_nowork.plan_no_work_reopen
pub fn plan_no_work_reopen(
    projects: &IndexMap<String, Project>,
    state: &Doc,
    ctx: &NoWorkCtx,
    todo_sha: Option<TextOf<'_>>,
    limits: Option<&ReopenLimits<'_>>,
) -> Result<Vec<Action>, BadValue> {
    let paused = dict_of(state.get("no_work_paused"))?;
    let room = limits.map(|l| start_room(projects, state, l)).transpose()?;
    let world = limits.and_then(|l| l.world);
    let sorted: BTreeMap<&String, &Value> = paused.iter().collect();
    let mut out = Vec::new();
    for (name, rec) in sorted {
        let Some(p) = projects.get(name.as_str()) else { continue };
        if p.phase != "paused" {
            continue;
        }
        if room.is_some_and(|r| out.len() as i64 >= r) {
            break;
        }
        if world.is_some_and(|w| w.start_held(name) || w.closed.contains(name.as_str())) {
            continue;
        }
        let (mut trig, mut qid) = (String::new(), String::new());
        let review = ctx.review.get(name.as_str()).filter(|r| !r.is_empty() && r.as_str() != RUNNING_REVIEW);
        if let Some(q) = ctx.answer_pending.get(name.as_str()) {
            (trig, qid) = ("answer".to_string(), q.clone());
        } else if p.only_task {
            // yalnız görev: yalnız sahip cevabı yeniden açar
        } else if let Some(r) = review {
            // koşan review yalnız kapatmayı engeller; yeniden açma tetiği iletilecek bulgu/ders/ilerletme
            trig = format!("review:{r}");
        } else if let Some(sha_of) = todo_sha {
            let cur = sha_of(name.as_str()).unwrap_or_default();
            if !cur.is_empty() {
                // Python: `rec.get` AttributeError
                let Value::Object(rec) = rec else { return Err(bad(rec)) };
                // "" = kapanırken TODO.md yoktu/okunamadı: sonradan gelen içerik de değişimdir (P5-13)
                let old = rec.get("sha").filter(|s| !s.is_null());
                if old.is_some_and(|s| s.as_str() != Some(cur.as_str())) {
                    trig = "todo_changed".to_string();
                }
            }
        }
        if !trig.is_empty() {
            let why = format!("iş yok durdurması kalktı: {trig}");
            let payload = doc(json!({"project": name, "trigger": trig, "question_id": qid}));
            out.push(Action::new("no_work_reopen", name, why, payload));
        }
    }
    Ok(out)
}
