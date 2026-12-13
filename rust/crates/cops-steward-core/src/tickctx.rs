//! Tick görünüm toplamanın saf kenarı (C8a T10): `py/claudeops/commands/web_steward.py`nin `_ready_check_of` (yerel yol içerme +
//! uzak okuma bütçesi), `_fresh_note_project`, `_has_question_of`, `_close_ctx` (küme kurulumu), `usage_tick` (+ `usage_poll.py`
//! durum makinesi) ve `_tick_round_inner` (kimlik sırası, `max_starts_total` tur bütçesi, hata yutma) KARAR kısımları.
//!
//! TASARIM: dosya/ağ/saat/süreç ucu özellik (`ReadyIo`, `CloseIo`, `RoundIo`) ya da geri çağrı ile verilir; çağrı SIRASI ve
//! tembelliği (Python'un kısa devresi) Python ile aynıdır. Python `except Exception` dalları `Err(repr)` olarak gelir (`repr(e)`
//! ÇAĞIRANDA kurulur) ve Python'daki yerde yutulur. `UsagePoll` = `usage_poll._STATE` (kilit ve iş parçacığı çağıranda: `begin`
//! kilit altında, toplayıcı arka planda, `finish` kilit altında).

use crate::types::{Project, Question, SessionView};
use crate::{advance, identity, idletext, jobs, lessons, nowork, pyc, questions, tbd};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::borrow::Cow;
use std::collections::BTreeSet;

type Doc = Map<String, Value>;

/// py: web_steward.REMOTE_READ_BUDGET_SECONDS
const REMOTE_READ_BUDGET_SECONDS: f64 = crate::hosthealth::REMOTE_READ_BUDGET_SECONDS;
/// py: web_steward.READY_REMOTE_TIMEOUT_SECONDS
const READY_REMOTE_TIMEOUT_SECONDS: f64 = crate::hosthealth::READY_REMOTE_TIMEOUT_SECONDS;
/// Kalan bütçe bunun altına inince (`<= 0.2`) uzak okuma kesilir.
pub const READY_MIN_BUDGET: f64 = 0.2;

// ── _ready_check_of ──────────────────────────────────────────────────────────────────────────────────────────────────

/// `_ready_check_of`un G/Ç'si. Hata = Python istisnası (`repr`).
pub trait ReadyIo {
    /// `_cwd_resolver()(project)` (yalnız oturumun `cwd`si boşsa çağrılır).
    fn resolve_cwd(&mut self, project: &str) -> Result<String, String>;
    /// `os.path.realpath(p)` (gömülü NUL = `ValueError`).
    fn realpath(&mut self, p: &str) -> Result<String, String>;
    /// `os.path.isfile(p)` (hata yutulur = `false`).
    fn is_file(&mut self, p: &str) -> bool;
    /// `_remote_files_gate(host, sid)`.
    fn files_gate(&mut self, host: &str) -> Result<bool, String>;
    /// `_remote_ref(host, name, sid)` -> `(real, cwd)`.
    fn remote_ref(&mut self, host: &str, name: &str) -> Result<(String, String), String>;
    /// `_remote_file_head(host, target, path, 0, budget)[2]` (doğruluk değeri).
    fn file_head(&mut self, host: &str, target: &str, path: &str, budget: f64) -> Result<bool, String>;
    /// `time.monotonic()`.
    fn monotonic(&mut self) -> f64;
}

/// `_ready_check_of(projects, sid)` nesnesi: bir tick boyunca TOPLAM uzak okuma bütçesi (`left`) çağrılar arasında taşınır.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadyCheck {
    pub left: f64,
}

impl Default for ReadyCheck {
    fn default() -> Self {
        ReadyCheck { left: REMOTE_READ_BUDGET_SECONDS }
    }
}

impl ReadyCheck {
    pub fn new() -> Self {
        Self::default()
    }

    /// `check(view, paths)`: VAR olan tamamlanma işaretleri (göreli yollar). `project` = `projects.get(view.project)`.
    /// İkinci değer: yutulan istisna (`diag_log("ready_check_failed", project, error)`), sonuç o zaman boş.
    ///
    /// py: web_steward._ready_check_of
    pub fn check(
        &mut self,
        view: &SessionView,
        project: Option<&Project>,
        paths: &[String],
        io: &mut dyn ReadyIo,
    ) -> (Vec<String>, Option<String>) {
        match self.check_inner(view, project, paths, io) {
            Ok(v) => (v, None),
            Err(e) => (Vec::new(), Some(e)),
        }
    }

    fn check_inner(
        &mut self,
        view: &SessionView,
        project: Option<&Project>,
        paths: &[String],
        io: &mut dyn ReadyIo,
    ) -> Result<Vec<String>, String> {
        let mut host = identity::normalize_host(&Value::String(view.host.clone()));
        if host.is_empty() {
            host = project.map(|p| p.host.clone()).unwrap_or_default();
        }
        if !host.is_empty() {
            return self.remote(&host, &view.name, paths, io);
        }
        let cwd = if view.cwd.is_empty() { io.resolve_cwd(view.project())? } else { view.cwd.clone() };
        if !cwd.starts_with('/') {
            return Ok(Vec::new());
        }
        let root = io.realpath(&cwd)?;
        let prefix = format!("{root}/");
        let mut out = Vec::new();
        for rel in paths {
            let real = io.realpath(&pyc::path_join(&root, rel))?;
            if real.starts_with(&prefix) && io.is_file(&real) {
                out.push(rel.clone());
            }
        }
        Ok(out)
    }

    fn remote(
        &mut self,
        host: &str,
        name: &str,
        paths: &[String],
        io: &mut dyn ReadyIo,
    ) -> Result<Vec<String>, String> {
        if !io.files_gate(host)? {
            return Ok(Vec::new());
        }
        let (real, cwd) = io.remote_ref(host, name)?;
        if cwd.is_empty() {
            return Ok(Vec::new());
        }
        let target = if real.is_empty() { name } else { real.as_str() };
        let base = cwd.trim_end_matches('/');
        let mut out = Vec::new();
        for rel in paths {
            let budget = READY_REMOTE_TIMEOUT_SECONDS.min(self.left);
            if budget <= READY_MIN_BUDGET {
                break;
            }
            let t0 = io.monotonic();
            let ok = io.file_head(host, target, &format!("{base}/{rel}"), budget)?;
            self.left -= io.monotonic() - t0;
            if ok {
                out.push(rel.clone());
            }
        }
        Ok(out)
    }
}

// ── _fresh_note_project ──────────────────────────────────────────────────────────────────────────────────────────────

/// `sıradaki:` işi TODO.md'de kapanmışsa uyarılı KOPYA. Uzak proje ya da notta `sıradaki:` yoksa belge OKUNMAZ (geri çağrılar
/// çağrılmaz). `todo`/`done` = `_doc_text_of(projects, ad, "TODO.md"/"DONE.md")` (önce TODO); istisna (`Err(repr)`) = aynı proje
/// + `diag_log("stale_note_check_failed", project, error)` için ikinci değer.
///
/// py: web_steward._fresh_note_project
pub fn fresh_note_project<'a>(
    p: &'a Project,
    lang: &str,
    todo: impl FnOnce() -> Result<String, String>,
    done: impl FnOnce() -> Result<String, String>,
) -> (Cow<'a, Project>, Option<String>) {
    if !p.host.is_empty() || !idletext::has_next_note(&p.notes) {
        return (Cow::Borrowed(p), None);
    }
    let texts = todo().and_then(|t| done().map(|d| (t, d)));
    match texts {
        Ok((t, d)) => (idletext::without_stale_note(p, &t, lang, &d), None),
        Err(e) => (Cow::Borrowed(p), Some(e)),
    }
}

// ── _has_question_of ─────────────────────────────────────────────────────────────────────────────────────────────────

/// Projenin kayıtlı açık sorusu ya da iletilebilir cevabı var mı. `Err` (soru deposu okunamadı) = HER proje için doğru (dürtme
/// gitmez). Python depoyu iki kez okur (`load_questions`, `undelivered_answers`); burada çağıran bir kez okuyup verir.
///
/// py: web_steward._has_question_of
pub fn has_question_of(qs: Result<&[Question], ()>) -> QuestionGate {
    let Ok(qs) = qs else { return QuestionGate::All };
    let mut have: BTreeSet<String> =
        tbd::engine_view(qs).into_iter().filter(|q| q.status == "open").map(|q| q.project.clone()).collect();
    have.extend(
        questions::undelivered_answers(qs)
            .into_iter()
            .filter(|q| q.undeliverable.is_empty())
            .map(|q| q.project.clone()),
    );
    QuestionGate::Set(have)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionGate {
    All,
    Set(BTreeSet<String>),
}

impl QuestionGate {
    pub fn has(&self, project: &str) -> bool {
        match self {
            QuestionGate::All => true,
            QuestionGate::Set(s) => s.contains(project),
        }
    }
}

// ── _close_ctx ───────────────────────────────────────────────────────────────────────────────────────────────────────

/// `_close_ctx`in G/Ç'si (çağrılma sırası Python ile aynı; bir blokta hata olunca o bloğun kalanı çağrılmaz).
pub trait CloseIo {
    /// `tbd_q.engine_view(sw.load_questions(paths))` için ham soru listesi.
    fn questions(&mut self) -> Result<Vec<Question>, String>;
    /// `sw.undelivered_answers(paths=paths)` için (Python depoyu yeniden okur) ham soru listesi.
    fn answers(&mut self) -> Result<Vec<Question>, String>;
    /// `sj.load_jobs(paths)`.
    fn jobs(&mut self) -> Result<Vec<Doc>, String>;
    /// `sorted(sw.reviewer_ids())`.
    fn reviewer_ids(&mut self) -> Result<Vec<String>, String>;
    /// `rv.load_findings(sw.paths_for(rsid)).values()` (dosya sırası).
    fn findings(&mut self, rsid: &str) -> Result<Vec<Value>, String>;
    /// `_advance_candidates(cfg)`.
    fn advance_candidates(&mut self) -> Result<Vec<Doc>, String>;
    /// `web_review.running_keys()`.
    fn running_keys(&mut self) -> Result<Vec<String>, String>;
    /// `_lessons(cfg)` ve `[sw.load_state(sw.paths_for(i)) for i in steward_ids()]` (yalnız ders hedefi varsa).
    fn lessons(&mut self) -> Result<(Vec<lessons::Lesson>, Vec<Doc>), String>;
}

/// `_close_ctx` sonucu. `review_stuck` yalnız doluysa sözlükte yer alır (`to_doc`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CloseCtx {
    pub open_q: BTreeSet<String>,
    pub open_q_since: IndexMap<String, f64>,
    pub answer_pending: IndexMap<String, String>,
    pub review: IndexMap<String, String>,
    pub review_stuck: IndexMap<String, Vec<String>>,
    pub jobs: BTreeSet<String>,
    pub errors: Vec<String>,
}

impl CloseCtx {
    /// Python sözlüğü (kümeler sıralı liste).
    pub fn to_doc(&self) -> Value {
        let mut m = json!({
            "open_q": self.open_q.iter().collect::<Vec<_>>(),
            "open_q_since": self.open_q_since,
            "answer_pending": self.answer_pending,
            "review": self.review,
            "jobs": self.jobs.iter().collect::<Vec<_>>(),
            "errors": self.errors,
        });
        if !self.review_stuck.is_empty() {
            m["review_stuck"] = json!(self.review_stuck);
        }
        m
    }
}

fn err_text(kind: &str, repr: &str) -> String {
    format!("{kind}:{}", pyc::head(repr, 80))
}

fn str_or_empty(v: Option<&Value>) -> String {
    v.filter(|x| pyc::truthy(x)).map(pyc::str_of).unwrap_or_default()
}

/// `iş yok` kapatma/yeniden açma kararının bekleyen-şey kümeleri. `review_auto_approve` = `int(cfg.review_auto_approve or 0)`,
/// `lessons_project` = `cfg.lessons_project`, `now` = `time.time()` (Python her bulgu ve ders satırı için yeniden okur; burada tek an).
/// İç bozuk değer (`pending_stage`, `lesson_rows` `BadValue`) hata metni Python `repr`i DEĞİL, Rust iletisidir (yalnız önek eşit).
///
/// py: web_steward._close_ctx
pub fn close_ctx(review_auto_approve: i64, lessons_project: &str, now: f64, io: &mut dyn CloseIo) -> CloseCtx {
    let mut ctx = CloseCtx::default();
    if let Err(e) = close_questions(&mut ctx, io) {
        ctx.errors.push(err_text("questions", &e));
    }
    if let Err(e) = close_jobs(&mut ctx, io) {
        ctx.errors.push(err_text("jobs", &e));
    }
    if let Err(e) = close_review(&mut ctx, review_auto_approve, lessons_project, now, io) {
        ctx.errors.push(err_text("review", &e));
    }
    ctx
}

fn close_questions(ctx: &mut CloseCtx, io: &mut dyn CloseIo) -> Result<(), String> {
    let qs = io.questions()?;
    for q in tbd::engine_view(&qs) {
        if q.status == "open" {
            ctx.open_q.insert(q.project.clone());
            let cur = ctx.open_q_since.get(&q.project).copied().unwrap_or(0.0);
            // `max(a, b)`: eşitlikte ilki
            let v = if q.created_at > cur { q.created_at } else { cur };
            ctx.open_q_since.insert(q.project.clone(), v);
        }
    }
    let ans = io.answers()?;
    for q in questions::undelivered_answers(&ans) {
        if q.undeliverable.is_empty() {
            ctx.answer_pending.entry(q.project.clone()).or_insert_with(|| q.id.clone());
        }
    }
    Ok(())
}

fn close_jobs(ctx: &mut CloseCtx, io: &mut dyn CloseIo) -> Result<(), String> {
    for j in io.jobs()? {
        if jobs::is_open(&j) || !jobs::pending_stage(&j).map_err(|e| e.0)?.is_empty() {
            ctx.jobs.insert(str_or_empty(j.get("project")));
        }
    }
    Ok(())
}

fn close_review(
    ctx: &mut CloseCtx,
    level: i64,
    lessons_project: &str,
    now: f64,
    io: &mut dyn CloseIo,
) -> Result<(), String> {
    for rsid in io.reviewer_ids()? {
        for rec in io.findings(&rsid)? {
            let Value::Object(rec) = rec else { continue };
            let state = rec.get("state").and_then(Value::as_str).unwrap_or("");
            if state != "verified" && state != "approved" {
                continue;
            }
            let proj_k = str_or_empty(rec.get("project"));
            if state == "verified" && nowork::verified_is_stale(&rec, now) {
                let why = nowork::verified_stuck_reason(level, &rec, advance::is_sensitive(&rec, false));
                ctx.review_stuck.entry(proj_k).or_default().push(why);
                continue;
            }
            ctx.review.entry(proj_k).or_insert_with(|| format!("bulgu:{state}"));
        }
    }
    for row in io.advance_candidates()? {
        ctx.review.entry(str_or_empty(row.get("project"))).or_insert_with(|| "bulgu:ilerletme".into());
    }
    for k in io.running_keys()? {
        let proj = k.split('|').next().unwrap_or("").to_string();
        ctx.review.entry(proj).or_insert_with(|| nowork::RUNNING_REVIEW.into());
    }
    let tgt = lessons::target_project(&Value::String(lessons_project.to_string()));
    if !tgt.is_empty() {
        let (ls, states) = io.lessons()?;
        let rows = lessons::lesson_rows(&ls, &states, now).map_err(|e| e.0)?;
        if rows.iter().any(|r| r.get("status").and_then(Value::as_str) == Some("pending")) {
            ctx.review.entry(tgt).or_insert_with(|| "ders:bekliyor".into());
        }
    }
    Ok(())
}

// ── usage_tick / usage_poll ──────────────────────────────────────────────────────────────────────────────────────────

/// py: usage_poll.MODES
pub const USAGE_MODES: [&str; 2] = ["tek", "tick"];
/// py: usage_poll.DEFAULT_MODE
pub const USAGE_DEFAULT_MODE: &str = "tek";
/// py: usage_poll.SESSION_MIN_GAP
pub const USAGE_SESSION_MIN_GAP: f64 = 1800.0;

/// `str(value or "").strip().lower()` MODES içindeyse o, değilse varsayılan. Dizge olmayan değerin `str()`i hiçbir kipe eşit
/// olamaz (varsayılan).
///
/// py: usage_poll.normalize_mode
pub fn normalize_mode(value: &Value) -> &'static str {
    let Value::String(s) = value else { return USAGE_DEFAULT_MODE };
    let v = pyc::lower(pyc::strip(s));
    USAGE_MODES.into_iter().find(|m| *m == v).unwrap_or(USAGE_DEFAULT_MODE)
}

/// Okunacak sağlayıcılar: oturumsuz olanlar hep; oturum isteyenler son okumadan `SESSION_MIN_GAP` sonra (tam sınır dahil).
///
/// py: usage_poll.due
pub fn usage_due(kinds: &IndexMap<String, bool>, now: f64, per_at: &IndexMap<String, f64>) -> BTreeSet<String> {
    kinds
        .iter()
        .filter(|(n, needs)| !**needs || per_at.get(*n).is_none_or(|at| now - at >= USAGE_SESSION_MIN_GAP))
        .map(|(n, _)| n.clone())
        .collect()
}

/// `web_steward.usage_tick`in kapısı: toplayıcı kayıtlı ve ayarın `usage_mode`u `tick` ise `usage_poll.tick` çağrılır (istisnası
/// `diag_log("steward_usage_tick_failed")` ile yutulur, çağıranda).
///
/// py: web_steward.usage_tick
pub fn usage_tick_gate(hook_set: bool, mode: &Value) -> bool {
    hook_set && normalize_mode(mode) == "tick"
}

/// `usage_poll._STATE`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsagePoll {
    pub at: f64,
    pub providers: Doc,
    pub per_at: IndexMap<String, f64>,
    pub busy: bool,
}

impl UsagePoll {
    /// `tick`in kilit altı kısmı: başlatılacaksa okunacak adlar (`busy` ve `per_at` güncellenmiş), yoksa `None` (`tick` False).
    /// `now` = `time.time() if now is None else now` (çağıranda).
    ///
    /// py: usage_poll.tick
    pub fn begin(&mut self, mode: &Value, kinds: &IndexMap<String, bool>, now: f64) -> Option<BTreeSet<String>> {
        if normalize_mode(mode) != "tick" || self.busy {
            return None;
        }
        let names = usage_due(kinds, now, &self.per_at);
        if names.is_empty() {
            return None;
        }
        self.busy = true;
        for n in &names {
            self.per_at.insert(n.clone(), now);
        }
        Some(names)
    }

    /// Arka plan okumasının sonu (`run`): `res` = `collect(only=names)` dönüşü, `Err` = istisna. `(res or {}).get("providers") or {}`
    /// sözlükse birleşir ve `at = t`; sözlük olmayan doğru değer (Python'da `AttributeError`/`update` hatası) yutulur, `at` değişmez.
    /// `dict.update`in ikili listesini kabul etmesi taklit edilmez. `busy` her durumda kalkar.
    ///
    /// py: usage_poll.tick
    pub fn finish(&mut self, t: f64, res: Result<Value, ()>) {
        self.busy = false;
        let Ok(res) = res else { return };
        let provs = match &res {
            Value::Object(o) => o.get("providers").cloned().unwrap_or(Value::Null),
            v if !pyc::truthy(v) => Value::Null,
            _ => return,
        };
        match provs {
            Value::Object(p) => self.providers.extend(p),
            v if !pyc::truthy(&v) => {}
            _ => return,
        }
        self.at = t;
    }

    /// py: usage_poll.last
    pub fn last(&self) -> Value {
        json!({"ok": true, "cached": true, "at": self.at, "providers": self.providers, "per_at": self.per_at})
    }
}

// ── _tick_round_inner ────────────────────────────────────────────────────────────────────────────────────────────────

/// `_tick_round_inner`in G/Ç'si. `Err(repr)` = Python istisnası.
pub trait RoundIo {
    fn quota_tick(&mut self);
    fn usage_tick(&mut self);
    /// `ucli_cost_watch(base)`.
    fn cost_watch(&mut self) -> Result<(), String>;
    fn disk_watch(&mut self) -> Result<(), String>;
    /// `steward_config(sid)` -> `(role, enabled)`.
    fn config(&mut self, sid: &str) -> Result<(String, bool), String>;
    /// `web_review.review_tick(cfg)` (`None`/boş = `{}`).
    fn review_tick(&mut self, sid: &str) -> Result<Doc, String>;
    fn mark_reviewer_tick(&mut self, sid: &str) -> Result<(), String>;
    fn auto_review_verify(&mut self, sid: &str) -> Result<(), String>;
    fn review_disable(&mut self, sid: &str) -> Result<(), String>;
    /// `tick_once(trigger, sid, starts_left=..., cards=False)`.
    fn tick_once(&mut self, sid: &str, starts_left: i64) -> Result<Doc, String>;
    /// `cards_round(enabled)` (etkin kimliklerin yapılandırmaları, sırayla).
    fn cards_round(&mut self, enabled: &[String]) -> Result<(), String>;
    fn shutdown_tick(&mut self, sid: &str) -> Result<(), String>;
    /// `_collect_views(steward_config(disabled[0]))` + `_ownership_index()`.
    fn passive_prepare(&mut self, first: &str) -> Result<(), String>;
    fn passive_scan(&mut self, sid: &str) -> Result<(), String>;
    fn diag(&mut self, name: &str, fields: Value);
    fn log_event(&mut self, name: &str, sid: &str, fields: Value);
}

/// `int(res.get("started") or 0)`; Python istisnasında `repr`i.
pub fn started_of(res: &Doc) -> Result<i64, String> {
    let v = res.get("started").filter(|v| pyc::truthy(v)).cloned().unwrap_or(json!(0));
    if let Some(n) = pyc::to_int(&v) {
        return Ok(n);
    }
    let msg = match &v {
        Value::String(s) => {
            return Err(format!(
                "ValueError({})",
                pyc::repr_str(&format!("invalid literal for int() with base 10: {}", pyc::repr_str(s)))
            ))
        }
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
        _ => "object",
    };
    Err(format!(
        "TypeError({})",
        pyc::repr_str(&format!("int() argument must be a string, a bytes-like object or a real number, not '{msg}'"))
    ))
}

/// Bir değnekçi turu: `sids` = `steward_ids()` sırası, `max_starts_total` = `steward_config().max_starts_total` (temel ayar).
/// Dönüş = Python `results` listesi. Yalnız `enabled` kimlikler SIRAYLA tick'lenir, makine geneli başlatma bütçesi
/// (`max(0, max_starts_total)`) kimlikler arasında taşınır: `starts_left = max(0, starts_left - int(res.started or 0))`
/// (negatif `started` bütçeyi BÜYÜTÜR, aynen).
///
/// py: web_steward._tick_round_inner
pub fn tick_round(max_starts_total: i64, sids: &[String], io: &mut dyn RoundIo) -> Vec<Value> {
    io.quota_tick();
    io.usage_tick();
    if let Err(e) = io.cost_watch() {
        io.diag("ucli_cost_watch_failed", json!({"error": e}));
    }
    if let Err(e) = io.disk_watch() {
        io.diag("disk_watch_failed", json!({"error": e}));
    }
    let mut starts_left = max_starts_total.max(0);
    let mut results = Vec::new();
    let mut enabled: Vec<String> = Vec::new();
    let mut disabled: Vec<String> = Vec::new();
    let mut reviewers: BTreeSet<String> = BTreeSet::new();
    for sid in sids {
        let r = round_one(sid, &mut starts_left, &mut results, &mut enabled, &mut disabled, &mut reviewers, io);
        if let Err(e) = r {
            io.diag("steward_tick_round_crashed", json!({"sid": sid, "error": e}));
            results.push(json!({"ok": false, "sid": sid, "error": e}));
        }
    }
    if let Err(e) = io.cards_round(&enabled) {
        io.diag("steward_card_tick_crashed", json!({"error": e}));
    }
    for sid in sids {
        if reviewers.contains(sid) {
            continue;
        }
        if let Err(e) = io.shutdown_tick(sid) {
            io.diag("steward_shutdown_crashed", json!({"sid": sid, "error": e}));
        }
    }
    if let Some(first) = disabled.first() {
        let r = io.passive_prepare(first).and_then(|()| disabled.iter().try_for_each(|sid| io.passive_scan(sid)));
        if let Err(e) = r {
            io.diag("steward_passive_scan_crashed", json!({"error": e}));
        }
    }
    results
}

fn round_one(
    sid: &str,
    starts_left: &mut i64,
    results: &mut Vec<Value>,
    enabled: &mut Vec<String>,
    disabled: &mut Vec<String>,
    reviewers: &mut BTreeSet<String>,
    io: &mut dyn RoundIo,
) -> Result<(), String> {
    let (role, on) = io.config(sid)?;
    if role == "reviewer" {
        reviewers.insert(sid.to_string());
        if on {
            let mut res = io.review_tick(sid)?;
            res.insert("sid".into(), json!(sid));
            res.insert("role".into(), json!("reviewer"));
            results.push(Value::Object(res));
            io.mark_reviewer_tick(sid)?;
            if let Err(e) = io.auto_review_verify(sid) {
                io.log_event("review_auto_verify_failed", sid, json!({"error": pyc::head(&e, 200)}));
            }
        } else {
            io.review_disable(sid)?;
        }
        return Ok(());
    }
    if !on {
        disabled.push(sid.to_string());
        return Ok(());
    }
    enabled.push(sid.to_string());
    let mut res = io.tick_once(sid, *starts_left)?;
    *starts_left = (*starts_left - started_of(&res)?).max(0);
    res.insert("sid".into(), json!(sid));
    results.push(Value::Object(res));
    Ok(())
}
