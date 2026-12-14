//! D7: tick planlayıcı (Python `web_review.py` `review_tick` 2261, `_tick_slots` 2493, `anthropic_*` 2449-2492, `review_backlog` 1858,
//! `_ready_project` 2413, `prepare_project`/`review_cwd`/`_log_copy_fail`, `_head_of`, `refresh_agy_blocks`/`fetch_agy_usage`,
//! `refresh_copilot_blocks`/`copilot_quota_info`, `sync_pool`, `current_targets`, `review_disable`, `cancel_all`).
//!
//! Karar saf çekirdekte (`cops-review-core`: `planner`, `limits`, `targets`, `report`) hazırdır; burada yalnız ORKESTRASYON vardır.
//! Dış dünya üç kancadan gelir (hepsi `Send + Sync`, tick iş parçacığına verilir): [`TickHost`] (proje klasörü, sahiplik, model
//! listeleri, kota bekçisi, kullanım durumu, git kapısı), [`RunOps`] (koşucu: iş kayıtları, yuvalar, `start_job`, iptal, açılış
//! kurtarma; üretimde [`RunnerOps`]), [`SideOps`] (D6 yan işleri; üretimde `Side`). Tick C8 zamanlayıcısına bağlanır ama reviewer
//! kimlikleri C8 kilidinin DIŞINDADIR: bağ copsdev'de.
//!
//! Bilinçli fark (docs/rs-c9.md Karar 1): claude yuvası açık `claude=N` (N>0) yoksa 0 sayılır (tek iş kipi dahil). Python claude'u
//! varsayılan 1 yuva ile (ya da tek iş kipinde sınırsız) başlatırdı; burada claude hedefleri planlanmadan elenir (koşucu da
//! `claude kapalı (0 yuva)` ile reddederdi: her tick `review_failed` döngüsü olmasın).
use crate::gitrun::Exec;
use crate::localcopy::{eligible, prepare_copy, project_head};
use crate::revstore::is_fable_path;
use crate::runner::{lock, RunCfg, RunOpts, Runner};
use crate::side::{Side, SideCfg};
use crate::slots::{key_mode, slots_for, SlotConfig};
use crate::text::tail;
use crate::verify::{verify_provider, VerifyCfg};
use cops_review_core::limits::{
    fmt_g, parse_agy_entries, parse_copilot_entries, reconcile_agy_blocks, reconcile_copilot_blocks,
};
use cops_review_core::planner::{
    backlogged_projects, next_review, open_review_lines, pair_key, pairs, pool_enabled, pool_sync,
    window_seconds, PlanOpts, BACKLOG_FILES,
};
use cops_review_core::py;
use cops_review_core::report::anthropic_spend;
use cops_review_core::store::{round_to, ReviewStore};
use cops_review_core::targets::{claude_is_subscription, targets_from_config, ReviewTarget, MODES};
use cops_state::json::{Json, Map};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// `_BACKLOG_TTL`.
pub const BACKLOG_TTL: f64 = 600.0;
/// `COPY_FAIL_LOG_SECONDS`.
pub const COPY_FAIL_LOG_SECONDS: f64 = 3600.0;

/// `steward.Config`in tick'in okuduğu alanlar (varsayılanlar `steward.Config` ile aynı).
#[derive(Debug, Clone, PartialEq)]
pub struct TickCfg {
    pub sid: String,
    pub enabled: bool,
    pub drain: bool,
    pub lang: String,
    pub review_min_gap_minutes: i64,
    /// `getattr(cfg, "review_window_hours", 720)` (ham değer: `window_seconds` geçersizi 15 güne düşürür).
    pub review_window_hours: Json,
    pub review_backlog_max: i64,
    pub review_anthropic_projects: String,
    pub review_anthropic_budget_usd: f64,
    pub review_copilot_stop_pct: f64,
    pub verify: VerifyCfg,
    pub run: RunCfg,
    pub side: SideCfg,
}

impl Default for TickCfg {
    fn default() -> Self {
        TickCfg {
            sid: "default".into(),
            enabled: false,
            drain: false,
            lang: "tr".into(),
            review_min_gap_minutes: 10,
            review_window_hours: Json::Int(360),
            review_backlog_max: 50,
            review_anthropic_projects: String::new(),
            review_anthropic_budget_usd: 100.0,
            review_copilot_stop_pct: 95.0,
            verify: VerifyCfg::default(),
            run: RunCfg::default(),
            side: SideCfg::default(),
        }
    }
}

/// `start_job` sonucu (`res.get("ok")`, `res.get("error")`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartOut {
    pub ok: bool,
    pub error: Option<String>,
}

/// Tick'in dış dünyası (proje klasörü, sahiplik, model listeleri, kota bekçisi, kullanım durumu, git). `Err(String)` = Python
/// istisnası (iletisi `repr`); tick bunları Python'daki gibi yakalar/günlüğe yazar.
pub trait TickHost: Send + Sync {
    /// `sw.log_event(event, paths=<kimlik>, **fields)`; `root` = kimliğin `steward` kökü.
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>);
    /// `time.time()`.
    fn now(&self) -> f64;
    /// `project_cwd(name)` (instances kaydı; yok = "").
    fn project_cwd(&self, name: &str) -> String;
    /// `remote_host(project)`: sahip `review_where=remote` seçtiyse uzak host, değilse "".
    fn remote_host(&self, project: &str) -> String;
    /// Uzak (tek sahipli, `host`'lu) projenin `(review_where, local_path)`i; yerel proje = `None` (`remote_projects(idx).get(name)`).
    fn remote_choice(&self, name: &str) -> Option<(String, String)>;
    /// `remote_ready(project)`: uzak kapılar + host tazeliği + uzak klasör (D9 sürücüsü).
    fn remote_ready(&self, project: &str) -> (bool, String);
    /// `local_owned_names()`: havuza girebilecek proje adları (sıralı).
    fn local_owned_names(&self) -> Vec<String>;
    /// `available_models()`: (agy modelleri, Evren modelleri).
    fn available_models(&self) -> (Vec<String>, Vec<String>);
    /// `claude_catalog()`: model -> enabled|disabled.
    fn claude_catalog(&self) -> Map;
    /// `_quota_blocking()` (C8 kota bekçisi).
    fn quota_blocking(&self) -> bool;
    /// `usage_state.provider(name, now=)` (bayat bayrağıyla); hiç okunmadıysa `None`.
    fn usage_provider(&self, name: &str, now: f64) -> Result<Option<Json>, String>;
    /// `ask_remote_choice(cfg, now)` (D9): açılan projenin adı.
    fn ask_remote_choice(&self, _now: f64) -> Result<Option<String>, String> {
        Ok(None)
    }
    /// `sweep_remote(now)` (D9): kapatılan yetim projeler.
    fn sweep_remote(&self, _now: f64) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// git kapısı (`rev-parse`, `status`, `pull --ff-only`).
    fn exec(&self) -> &dyn Exec;
}

/// Koşucu yüzü: iş kayıtları, yuvalar, başlatma/iptal, açılış kurtarması.
pub trait RunOps: Send + Sync {
    /// `running_keys(cfg.sid)` + `manual` bayrağı (anahtara göre sıralı).
    fn running(&self, sid: &str) -> Vec<(String, bool)>;
    /// `busy_keys()`.
    fn busy_keys(&self) -> Vec<String>;
    /// `_slots_for(cfg)`.
    fn slots(&self, cfg: &RunCfg, now: f64) -> SlotConfig;
    /// `cancel_key(key)`.
    fn cancel_key(&self, key: &str) -> bool;
    /// `start_job(p, cfg, proj, target, cwd)`.
    fn start(&self, cfg: &TickCfg, project: &str, target: &ReviewTarget, cwd: &str) -> StartOut;
    /// `recover_on_start(p, now=, cfg=)`: `partial` yapılan çift sayısı.
    fn recover_on_start(&self, cfg: &RunCfg, now: f64) -> Result<usize, String>;
    /// `recover_self_verify(p)`.
    fn recover_self_verify(&self) -> Result<usize, String>;
    /// `self_verify_running()`.
    fn self_verify_running(&self) -> bool;
}

/// D6 yan işleri (üretimde `Side`). `Err` = Python istisnası iletisi.
pub trait SideOps: Send + Sync {
    fn process_verdicts(&self, now: f64) -> Result<Vec<String>, String>;
    fn auto_approve(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>, String>;
    fn auto_export(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>, String>;
    fn before_tbd(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>, String>;
    fn store_reports(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>, String>;
    fn store_commit(&self, cfg: &SideCfg, now: f64, force: bool) -> Result<usize, String>;
}

impl SideOps for Side {
    fn process_verdicts(&self, now: f64) -> Result<Vec<String>, String> {
        Side::process_verdicts(self, now).map_err(|e| e.to_string())
    }
    fn auto_approve(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>, String> {
        Side::auto_approve(self, cfg, now).map_err(|e| e.to_string())
    }
    fn auto_export(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>, String> {
        Side::auto_export(self, cfg, now).map_err(|e| e.to_string())
    }
    fn before_tbd(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>, String> {
        Side::before_tbd(self, cfg, now).map_err(|e| e.to_string())
    }
    fn store_reports(&self, cfg: &SideCfg, now: f64) -> Result<Vec<String>, String> {
        Side::store_reports(self, cfg, now).map_err(|e| e.to_string())
    }
    fn store_commit(&self, cfg: &SideCfg, now: f64, force: bool) -> Result<usize, String> {
        Side::store_commit(self, cfg, now, force).map_err(|e| e.to_string())
    }
}

/// Üretim koşucu yüzü: `Runner` + yuva/ölçekleyici + `run_job`. Koşu iş parçacıkları `handles`ta tutulur (testler bekler;
/// Python `_REVIEW_BACKGROUND` iken `join` yok).
pub struct RunnerOps {
    pub runner: Arc<Runner>,
    handles: Mutex<Vec<JoinHandle<()>>>,
}

impl RunnerOps {
    pub fn new(runner: Arc<Runner>) -> RunnerOps {
        RunnerOps {
            runner,
            handles: Mutex::new(Vec::new()),
        }
    }

    /// D8: HTTP yüzeyinin başlattığı iş parçacığını (koşu, self doğrulama) kaydeder.
    pub fn keep(&self, h: JoinHandle<()>) {
        lock(&self.handles).push(h);
    }

    /// Başlatılan koşu iş parçacıklarını (ve açılış sahiplenmelerini) alır (testler `join` eder).
    pub fn take_handles(&self) -> Vec<JoinHandle<()>> {
        std::mem::take(&mut *lock(&self.handles))
    }
}

impl RunOps for RunnerOps {
    fn running(&self, sid: &str) -> Vec<(String, bool)> {
        self.runner.running_jobs(sid)
    }
    fn busy_keys(&self) -> Vec<String> {
        self.runner.busy_keys()
    }
    fn slots(&self, cfg: &RunCfg, now: f64) -> SlotConfig {
        slots_for(
            self.runner.slots(),
            self.runner.scale(),
            &cfg.review_slots,
            &cfg.review_evren_autoscale,
            now,
            self.runner.env.settings().quota(),
        )
    }
    fn cancel_key(&self, key: &str) -> bool {
        self.runner.cancel_key(key)
    }
    fn start(&self, cfg: &TickCfg, project: &str, target: &ReviewTarget, cwd: &str) -> StartOut {
        let lang = if cfg.lang.is_empty() { "tr" } else { &cfg.lang };
        let res = self.runner.run_job(
            &cfg.run,
            &RunOpts {
                project,
                cwd,
                target,
                lang,
                manual: false,
            },
        );
        if let Some(h) = res.handle {
            lock(&self.handles).push(h);
        }
        match (res.ok, res.error, res.deferred) {
            (true, _, _) => StartOut {
                ok: true,
                error: None,
            },
            (false, Some(e), _) => StartOut {
                ok: false,
                error: Some(e),
            },
            (false, None, Some(d)) => StartOut {
                ok: false,
                error: Some(d),
            },
            (false, None, None) => StartOut {
                ok: false,
                error: None,
            },
        }
    }
    fn recover_on_start(&self, cfg: &RunCfg, _now: f64) -> Result<usize, String> {
        let r = self.runner.recover_on_start(Some(cfg))?;
        lock(&self.handles).extend(r.handles);
        Ok(r.partial)
    }
    fn recover_self_verify(&self) -> Result<usize, String> {
        Ok(self.runner.recover_self_verify())
    }
    fn self_verify_running(&self) -> bool {
        self.runner.self_verify_running("")
    }
}

/// `review_tick` dönüşü (`{"ok", "actions", "started", "noop", ...}`).
#[derive(Debug, Clone, PartialEq)]
pub struct TickOut {
    pub ok: bool,
    pub actions: Vec<Json>,
    pub started: i64,
    pub noop: bool,
    /// `busy`, `draining`, `waiting`, `reason`, `error`, `disabled` (Python sözlük sırasıyla).
    pub extra: Vec<(&'static str, Json)>,
}

impl TickOut {
    pub fn to_json(&self) -> Json {
        let mut m = Map::new();
        m.insert("ok".into(), Json::Bool(self.ok));
        m.insert("actions".into(), Json::Array(self.actions.clone()));
        m.insert("started".into(), Json::Int(self.started));
        m.insert("noop".into(), Json::Bool(self.noop));
        for (k, v) in &self.extra {
            m.insert((*k).to_string(), v.clone());
        }
        Json::Object(m)
    }
}

/// `_ready_project` sonucu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
    /// Hazır.
    Ok,
    /// Uzak proje + evren dışı hedef: yalnız bu çift/mod atlanır.
    Mode,
    /// Klasör yok / yerel kopya hazırlanamadı / uzak kapı kapalı: proje bu turda atlanır.
    Proj,
}

fn obj(v: Vec<(&str, Json)>) -> Json {
    let mut m = Map::new();
    for (k, x) in v {
        m.insert(k.to_string(), x);
    }
    Json::Object(m)
}

fn strs(v: &[String]) -> Json {
    Json::Array(v.iter().map(|s| Json::from(s.as_str())).collect())
}

fn opt_str(v: &Option<String>) -> Json {
    v.as_ref().map_or(Json::Null, |s| Json::from(s.as_str()))
}

fn project_of(key: &str) -> &str {
    key.split('|').next().unwrap_or("")
}

/// Bir reviewer kimliğinin tick planlayıcısı (süreç içi belleği: `_RECOVERED`, `_BACKLOG_CACHE`, `_COPY_FAIL`).
pub struct Tick {
    store: Arc<ReviewStore>,
    host: Arc<dyn TickHost>,
    run: Arc<dyn RunOps>,
    side: Arc<dyn SideOps>,
    recovered: AtomicBool,
    backlog: Mutex<HashMap<String, (f64, i64)>>,
    copy_fail: Mutex<HashMap<String, (String, f64)>>,
}

impl Tick {
    pub fn new(
        store: Arc<ReviewStore>,
        host: Arc<dyn TickHost>,
        run: Arc<dyn RunOps>,
        side: Arc<dyn SideOps>,
    ) -> Tick {
        Tick {
            store,
            host,
            run,
            side,
            recovered: AtomicBool::new(false),
            backlog: Mutex::new(HashMap::new()),
            copy_fail: Mutex::new(HashMap::new()),
        }
    }

    fn root(&self) -> String {
        self.store.paths.root.to_string_lossy().into_owned()
    }

    /// D8: HTTP yüzeyi günlük/saat/uzak kapı için aynı dış dünyayı kullanır.
    pub fn host(&self) -> &Arc<dyn TickHost> {
        &self.host
    }

    fn log(&self, event: &str, fields: Vec<(&str, Json)>) {
        self.host.log_event(
            &self.root(),
            event,
            fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        );
    }

    fn log_err(&self, event: &str, e: &str) {
        self.log(event, vec![("error", tail(e, &[]).into())]);
    }

    // ── proje klasörü ───────────────────────────────────────────────────────────────────────────

    /// `remote_copy_path(name)`: uzak projenin review edilebilir YEREL kopyası (sahip `local` seçti ve yol git deposu); yoksa "".
    fn remote_copy_path(&self, name: &str) -> String {
        match self.host.remote_choice(name) {
            Some((wh, path)) if eligible(&wh, &path) => path,
            _ => String::new(),
        }
    }

    /// `review_cwd(name)`: uzak projede sahibin seçtiği yerel kopya, değilse projenin yerel klasörü.
    pub fn review_cwd(&self, name: &str) -> String {
        let c = self.remote_copy_path(name);
        if c.is_empty() {
            self.host.project_cwd(name)
        } else {
            c
        }
    }

    /// `prepare_project(name)`: uzak projenin yerel kopyası `git pull --ff-only` ile güncellenir. Yerel proje = `(true, "")`.
    pub fn prepare_project(&self, name: &str) -> (bool, String) {
        let path = self.remote_copy_path(name);
        if path.is_empty() {
            return (true, String::new());
        }
        prepare_copy(self.host.exec(), &path)
    }

    /// `_log_copy_fail`: aynı hata saatte bir yazılır.
    pub fn log_copy_fail(&self, project: &str, msg: &str, now: f64) {
        {
            let mut g = lock(&self.copy_fail);
            if let Some((m, at)) = g.get(project) {
                if m == msg && now - at < COPY_FAIL_LOG_SECONDS {
                    return;
                }
            }
            g.insert(project.to_string(), (msg.to_string(), now));
        }
        self.log(
            "review_copy_not_ready",
            vec![("project", project.into()), ("error", msg.into())],
        );
    }

    /// `_head_of(pr)`: uzak projede "", yerelde projenin git HEAD'i.
    pub fn head_of(&self, pr: &str) -> String {
        if !self.host.remote_host(pr).is_empty() {
            return String::new();
        }
        project_head(self.host.exec(), &self.host.project_cwd(pr))
    }

    /// `review_backlog(name)`: projenin YEREL `TODO.md`+`RTODO.md`'sindeki açık review satırı (10 dk önbellek).
    pub fn review_backlog(&self, name: &str, now: f64) -> i64 {
        if let Some((at, n)) = lock(&self.backlog).get(name) {
            if now - at < BACKLOG_TTL {
                return *n;
            }
        }
        let cwd = self.host.project_cwd(name);
        let mut n = 0i64;
        for f in BACKLOG_FILES {
            if cwd.is_empty() {
                continue;
            }
            let path = Path::new(&cwd).join(f);
            if path.is_file() {
                if let Ok(b) = std::fs::read(&path) {
                    n += open_review_lines(&String::from_utf8_lossy(&b)) as i64;
                }
            }
        }
        lock(&self.backlog).insert(name.to_string(), (now, n));
        n
    }

    /// `_backlog_skip(cfg, pool)`: açık review birikimi eşiği aşan projeler.
    pub fn backlog_skip(&self, cfg: &TickCfg, pool: &Json) -> Vec<String> {
        let now = self.host.now();
        backlogged_projects(
            pool,
            |p| Some(self.review_backlog(p, now)),
            cfg.review_backlog_max,
        )
    }

    /// `_ready_project`: koşudan önce proje hazır mı.
    pub fn ready_project(
        &self,
        proj: &str,
        target: &ReviewTarget,
        t: f64,
        actions: &mut Vec<Json>,
    ) -> (Ready, String) {
        if !self.host.remote_host(proj).is_empty() {
            if target.mode != "evren" {
                let msg = "remote review runs evren (ucli) targets only";
                self.log_copy_fail(proj, msg, t);
                actions.push(obj(vec![
                    ("kind", "remote_not_ready".into()),
                    ("project", proj.into()),
                    ("error", msg.into()),
                ]));
                return (Ready::Mode, String::new());
            }
            let (ready, msg) = self.host.remote_ready(proj);
            if ready {
                return (Ready::Ok, String::new());
            }
            self.log_copy_fail(proj, &msg, t);
            actions.push(obj(vec![
                ("kind", "remote_not_ready".into()),
                ("project", proj.into()),
                ("error", msg.as_str().into()),
            ]));
            return (Ready::Proj, String::new());
        }
        let cwd = self.review_cwd(proj);
        if !cwd.is_empty() && Path::new(&cwd).is_dir() {
            let (ready, msg) = self.prepare_project(proj);
            if ready {
                return (Ready::Ok, cwd);
            }
            self.log_copy_fail(proj, &msg, t);
            actions.push(obj(vec![
                ("kind", "copy_not_ready".into()),
                ("project", proj.into()),
                ("error", msg.as_str().into()),
            ]));
        }
        (Ready::Proj, String::new())
    }

    // ── anthropic süzgeci ───────────────────────────────────────────────────────────────────────

    /// `anthropic_excluded(cfg, pool)`: `review_anthropic_projects` dışındaki etkin projeler.
    pub fn anthropic_excluded(cfg: &TickCfg, pool: &Json) -> Vec<String> {
        let allow = allow_list(&cfg.review_anthropic_projects);
        pool_enabled(pool)
            .into_iter()
            .filter(|p| !allow.contains(p))
            .collect()
    }

    /// `anthropic_trial_complete(cfg, pool, hist, targets)`: izinli her proje x her anthropic hedefi bir kez `done`.
    pub fn anthropic_trial_complete(cfg: &TickCfg, hist: &Json, targets: &[ReviewTarget]) -> bool {
        let allow = allow_list(&cfg.review_anthropic_projects);
        let ant: Vec<&ReviewTarget> = targets.iter().filter(|t| t.mode == "anthropic").collect();
        if allow.is_empty() || ant.is_empty() {
            return false;
        }
        let empty = Map::new();
        let prs = pairs(hist).unwrap_or(&empty);
        allow.iter().all(|pr| {
            ant.iter().all(|t| {
                prs.get(&pair_key(pr, t))
                    .and_then(Json::as_object)
                    .is_some_and(|r| py::is_str(r.get("status"), "done"))
            })
        })
    }

    /// `anthropic_budget_block(p, cfg)`: ret nedeni ("" = serbest).
    pub fn anthropic_budget_block(&self, cfg: &TickCfg) -> String {
        let cap = cfg.review_anthropic_budget_usd;
        if cap <= 0.0 || cap.is_nan() {
            return String::new();
        }
        let (spent, problem) = anthropic_spend(&self.store.paths.reviews.to_string_lossy());
        if let Some(problem) = problem {
            self.log(
                "review_anthropic_budget_unverifiable",
                vec![
                    ("cap", Json::Float(cap)),
                    ("reason", problem.as_str().into()),
                    (
                        "message",
                        format!(
                            "anthropic inceleme koşuları başlatılmıyor: harcama sayılamıyor ({problem}); reviews altındaki \
                             bu kaydı düzeltin ya da review_anthropic_budget_usd=0 ile bütçe denetimini kapatın"
                        )
                        .into(),
                    ),
                ],
            );
            return format!("anthropic review budget cannot be verified ({problem})");
        }
        if spent >= cap {
            self.log(
                "review_anthropic_budget_reached",
                vec![
                    ("spent", Json::Float(round_to(spent, 2))),
                    ("cap", Json::Float(cap)),
                ],
            );
            return format!(
                "anthropic review budget reached ({spent:.2} / {} USD)",
                fmt_g(cap)
            );
        }
        String::new()
    }

    /// `anthropic_filter(p, cfg, targets, pool, hist)`.
    pub fn anthropic_filter(
        &self,
        cfg: &TickCfg,
        targets: Vec<ReviewTarget>,
        hist: Option<&Json>,
    ) -> Vec<ReviewTarget> {
        if !targets.iter().any(|t| t.mode == "anthropic") {
            return targets;
        }
        if let Some(h) = hist {
            if Self::anthropic_trial_complete(cfg, h, &targets) {
                return targets
                    .into_iter()
                    .filter(|t| t.mode != "anthropic")
                    .collect();
            }
        }
        if !self.anthropic_budget_block(cfg).is_empty() {
            return targets
                .into_iter()
                .filter(|t| t.mode != "anthropic")
                .collect();
        }
        targets
    }

    // ── kullanım durumundan engeller ────────────────────────────────────────────────────────────

    /// `refresh_agy_blocks(p, targets, t)`: agy engellerini `/usage` gerçeğine çeker. Değişen anahtarlar.
    pub fn refresh_agy_blocks(
        &self,
        targets: &[ReviewTarget],
        t: f64,
    ) -> Result<Vec<String>, String> {
        if !targets.iter().any(|x| x.mode == "agy") {
            return Ok(Vec::new());
        }
        // `fetch_agy_usage`: bayat (>10 dk) ya da hiç okunmadıysa {} (engellere dokunulmaz)
        let rec = self.host.usage_provider("agy", t)?;
        let Some(rec) = rec.filter(usable) else {
            return Ok(Vec::new());
        };
        let entries = rec.get("entries").cloned().unwrap_or(Json::Null);
        let entries = if py::truthy(Some(&entries)) {
            entries
        } else {
            Json::Array(Vec::new())
        };
        let usage = parse_agy_entries(&entries);
        if usage.is_empty() {
            return Ok(Vec::new());
        }
        let keys: Vec<String> = targets
            .iter()
            .filter(|x| x.mode == "agy")
            .map(ReviewTarget::key)
            .collect();
        let changed = {
            let _g = self.store.lock().map_err(|e| e.to_string())?;
            let mut hist = self.store.load_history().map_err(|e| e.to_string())?;
            let changed =
                reconcile_agy_blocks(&mut hist, &usage, &keys, t).map_err(|e| e.to_string())?;
            if !changed.is_empty() {
                self.store.save_history(&hist).map_err(|e| e.to_string())?;
            }
            changed
        };
        if !changed.is_empty() {
            self.log("review_agy_usage_blocks", vec![("changed", strs(&changed))]);
        }
        Ok(changed)
    }

    /// `copilot_quota_info(t)`: (kullanılan %, reset epoch, detay).
    pub fn copilot_quota_info(&self, t: f64) -> Result<Option<(f64, f64, String)>, String> {
        let rec = self.host.usage_provider("copilot", t)?;
        let Some(rec) = rec.filter(usable) else {
            return Ok(None);
        };
        let entries = rec.get("entries").cloned().unwrap_or(Json::Null);
        let entries = if py::truthy(Some(&entries)) {
            entries
        } else {
            Json::Array(Vec::new())
        };
        let at = py::num(rec.get("at"));
        Ok(parse_copilot_entries(
            &entries,
            t,
            if at == 0.0 { None } else { Some(at) },
        ))
    }

    /// `refresh_copilot_blocks(p, cfg, targets, t)`: copilot kipini kullanım yüzdesine göre ÖNCEDEN bloklar.
    pub fn refresh_copilot_blocks(
        &self,
        cfg: &TickCfg,
        targets: &[ReviewTarget],
        t: f64,
    ) -> Result<Vec<String>, String> {
        let stop = cfg.review_copilot_stop_pct;
        if stop <= 0.0 || !targets.iter().any(|x| x.mode == "copilot") {
            return Ok(Vec::new());
        }
        let Some(info) = self.copilot_quota_info(t)? else {
            return Ok(Vec::new());
        };
        let changed = {
            let _g = self.store.lock().map_err(|e| e.to_string())?;
            let mut hist = self.store.load_history().map_err(|e| e.to_string())?;
            let changed = reconcile_copilot_blocks(&mut hist, Some(&info), stop, t)
                .map_err(|e| e.to_string())?;
            if !changed.is_empty() {
                self.store.save_history(&hist).map_err(|e| e.to_string())?;
            }
            changed
        };
        if !changed.is_empty() {
            self.log(
                "review_copilot_usage_blocks",
                vec![
                    ("pct", Json::Float(info.0)),
                    ("stop", Json::Float(stop)),
                    ("until", Json::Float(info.1)),
                ],
            );
        }
        Ok(changed)
    }

    // ── havuz ve hedefler ───────────────────────────────────────────────────────────────────────

    /// `sync_pool(p, now)`: havuzu sahip adlarıyla eşler (kilit altında okuyup yazar). (havuz, değişti mi).
    pub fn sync_pool(&self, now: f64) -> Result<(Json, bool), String> {
        let names = self.host.local_owned_names();
        let _g = self.store.lock().map_err(|e| e.to_string())?;
        let pool = self.store.load_pool().map_err(|e| e.to_string())?;
        let (new, changed) = pool_sync(&pool, &names, now);
        if changed {
            self.store.save_pool(&new).map_err(|e| e.to_string())?;
        }
        Ok((new, changed))
    }

    /// `current_targets(cfg)`.
    pub fn current_targets(&self, cfg: &TickCfg) -> Vec<ReviewTarget> {
        let (agy, evren) = self.host.available_models();
        targets_from_config(&cfg.run.review, &agy, &evren, &self.host.claude_catalog())
    }

    /// `cancel_all(sid, project)`: `project` doluysa yalnız o projenin işleri.
    pub fn cancel_all(&self, sid: &str, project: &str) -> Vec<String> {
        self.run
            .running(sid)
            .into_iter()
            .map(|(k, _)| k)
            .filter(|k| project.is_empty() || project_of(k) == project)
            .filter(|k| self.run.cancel_key(k))
            .collect()
    }

    /// `review_disable(cfg)`: kapalı reviewer kimliği: koşan iş iptal edilir, hiçbir şey başlamaz.
    pub fn review_disable(&self, cfg: &TickCfg) -> TickOut {
        let cancelled = self.cancel_all(&cfg.sid, "");
        TickOut {
            ok: true,
            actions: cancelled
                .iter()
                .map(|k| {
                    obj(vec![
                        ("kind", "cancel".into()),
                        ("key", k.as_str().into()),
                        ("why", "disabled".into()),
                    ])
                })
                .collect(),
            started: 0,
            noop: cancelled.is_empty(),
            extra: vec![("disabled", Json::Bool(true))],
        }
    }

    fn done(
        ok: bool,
        actions: Vec<Json>,
        started: i64,
        noop: bool,
        extra: Vec<(&'static str, Json)>,
    ) -> TickOut {
        TickOut {
            ok,
            actions,
            started,
            noop,
            extra,
        }
    }

    // ── tick ────────────────────────────────────────────────────────────────────────────────────

    /// `review_tick(cfg, now)`: bir reviewer kimliğinin döngü turu (kapalıysa iptal -> ilk tick'te açılış kurtarması -> yan işler ->
    /// havuz eşitleme -> havuzdan çıkan işin iptali -> tek iş kuralı + en az aralık -> sıradaki çift -> `start_job`). Oturum AÇMAZ.
    /// `Err`: Python'da tick'ten sızan istisna (`tick_round` tek kimlik için yakalar).
    pub fn tick(&self, cfg: &TickCfg, now: Option<f64>) -> Result<TickOut, String> {
        if !cfg.enabled {
            return Ok(self.review_disable(cfg));
        }
        let t = now.unwrap_or_else(|| self.host.now());
        let mut actions: Vec<Json> = Vec::new();
        if !self.recovered.swap(true, Ordering::SeqCst) {
            let n = self.run.recover_on_start(&cfg.run, t)?;
            if n > 0 {
                actions.push(obj(vec![
                    ("kind", "recover".into()),
                    ("pairs", Json::Int(n as i64)),
                ]));
            }
            if let Err(e) = self.run.recover_self_verify() {
                self.log_err("review_self_verify_recover_failed", &e);
            }
        }
        let applied = match self.side.process_verdicts(t) {
            Ok(v) => v,
            Err(e) => {
                self.log_err("review_verdicts_failed", &e);
                Vec::new()
            }
        };
        if !applied.is_empty() {
            actions.push(obj(vec![
                ("kind", "verdicts".into()),
                ("findings", strs(&applied)),
            ]));
        }
        let auto = match self.side.auto_approve(&cfg.side, t) {
            Ok(v) => v,
            Err(e) => {
                self.log_err("review_auto_approve_failed", &e);
                Vec::new()
            }
        };
        if !auto.is_empty() {
            actions.push(obj(vec![
                ("kind", "auto_approve".into()),
                ("findings", strs(&auto)),
            ]));
        }
        let exp = match self.side.auto_export(&cfg.side, t) {
            Ok(v) => v,
            Err(e) => {
                self.log_err("review_auto_export_failed", &e);
                Vec::new()
            }
        };
        if !exp.is_empty() {
            actions.push(obj(vec![
                ("kind", "auto_export".into()),
                ("projects", strs(&exp)),
            ]));
        }
        let bt = match self.side.before_tbd(&cfg.side, t) {
            Ok(v) => v,
            Err(e) => {
                self.log_err("review_before_tbd_failed", &e);
                Vec::new()
            }
        };
        if !bt.is_empty() {
            actions.push(obj(vec![
                ("kind", "before_tbd".into()),
                ("findings", strs(&bt)),
            ]));
        }
        let stored = match self.side.store_reports(&cfg.side, t) {
            Ok(v) => v,
            Err(e) => {
                self.log_err("review_store_failed", &e);
                Vec::new()
            }
        };
        if !stored.is_empty() {
            actions.push(obj(vec![
                ("kind", "store_reports".into()),
                ("files", Json::Int(stored.len() as i64)),
            ]));
        }
        // Fable raporu az önce saklandıysa günlük aralık BEKLENMEZ: hemen commit+push
        let force = stored
            .iter()
            .any(|x| is_fable_path(x) && x.ends_with(".md"));
        let committed = match self.side.store_commit(&cfg.side, t, force) {
            Ok(n) => n,
            Err(e) => {
                self.log_err("review_store_commit_failed", &e);
                0
            }
        };
        if committed > 0 {
            actions.push(obj(vec![
                ("kind", "store_commit".into()),
                ("files", Json::Int(committed as i64)),
            ]));
        }
        let asked = match self.host.ask_remote_choice(t) {
            Ok(a) => a,
            Err(e) => {
                self.log_err("review_where_ask_failed", &e);
                None
            }
        };
        if let Some(a) = asked.filter(|a| !a.is_empty()) {
            actions.push(obj(vec![
                ("kind", "ask_remote_choice".into()),
                ("project", a.as_str().into()),
            ]));
        }
        match self.host.sweep_remote(t) {
            Ok(v) => {
                for swept in v {
                    actions.push(obj(vec![
                        ("kind", "remote_swept".into()),
                        ("project", swept.as_str().into()),
                    ]));
                }
            }
            Err(e) => self.log_err("review_remote_sweep_failed", &e),
        }
        let (pool, changed) = self.sync_pool(t)?;
        if changed {
            actions.push(obj(vec![("kind", "pool_sync".into())]));
        }
        let enabled: BTreeSet<String> = pool_enabled(&pool).into_iter().collect();
        for (k, manual) in self.run.running(&cfg.sid) {
            // havuzdan çıkan/devre dışı projenin işi
            if !enabled.contains(project_of(&k)) && !manual && self.run.cancel_key(&k) {
                actions.push(obj(vec![
                    ("kind", "cancel".into()),
                    ("key", k.as_str().into()),
                    ("why", "not in pool".into()),
                ]));
            }
        }
        let slot_cfg = self.run.slots(&cfg.run, t);
        if slot_cfg.slots.is_empty() && !self.run.busy_keys().is_empty() {
            let noop = actions.is_empty();
            return Ok(Self::done(
                true,
                actions,
                0,
                noop,
                vec![("busy", Json::Bool(true))],
            ));
        }
        if cfg.drain {
            // "bitir, yeni başlatma": koşan iş sürdü (iptal edilmez), yenisi açılmaz
            let noop = actions.is_empty();
            return Ok(Self::done(
                true,
                actions,
                0,
                noop,
                vec![("draining", Json::Bool(true))],
            ));
        }
        let mut hist = self.store.load_history().map_err(|e| e.to_string())?;
        let last = hist
            .get("pairs")
            .and_then(Json::as_object)
            .map(|p| {
                p.values()
                    .filter_map(Json::as_object)
                    .map(|r| py::num(r.get("started_at")))
                    .fold(None, |a: Option<f64>, b| match a {
                        Some(x) if b > x => Some(b),
                        Some(x) => Some(x),
                        None => Some(b),
                    })
            })
            .unwrap_or(None)
            .unwrap_or(0.0);
        let gap = (cfg.review_min_gap_minutes.max(0) * 60) as f64;
        if last != 0.0 && t - last < gap {
            let noop = actions.is_empty();
            return Ok(Self::done(
                true,
                actions,
                0,
                noop,
                vec![("waiting", Json::Int((gap - (t - last)) as i64))],
            ));
        }
        let mut targets = self.current_targets(cfg);
        match self.refresh_agy_blocks(&targets, t) {
            Ok(c) if !c.is_empty() => {
                hist = self.store.load_history().map_err(|e| e.to_string())?;
            }
            Ok(_) => {}
            Err(e) => self.log_err("review_agy_usage_failed", &e),
        }
        match self.refresh_copilot_blocks(cfg, &targets, t) {
            Ok(c) if !c.is_empty() => {
                hist = self.store.load_history().map_err(|e| e.to_string())?;
            }
            Ok(_) => {}
            Err(e) => self.log_err("review_copilot_usage_failed", &e),
        }
        if claude_is_subscription(&cfg.run.review) && self.host.quota_blocking() {
            // abonelik kotası: bekçi drain/shutdown/stop dedi; Max'ten giden claude hedefleri başlamaz
            targets.retain(|x| x.mode != "claude");
        }
        if verify_provider(&cfg.verify) == "evren" && self.run.self_verify_running() {
            // Evren hep TEK iş: Evren doğrulaması sürerken Evren review'ı başlatma; öteki modlar koşar
            targets.retain(|x| x.mode != "evren");
        }
        if !slot_cfg.claude_open {
            // Karar 1: açık `claude=N` yoksa claude 0 yuva (bilinçli fark, modül belgesi)
            targets.retain(|x| x.mode != "claude");
        }
        let no_targets = |actions: Vec<Json>| {
            let noop = actions.is_empty();
            Self::done(
                true,
                actions,
                0,
                noop,
                vec![("reason", "no targets".into())],
            )
        };
        if targets.is_empty() {
            return Ok(no_targets(actions));
        }
        let hist_json = Json::Object(hist);
        if !slot_cfg.slots.is_empty() {
            return self.tick_slots(cfg, &pool, &hist_json, targets, &slot_cfg, t, gap, actions);
        }
        let targets = self.anthropic_filter(cfg, targets, Some(&hist_json)); // TBD#429: tek yuvalı turda da bütçe/deneme kapısı
        if targets.is_empty() {
            return Ok(no_targets(actions));
        }
        let mut skip: Vec<String> = self.backlog_skip(cfg, &pool);
        // `review_anthropic_projects` dışındaki proje anthropic hedefiyle koşmaz (öteki modlar sürer)
        let mut skip_pairs: Vec<String> = Vec::new();
        for pr in Self::anthropic_excluded(cfg, &pool) {
            for x in targets.iter().filter(|x| x.mode == "anthropic") {
                skip_pairs.push(pair_key(&pr, x));
            }
        }
        let window = window_seconds(Some(&cfg.review_window_hours));
        let head_of = |p: &str| self.head_of(p);
        let (proj, target, cwd) = loop {
            let nxt = next_review(
                &pool,
                &hist_json,
                &targets,
                t,
                &PlanOpts {
                    busy_projects: &skip,
                    window,
                    head_of: Some(&head_of),
                    skip_pairs: &skip_pairs,
                },
            )
            .map_err(|e| e.to_string())?;
            let Some((proj, target)) = nxt else {
                let noop = actions.is_empty();
                return Ok(Self::done(true, actions, 0, noop, vec![]));
            };
            let (state, cwd) = self.ready_project(&proj, &target, t, &mut actions);
            match state {
                Ready::Ok => break (proj, target, cwd),
                // uzak proje + evren dışı hedef: yalnız bu çift elenir, evren hedefi sürer
                Ready::Mode => skip_pairs.push(pair_key(&proj, &target)),
                // klasörü bulunamayan / yerel kopyası hazırlanamayan proje bu turda atlanır
                Ready::Proj => skip.push(proj),
            }
        };
        let res = self.run.start(cfg, &proj, &target, &cwd);
        if res.ok {
            actions.push(obj(vec![
                ("kind", "review_start".into()),
                ("project", proj.as_str().into()),
                ("target", target.key().as_str().into()),
            ]));
            return Ok(Self::done(true, actions, 1, false, vec![]));
        }
        actions.push(obj(vec![
            ("kind", "review_failed".into()),
            ("project", proj.as_str().into()),
            ("target", target.key().as_str().into()),
            ("error", opt_str(&res.error)),
        ]));
        Ok(Self::done(
            false,
            actions,
            0,
            false,
            vec![("error", opt_str(&res.error))],
        ))
    }

    /// `_tick_slots`: yuva kipi (`review_slots`): her modda boş yuva kadar koşu, modlar arası sırayla birer birer. Aynı proje iki
    /// koşuda olmaz. 0 yuvalı modun hedefi seçilmez. `review_min_gap_minutes` > 0 ise tick başına en çok 1 başlatma.
    #[allow(clippy::too_many_arguments)]
    fn tick_slots(
        &self,
        cfg: &TickCfg,
        pool: &Json,
        hist: &Json,
        targets: Vec<ReviewTarget>,
        slot_cfg: &SlotConfig,
        t: f64,
        gap: f64,
        mut actions: Vec<Json>,
    ) -> Result<TickOut, String> {
        let busy = self.run.busy_keys();
        let targets = self.anthropic_filter(cfg, targets, Some(hist));
        let mut free: HashMap<&str, i64> = HashMap::new();
        for m in MODES {
            let cap = if m == "claude" && !slot_cfg.claude_open {
                0
            } else {
                slot_cfg.cap(m) as i64
            };
            let used = busy.iter().filter(|k| key_mode(k) == m).count() as i64;
            free.insert(m, cap - used);
        }
        let mut busy_proj: BTreeSet<String> =
            busy.iter().map(|k| project_of(k).to_string()).collect();
        let by_mode: HashMap<&str, Vec<ReviewTarget>> = MODES
            .iter()
            .map(|m| {
                (
                    *m,
                    targets.iter().filter(|x| x.mode == *m).cloned().collect(),
                )
            })
            .collect();
        let mut skip_mode: HashMap<&str, Vec<String>> =
            MODES.iter().map(|m| (*m, Vec::new())).collect();
        // bu turda hazırlanamayan + açık review birikimi eşiği aşan projeler (tüm modlarda atlanır)
        let mut bad: Vec<String> = self.backlog_skip(cfg, pool);
        let mut live: Vec<&str> = MODES
            .iter()
            .copied()
            .filter(|m| !by_mode[m].is_empty() && free[m] > 0)
            .collect();
        let (mut started, mut errors): (i64, Vec<Option<String>>) = (0, Vec::new());
        let window = window_seconds(Some(&cfg.review_window_hours));
        let head_of = |p: &str| self.head_of(p);
        while !live.is_empty() {
            for mode in live.clone() {
                if started > 0 && gap != 0.0 {
                    live.clear();
                    break;
                }
                let mut busy_projects: Vec<String> = busy_proj.iter().cloned().collect();
                busy_projects.extend(bad.iter().cloned());
                busy_projects.extend(skip_mode[mode].iter().cloned());
                if mode == "anthropic" {
                    busy_projects.extend(Self::anthropic_excluded(cfg, pool));
                }
                let nxt = next_review(
                    pool,
                    hist,
                    &by_mode[mode],
                    t,
                    &PlanOpts {
                        busy_projects: &busy_projects,
                        window,
                        head_of: Some(&head_of),
                        skip_pairs: &[],
                    },
                )
                .map_err(|e| e.to_string())?;
                let Some((proj, target)) = nxt else {
                    live.retain(|m| *m != mode);
                    continue;
                };
                let (state, cwd) = self.ready_project(&proj, &target, t, &mut actions);
                if state != Ready::Ok {
                    if state == Ready::Mode {
                        if let Some(v) = skip_mode.get_mut(mode) {
                            v.push(proj);
                        }
                    } else {
                        bad.push(proj);
                    }
                    continue;
                }
                let res = self.run.start(cfg, &proj, &target, &cwd);
                if res.ok {
                    actions.push(obj(vec![
                        ("kind", "review_start".into()),
                        ("project", proj.as_str().into()),
                        ("target", target.key().as_str().into()),
                    ]));
                    started += 1;
                    if let Some(f) = free.get_mut(mode) {
                        *f -= 1;
                    }
                    busy_proj.insert(proj);
                    if free[mode] <= 0 {
                        live.retain(|m| *m != mode);
                    }
                } else {
                    actions.push(obj(vec![
                        ("kind", "review_failed".into()),
                        ("project", proj.as_str().into()),
                        ("target", target.key().as_str().into()),
                        ("error", opt_str(&res.error)),
                    ]));
                    errors.push(res.error);
                    if let Some(v) = skip_mode.get_mut(mode) {
                        v.push(proj);
                    }
                }
            }
        }
        let mut extra = Vec::new();
        if let Some(e) = errors.first() {
            extra.push(("error", opt_str(e)));
        }
        let noop = actions.is_empty();
        Ok(Self::done(
            errors.is_empty() || started > 0,
            actions,
            started,
            noop,
            extra,
        ))
    }
}

fn allow_list(spec: &str) -> Vec<String> {
    spec.split(',')
        .map(|x| py::strip(x).to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// `usage_state` kaydı kullanılabilir mi: var, `available` ve bayat değil.
fn usable(rec: &Json) -> bool {
    py::truthy(Some(rec)) && py::truthy(rec.get("available")) && !py::truthy(rec.get("stale"))
}
