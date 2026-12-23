//! `HttpHost` + `ReviewFront` gerçek uygulamaları (docs/rs-c9.md bağlama listesi 1-2, dilim 3b).
//!
//! [`WireHttpHost`]: kimlik başına bir `Reviewer` (`ReviewStore` + `Runner` + `RunnerOps` + `Tick` + `Side` + `RemoteOps` +
//! `WireSettings`) KURAR ve önbelleğe alır (bellek durumu, yuvalar ve işler süreç boyunca aynı nesnede kalır); `HttpCfg`/`TickCfg`
//! her çağrıda `steward_config(sid)`ten yeniden okunur (panelden değişen ayar bir sonraki çağrıda geçerli, Python ile aynı).
//! [`WireFront`]: `Http` + `RemoteOps::export_findings` (yalnız UZAK proje; yerel proje `Local`, ep-steward kolu işler).
//!
//! TEK SÜREÇ şartı (docs/rs-c9.md D8 notu 5): koşucu uçları ile reviewer tick'i aynı süreçte olmalı; bu nesne tick'i de verir
//! (`WireHttpHost::reviewer`).
use crate::verdict::WireVerdictReader;
use crate::{StewardOwnership, StewardQuestions, WireCore, WireSettings, WireTickHost};
use cops_ep_steward::post::{export_findings_local, AutoRules};
use cops_review_core::store::{ReviewPaths, ReviewStore};
use cops_review_core::targets::ReviewConfig;
use cops_review_run::env::{RealPaths, RealReviewEnv, ReviewSettings};
use cops_review_run::front::{ExportOutcome, ReviewFront};
use cops_review_run::gitrun::{Exec, RealExec};
use cops_review_run::guards;
use cops_review_run::http::{Http, HttpCfg, HttpHost, Reviewer};
use cops_review_run::job::BudgetCfg;
use cops_review_run::remote::export::ExportCfg;
use cops_review_run::remote::ops::{RemoteOps, RemoteQuestion};
use cops_review_run::remote::RemoteReviewIo;
use cops_review_run::runner::{RunCfg, Runner};
use cops_review_run::side::{self, Side, SideCfg, SideHost, VerdictReader};
use cops_review_run::slots::SlotTable;
use cops_review_run::tick::{RunnerOps, Tick, TickCfg, TickHost};
use cops_review_run::verify::VerifyCfg;
use cops_state::json::{Json, Map};
use cops_state::StateDocs;
use cops_steward_core::types::Config;
use cops_steward_engine::ntfy;
use cops_steward_engine::reader::Reader;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

/// `steward.Config` -> tick'in okuduğu alanlar (`web_review._tick_cfg` karşılığı; her alan aynı adlı ayar).
pub fn tick_cfg(sid: &str, c: &Config) -> TickCfg {
    TickCfg {
        sid: sid.to_string(),
        enabled: c.enabled,
        drain: c.drain,
        lang: c.lang.clone(),
        review_min_gap_minutes: c.review_min_gap_minutes,
        review_window_hours: Json::Int(c.review_window_hours),
        review_backlog_max: c.review_backlog_max,
        review_anthropic_projects: c.review_anthropic_projects.clone(),
        review_anthropic_budget_usd: c.review_anthropic_budget_usd,
        review_copilot_stop_pct: c.review_copilot_stop_pct as f64,
        verify: VerifyCfg {
            review_verify_provider: c.review_verify_provider.clone(),
            review_verify_model: c.review_verify_model.clone(),
            review_claude_effort: c.review_claude_effort.clone(),
            review_codex_effort: c.review_codex_effort.clone(),
            review_agy_allow: c.review_agy_allow.clone(),
            review_agy_jail: c.review_agy_jail,
            review_codex_models: c.review_codex_models.clone(),
            review_evren_models: c.review_evren_models.clone(),
            review_agy_models: c.review_agy_models.clone(),
        },
        run: RunCfg {
            review: ReviewConfig {
                review_agy_models: c.review_agy_models.clone(),
                review_evren_models: c.review_evren_models.clone(),
                review_claude_models: c.review_claude_models.clone(),
                review_codex_models: c.review_codex_models.clone(),
                review_copilot_models: c.review_copilot_models.clone(),
                review_anthropic_models: c.review_anthropic_models.clone(),
                review_excluded: c.review_excluded.clone(),
                review_claude_auth: c.review_claude_auth.clone(),
                review_claude_effort: c.review_claude_effort.clone(),
                review_codex_effort: c.review_codex_effort.clone(),
                review_copilot_effort: c.review_copilot_effort.clone(),
            },
            budget: BudgetCfg {
                review_max_context_kib: c.review_max_context_kib,
                review_max_read_kib: c.review_max_read_kib,
                review_evren_script: c.review_evren_script.clone(),
                review_max_compactions: c.review_max_compactions,
                review_max_tool_calls: c.review_max_tool_calls,
                review_max_wall_secs: Some(c.review_max_wall_secs),
                review_request_timeout_secs: Some(c.review_request_timeout_secs),
                review_timeout_minutes: c.review_timeout_minutes as f64,
                review_max_output_tokens: Some(c.review_max_output_tokens),
                review_evren_effort: c.review_evren_effort.clone(),
            },
            review_agy_allow: c.review_agy_allow.clone(),
            review_agy_jail: c.review_agy_jail,
            review_slots: c.review_slots.clone(),
            review_evren_autoscale: c.review_evren_autoscale.clone(),
        },
        side: SideCfg {
            review_auto_approve: c.review_auto_approve,
            review_before_tbd_dir: c.review_before_tbd_dir.clone(),
            review_store_dir: c.review_store_dir.clone(),
            review_store_commit: c.review_store_commit,
            review_store_git_dir: c.review_store_git_dir.clone(),
            review_auto_export: c.review_auto_export,
        },
    }
}

/// `HttpHost`un HTTP'ye özgü ayarı (`HttpCfg`): [`tick_cfg`] + rol/doğrulama kipi/süreler.
pub fn http_cfg(sid: &str, c: &Config) -> HttpCfg {
    HttpCfg {
        tick: tick_cfg(sid, c),
        role: c.role.clone(),
        auto_verify: c.review_auto_verify,
        verify_mode: c.review_verify_mode.clone(),
        timeout_minutes: Json::Int(c.review_timeout_minutes),
        min_gap_minutes: Json::Int(c.review_min_gap_minutes),
    }
}

/// `Side`ın dış dünyası. `notify_phone` ve yerel dışa aktarım BAĞLI DEĞİL (aşağıdaki TODO).
struct WireSideHost {
    dir: std::path::PathBuf,
    exec: RealExec,
    sender: NtfySender,
    verdicts: Option<Arc<dyn VerdictReader>>,
    local_export: Option<LocalExport>,
    /// Gerçek yerel dışa aktarım için (kanca yoksa): durum belgeleri (dual/db uyumlu), reviewer kimliği, süreç taraması.
    docs: Arc<StateDocs>,
    sid: String,
    scan: cops_procscan::Config,
}

/// Yerel dışa aktarım kancası (`web_review.export_findings`, `by="auto"` dahil): `(proje, dosya, now, by, durumlar)`.
/// Varsayılan YOK: `by="auto"` kuralları (`export_sensitive`, `_redacted_row(by)`) ep-steward'da (`by=""`) yok, geri alınamaz yazım.
pub type LocalExport =
    Arc<dyn Fn(&str, &str, f64, &str, &[&str]) -> Result<Json, String> + Send + Sync>;

/// Canlı filo klasörü kancası (`_project_cwd` ilk basamağı: `fleet_status`/`find_sessions`); boş dönüş = kayıt (`instances.json`) kullanılır.
pub type LiveCwdFn = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// ntfy gönderici: `true` = istek süreci başlatıldı. Varsayılan `cops_steward_engine::ntfy::send` (curl); testler sahte verir.
pub type NtfySender = Arc<dyn Fn(&ntfy::Post) -> bool + Send + Sync>;

impl SideHost for WireSideHost {
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>) {
        crate::log_event_at(&self.dir, root, event, fields);
    }

    /// `web_steward.notify_phone(text, title=...)`: ortak `ntfy_topic.txt`; topic yoksa/geçersizse `Ok(false)` (Python `False`).
    fn notify_phone(&self, text: &str, title: Option<&str>) -> Result<bool, String> {
        let Some(mut post) = ntfy::plan(&self.dir, "default", "", text, "") else {
            return Ok(false);
        };
        if let Some(t) = title.filter(|t| !t.is_empty()) {
            post.title = t.to_string();
        }
        Ok((self.sender)(&post))
    }

    /// `set_verdict_reader` okuyucusu (oturum kipi doğrulaması, C8: canlı oturum görünümü + son asistan metni gerekir); kurulmamışsa
    /// `None` = `process_verdicts` hiçbir şey yapmaz (Python `set_verdict_reader` kurulmamışken aynı).
    fn verdict_reader(&self) -> Option<&dyn VerdictReader> {
        self.verdicts.as_deref()
    }

    fn remote_projects(&self) -> Result<HashSet<String>, String> {
        let r = Reader::new(&self.dir);
        let s = r.settings()?;
        Ok(r.ownership_index(&s)?.hosts.into_keys().collect())
    }

    /// Yerel `export_findings(cfg, project, fname, now, by=, states=)`: kanca kuruluysa o; yoksa `cops-ep-steward` dışa aktarımı
    /// (`by="auto"` kuralları `side::export_sensitive`/`body_sensitive`). Python'a bırakılması gereken her belirsizlik (proje klasörü
    /// çözülemedi, maskeleme Python ile kanıtlanamadı) `Err` olur: tick `review_auto_export_failed` yazar, hiçbir şey yazılmaz.
    fn export_local(
        &self,
        project: &str,
        fname: &str,
        now: f64,
        by: &str,
        states: &[&str],
    ) -> Result<Json, String> {
        if let Some(f) = &self.local_export {
            return f(project, fname, now, by, states);
        }
        let mut clock =
            cops_ep_steward::posthook::clock_now().ok_or("clock unavailable".to_string())?;
        clock.now = now;
        clock.stamp =
            cops_state::pytime::local_isoformat_seconds(now).ok_or("bad time".to_string())?;
        let rules = AutoRules {
            export_sensitive: &|m: &cops_state::json::Map| side::export_sensitive(m),
            body_sensitive: &|m: &cops_state::json::Map| side::body_sensitive(m),
        };
        export_findings_local(
            &self.docs,
            &clock,
            &self.sid,
            Some(&self.scan),
            project,
            fname,
            states,
            by,
            Some(&rules),
        )
        .ok_or_else(|| {
            "export deferred (project folder unresolved or redaction not provable)".to_string()
        })
    }

    fn mask_chat(&self, text: &str) -> Option<String> {
        side::mask(text)
    }

    fn exec(&self) -> &dyn Exec {
        &self.exec
    }
}

/// Bir kimliğin kalıcı çalışma nesneleri.
struct Parts {
    store: Arc<ReviewStore>,
    runner: Arc<Runner>,
    run_ops: Arc<RunnerOps>,
    tick: Arc<Tick>,
    side: Arc<Side>,
    ops: Arc<RemoteOps>,
}

/// Bildirici fabrikası: kimlik başına `StewardQuestions::with_notifier` için.
pub type SharedNotifier = Arc<dyn Fn(&str, &RemoteQuestion) + Send + Sync>;

pub struct WireHttpHost {
    core: Arc<WireCore>,
    docs: Arc<StateDocs>,
    io: Arc<dyn RemoteReviewIo>,
    paths: RealPaths,
    notifier: Option<SharedNotifier>,
    /// Süreç geneli tek yuva tablosu (Python `_ACTIVE`): her kimliğin `Runner`ı AYNI tabloyu paylaşır.
    slots: Arc<SlotTable>,
    sender: NtfySender,
    verdicts: Option<Arc<dyn VerdictReader>>,
    local_export: Option<LocalExport>,
    live_cwd: Option<LiveCwdFn>,
    ext: Json,
    parts: Mutex<HashMap<String, Arc<Parts>>>,
}

impl WireHttpHost {
    /// `docs` = durum belgeleri (dual/db kipine uyar); `io` = uzak host G/Ç ([`RemoteReviewIo`]); `paths` = HOME + ucli anahtar
    /// dosyası (`RealReviewEnv`).
    pub fn new(
        core: Arc<WireCore>,
        docs: Arc<StateDocs>,
        io: Arc<dyn RemoteReviewIo>,
        paths: RealPaths,
    ) -> WireHttpHost {
        WireHttpHost {
            core,
            docs,
            io,
            paths,
            notifier: None,
            slots: Arc::new(SlotTable::new()),
            sender: Arc::new(ntfy::send),
            verdicts: None,
            local_export: None,
            live_cwd: None,
            ext: Json::Null,
            parts: Mutex::new(HashMap::new()),
        }
    }

    /// Uzak host seçim sorusunun bildirimi (ntfy vb.).
    /// ntfy göndericisini değiştirir (testler gerçek bildirim ATMAZ).
    pub fn with_ntfy_sender(mut self, s: NtfySender) -> WireHttpHost {
        self.sender = s;
        self
    }

    /// Oturum kipi doğrulama okuyucusu (`_review_verdict_reader`: sahibin TEK çalışan oturumunun son asistan metni).
    pub fn with_verdict_reader(mut self, r: Arc<dyn VerdictReader>) -> WireHttpHost {
        self.verdicts = Some(r);
        self
    }

    /// Canlı filo klasörü kancası ([`LiveCwdFn`]) `WireTickHost::with_live_cwd`e iletilir.
    pub fn with_live_cwd(mut self, f: LiveCwdFn) -> WireHttpHost {
        self.live_cwd = Some(f);
        self
    }

    /// Yerel dışa aktarım kancası ([`LocalExport`]).
    pub fn with_local_export(mut self, f: LocalExport) -> WireHttpHost {
        self.local_export = Some(f);
        self
    }

    pub fn with_notifier(mut self, n: SharedNotifier) -> WireHttpHost {
        self.notifier = Some(n);
        self
    }

    /// `extensions.status()` yanıtı (copsd-ent eklenti durumu); verilmezse `not_loaded` + kayıtlı mercekler.
    pub fn with_ext_status(mut self, status: Json) -> WireHttpHost {
        self.ext = status;
        self
    }

    fn dir(&self) -> &Path {
        self.core.dir()
    }

    fn reader_cfg(&self, sid: &str) -> Option<Config> {
        let r = Reader::new(self.dir());
        let s = r.settings().ok()?;
        r.config(&s, sid).ok()
    }

    fn parts(&self, sid: &str) -> Option<Arc<Parts>> {
        let mut g = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(p) = g.get(sid) {
            return Some(p.clone());
        }
        let p = Arc::new(self.build(sid)?);
        g.insert(sid.to_string(), p.clone());
        Some(p)
    }

    fn build(&self, sid: &str) -> Option<Parts> {
        let dir = self.dir().to_path_buf();
        let store = Arc::new(ReviewStore::new(
            self.docs.clone(),
            ReviewPaths::for_sid(&dir, sid).ok()?,
        ));
        // Her kimliğin kendi `WireSettings`i: `bind_remote` TEK `RemoteOps` bağlar (settings.rs modül belgesi).
        let settings = Arc::new(WireSettings::new(self.core.clone()));
        let env = RealReviewEnv::new(
            settings.clone() as Arc<dyn ReviewSettings>,
            self.paths.clone(),
        );
        let runner = Runner::with_slots(Arc::new(env), store.clone(), sid, self.slots.clone());
        let mut q = StewardQuestions::new(&dir);
        if let Some(n) = self.notifier.clone() {
            q = q.with_notifier(Box::new(move |s, qq| n(s, qq)));
        }
        let ops = Arc::new(RemoteOps::new(
            Arc::new(StewardOwnership::new(&dir)),
            Arc::new(q),
            self.io.clone(),
            runner.clone(),
        ));
        if !settings.bind_remote(&ops) {
            return None;
        }
        let run_ops = Arc::new(RunnerOps::new(runner.clone()));
        let side = Arc::new(Side::new(
            store.clone(),
            self.docs.clone(),
            Arc::new(WireSideHost {
                dir: dir.clone(),
                exec: RealExec::from_process_env(),
                sender: self.sender.clone(),
                verdicts: self
                    .verdicts
                    .clone()
                    .or_else(|| Some(Arc::new(WireVerdictReader::new(self.core.clone())))),
                local_export: self.local_export.clone(),
                docs: self.docs.clone(),
                sid: sid.to_string(),
                scan: cops_procscan::Config::for_dirs(std::path::Path::new(&self.paths.home), &dir),
            }),
        ));
        let mut th = WireTickHost::new(self.core.clone(), ops.clone(), sid);
        if let Some(f) = self.live_cwd.clone() {
            th = th.with_live_cwd(Box::new(move |n| f(n)));
        }
        let host: Arc<dyn TickHost> = Arc::new(th);
        let tick = Arc::new(Tick::new(
            store.clone(),
            host,
            run_ops.clone(),
            side.clone(),
        ));
        Some(Parts {
            store,
            runner,
            run_ops,
            tick,
            side,
            ops,
        })
    }

    /// reviewer tick'inin kendisi (gömen ikili zamanlayıcıya bağlar; HTTP yüzüyle AYNI nesne).
    pub fn tick(&self, sid: &str) -> Option<Arc<Tick>> {
        self.parts(sid).map(|p| p.tick.clone())
    }

    /// Kimliğin `Runner`ı (yuva tablosu tüm kimliklerde ortak, bkz. [`Runner::with_slots`]).
    pub fn runner(&self, sid: &str) -> Option<Arc<Runner>> {
        self.parts(sid).map(|p| p.runner.clone())
    }

    /// Kimliğin `RemoteOps`u (uzak kol işletim yüzü; arka plan iş parçacıkları `take_handles`).
    pub fn remote_ops(&self, sid: &str) -> Option<Arc<RemoteOps>> {
        self.parts(sid).map(|p| p.ops.clone())
    }

    /// Her reviewer kimliğinin `RunnerOps`u (testte `take_handles`).
    pub fn runner_ops(&self, sid: &str) -> Option<Arc<RunnerOps>> {
        self.parts(sid).map(|p| p.run_ops.clone())
    }

    /// Ana kimlik hariç RemoteOps: sahiplik/where yüzü kimlikten bağımsız; ilk reviewer'ınkini ya da yoksa `None`.
    fn any_ops(&self) -> Option<Arc<RemoteOps>> {
        self.reviewer_ids()
            .into_iter()
            .find_map(|sid| self.remote_ops(&sid))
    }
}

impl HttpHost for WireHttpHost {
    fn steward_ids(&self) -> Vec<String> {
        let r = Reader::new(self.dir());
        r.settings()
            .map(|s| s.steward_ids())
            .unwrap_or_else(|_| vec!["default".into()])
    }

    fn reviewer_ids(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .steward_ids()
            .into_iter()
            .filter(|s| s != "default" && self.role(s) == "reviewer")
            .collect();
        v.sort();
        v
    }

    fn role(&self, sid: &str) -> String {
        self.reader_cfg(sid).map(|c| c.role).unwrap_or_default()
    }

    fn reviewer(&self, sid: &str) -> Option<Reviewer> {
        let c = self.reader_cfg(sid)?;
        let p = self.parts(sid)?;
        Some(Reviewer {
            cfg: http_cfg(sid, &c),
            store: p.store.clone(),
            tick: p.tick.clone(),
            run: p.run_ops.clone(),
            http_run: p.run_ops.clone(),
        })
    }

    /// `remote_where_rows()`: `[{project, host, where, local_path}]` ada göre; hata = boş.
    fn remote_where_rows(&self) -> Json {
        let own = StewardOwnership::new(self.dir());
        let rows = cops_review_run::remote::ops::remote_projects(&own, None)
            .into_iter()
            .map(|(name, (_sid, p))| {
                let wh = if p.review_where.is_empty() {
                    "ask".to_string()
                } else {
                    p.review_where.clone()
                };
                let mut m = Map::new();
                m.insert("project".into(), name.as_str().into());
                m.insert("host".into(), p.host.as_str().into());
                m.insert("where".into(), wh.as_str().into());
                m.insert("local_path".into(), p.local_path.as_str().into());
                Json::Object(m)
            })
            .collect();
        Json::Array(rows)
    }

    fn ext_status(&self) -> Json {
        if !matches!(self.ext, Json::Null) {
            return self.ext.clone();
        }
        let mut m = Map::new();
        m.insert("status".into(), "not_loaded".into());
        m.insert("detail".into(), "".into());
        m.insert("lenses".into(), Json::Array(Vec::new()));
        m.insert("package".into(), "claudeops_enterprise".into());
        m.insert("core_api".into(), Json::Int(1));
        Json::Object(m)
    }

    fn lenses(&self) -> Vec<String> {
        self.core
            .lenses()
            .lenses()
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    fn manual_export_needed(&self, sid: &str) -> Json {
        match self.parts(sid) {
            Some(p) => Json::Array(p.side.manual_export_needed()),
            None => Json::Array(Vec::new()),
        }
    }

    fn remote_block_reason(&self, project: &str) -> String {
        self.any_ops()
            .map(|o| o.remote_block_reason(project, None))
            .unwrap_or_default()
    }

    fn owned(&self, project: &str) -> bool {
        use cops_review_run::remote::ops::RemoteOwnership;
        StewardOwnership::new(self.dir())
            .index()
            .owners
            .contains_key(project)
    }

    fn project_host(&self, project: &str) -> String {
        use cops_review_run::remote::ops::RemoteOwnership;
        StewardOwnership::new(self.dir())
            .index()
            .hosts
            .get(project)
            .cloned()
            .unwrap_or_default()
    }

    fn remote_denied(&self, project: &str, rhost: &str) -> Option<Json> {
        self.any_ops()?.http_remote_denied(project, rhost)
    }

    fn remote_verify(&self, sid: &str, project: &str, rhost: &str, rows: &[Map]) -> Option<Json> {
        self.remote_ops(sid)?
            .http_remote_verify(sid, project, rhost, rows)
    }
}

/// `review/export` gövdesinden `(dosya, durumlar, only, not)` (`cops-ep-steward` `post/export.rs kind_of` ile aynı tablo).
fn kind_of(
    kind: &str,
) -> Option<(
    &'static str,
    &'static [&'static str],
    Option<bool>,
    &'static str,
)> {
    const UNVERIFIED: &[&str] = &["new", "unclear"];
    const APPROVED: &[&str] = &["approved"];
    match kind {
        "rtodo" => Some(("RTODO.md", UNVERIFIED, Some(false), "doğrulanmamış")),
        "rtbd" => Some(("RTBD.md", UNVERIFIED, Some(true), "doğrulanmamış")),
        "todo" => Some(("TODO.md", APPROVED, None, "")),
        "tbd" => Some(("TOBEDECIDED.md", APPROVED, None, "")),
        _ => None,
    }
}

pub struct WireFront {
    host: Arc<WireHttpHost>,
    http: Http,
}

impl std::fmt::Debug for WireFront {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WireFront")
    }
}

impl WireFront {
    pub fn new(host: Arc<WireHttpHost>) -> WireFront {
        WireFront {
            http: Http::new(host.clone()),
            host,
        }
    }

    pub fn host(&self) -> &Arc<WireHttpHost> {
        &self.host
    }
}

impl ReviewFront for WireFront {
    fn get(&self, path: &str, qs: &[(String, String)]) -> Option<Json> {
        self.http.get(path, qs)
    }

    fn post(&self, path: &str, body: &Json, qs: &[(String, String)]) -> Option<Json> {
        self.http.post(path, body, qs)
    }

    /// Yalnız UZAK proje (`RemoteOps::export_findings`); geçersiz kimlik/rol/tür/proje, brain ve hatalı gövde Python'a ya da
    /// yerel kola bırakılır (Python hata iletisini kendisi üretir).
    fn export(&self, body: &Json, qs: &[(String, String)]) -> ExportOutcome {
        let Json::Object(data) = body else {
            return ExportOutcome::Python;
        };
        let s = |k: &str| -> String {
            data.get(k)
                .and_then(Json::as_str)
                .map(|v| v.trim().to_string())
                .unwrap_or_default()
        };
        if s("actor") == "brain" {
            return ExportOutcome::Python;
        }
        let sid = {
            let b = s("steward");
            if b.is_empty() {
                qs.iter()
                    .find(|(k, _)| k == "steward")
                    .map(|(_, v)| v.trim().to_string())
                    .unwrap_or_default()
            } else {
                b
            }
        };
        if sid.is_empty()
            || sid == "default"
            || !self.host.steward_ids().contains(&sid)
            || self.host.role(&sid) != "reviewer"
        {
            return ExportOutcome::Python;
        }
        let kind = {
            let k = s("kind");
            if k.is_empty() {
                "todo".to_string()
            } else {
                k
            }
        };
        let Some((fname, states, only, note)) = kind_of(&kind) else {
            return ExportOutcome::Python;
        };
        let (Some(p), Some(c)) = (self.host.parts(&sid), self.host.reader_cfg(&sid)) else {
            return ExportOutcome::Python;
        };
        let cfg = ExportCfg {
            sid: sid.clone(),
            lang: c.lang.clone(),
        };
        let pred = move |v: &Map| cops_review_core::export::is_decision(v) == only.unwrap_or(false);
        let only_fn: Option<&dyn Fn(&Map) -> bool> = only.map(|_| &pred as &dyn Fn(&Map) -> bool);
        use cops_review_run::remote::export::ExportFlow;
        match p.ops.export_findings(
            &p.store,
            &cfg,
            &s("project"),
            fname,
            crate::tickhost::wall_now(),
            "",
            states,
            only_fn,
            note,
        ) {
            ExportFlow::Done(j) => ExportOutcome::Done(j),
            ExportFlow::Local => ExportOutcome::Local,
            ExportFlow::Python => ExportOutcome::Python,
        }
    }

    /// `guards::open_runs`: her reviewer kimliğinin koşucusu + diski + uzak oturumlar. Okunamayan kimlik = açık say (güvenli yön).
    fn open_runs(&self) -> bool {
        let ids = self.host.reviewer_ids();
        for sid in ids {
            let Some(p) = self.host.parts(&sid) else {
                return true;
            };
            if !guards::open_runs(Some(&p.runner), &p.store, &*p.ops).is_empty() {
                return true;
            }
        }
        false
    }
}

#[allow(dead_code)]
fn _assert_sync() {
    fn s<T: Send + Sync>() {}
    s::<WireHttpHost>();
    s::<WireFront>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use cops_state::{Backend, StateDir};
    use std::sync::Mutex;

    fn side(dir: &std::path::Path, sent: Arc<Mutex<Vec<ntfy::Post>>>, ok: bool) -> WireSideHost {
        WireSideHost {
            dir: dir.to_path_buf(),
            exec: RealExec::from_process_env(),
            sender: Arc::new(move |p| {
                sent.lock().unwrap().push(p.clone());
                ok
            }),
            verdicts: None,
            local_export: None,
            docs: Arc::new(StateDocs::isolated(
                StateDir::at(dir),
                Some(Backend::Files),
                "",
            )),
            sid: "rev".into(),
            scan: cops_procscan::Config::for_dirs(dir, dir),
        }
    }

    #[test]
    fn notify_phone_uses_shared_topic_and_title_never_sends_without_topic() {
        let d = tempfile::tempdir().unwrap();
        let sent: Arc<Mutex<Vec<ntfy::Post>>> = Arc::default();
        let h = side(d.path(), sent.clone(), true);
        // topic yok: gönderilmez, Python `False`
        assert_eq!(h.notify_phone("x", Some("T")), Ok(false));
        assert!(sent.lock().unwrap().is_empty());
        // geçersiz topic (boşluk/denetim): gönderilmez
        std::fs::write(d.path().join("ntfy_topic.txt"), "bad topic\n").unwrap();
        assert_eq!(h.notify_phone("x", None), Ok(false));
        assert!(sent.lock().unwrap().is_empty());
        std::fs::write(d.path().join("ntfy_topic.txt"), "tp-1\n").unwrap();
        assert_eq!(
            h.notify_phone("gövde", Some("claudeops reviewer")),
            Ok(true)
        );
        assert_eq!(h.notify_phone("b2", None), Ok(true));
        let s = sent.lock().unwrap();
        assert_eq!(s[0].url, "https://ntfy.sh/tp-1");
        assert_eq!(
            (s[0].title.as_str(), s[0].body.as_str()),
            ("claudeops reviewer", "gövde")
        );
        assert_eq!(s[1].title, "claudeops degnekci");
        drop(s);
        // gönderici başarısız: Ok(false)
        let h2 = side(d.path(), Arc::default(), false);
        assert_eq!(h2.notify_phone("x", None), Ok(false));
    }

    #[test]
    fn local_export_and_verdict_hooks_default_off_and_forward_when_set() {
        let d = tempfile::tempdir().unwrap();
        let mut h = side(d.path(), Arc::default(), true);
        assert!(h.verdict_reader().is_none());
        // gerçek yol (kanca yok): bilinmeyen proje klasörü = Python gibi `ok:false`, diske yazmaz
        let r = h
            .export_local("p", "TODO.md", 1.0, "auto", &["approved"])
            .unwrap();
        assert_eq!(r.get("ok").and_then(Json::as_bool), Some(false), "{r:?}");
        h.local_export = Some(Arc::new(|p, f, _n, by, st| {
            Ok(Json::parse(&format!(
                r#"{{"p":"{p}","f":"{f}","by":"{by}","n":{}}}"#,
                st.len()
            ))
            .unwrap())
        }));
        let r = h
            .export_local("p", "TODO.md", 1.0, "auto", &["approved"])
            .unwrap();
        assert_eq!(
            r.to_compact().replace(": ", ":").replace(", ", ","),
            r#"{"p":"p","f":"TODO.md","by":"auto","n":1}"#
        );
        struct V;
        impl VerdictReader for V {
            fn read(&self, project: &str) -> Option<(String, String)> {
                Some((
                    format!("{project}20261215"),
                    "STEWARD-REVIEW-VERDICT".into(),
                ))
            }
        }
        h.verdicts = Some(Arc::new(V));
        assert_eq!(
            h.verdict_reader().unwrap().read("p"),
            Some(("p20261215".into(), "STEWARD-REVIEW-VERDICT".into()))
        );
    }

    fn git(dir: &std::path::Path, args: &[&str]) {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_COMMITTER_DATE", "2023-01-01T00:00:00Z")
            .env("GIT_AUTHOR_DATE", "2023-01-01T00:00:00Z")
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }

    /// GERÇEK yerel dışa aktarım (kanca yok), YALNIZ geçici dizinde: otomatik yazımda gizli DEĞER atlanır, gövdede gizli desen
    /// gövdeyi çıkarır, `exported_by=auto`; ikinci çağrı çift yazmaz.
    #[test]
    fn real_auto_export_in_temp_dir_skips_secrets_and_strips_body() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let proj = root.join("proj/loc");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("a.py"), "def alpha():\n    pass\n").unwrap();
        git(&proj, &["init", "-q"]);
        git(&proj, &["add", "-A"]);
        git(&proj, &["commit", "-q", "-m", "x"]);
        let w = |rel: &str, body: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        w(
            "settings.json",
            r#"{"stewards": {"rev": {"role": "reviewer"}}}"#,
        );
        w("steward/projects.json", "{}");
        w(
            "instances.json",
            &format!(
                r#"{{"version":1,"instances":{{"loc":{{"cwd":"{}"}}}}}}"#,
                proj.display()
            ),
        );
        let rf = root.join("steward/stewards/rev/reviews/loc/ucli/m1/20261201_000000.md");
        w(
            "steward/stewards/rev/reviews/loc/ucli/m1/20261201_000000.md",
            "# rapor\n",
        );
        let row = |title: &str, body: &str| {
            format!(
                r#"{{"project":"loc","state":"approved","severity":"high","where":"a.py:1","title":"{title}","body":"{body}","review_file":"{}"}}"#,
                rf.display()
            )
        };
        w(
            "steward/stewards/rev/findings.json",
            &format!(
                r#"{{"F1":{},"F2":{},"F3":{}}}"#,
                row("`alpha` temiz", "token password: hunter2hunter2xyz burada"),
                row("`alpha` config password=hunter2hunter2xyz sizdi", "b"),
                row("`alpha` ucuncu", "duz govde")
            ),
        );
        let h = side(d.path(), Arc::default(), true);
        let r = h
            .export_local("loc", "TODO.md", 1_800_000_000.0, "auto", &["approved"])
            .unwrap();
        assert_eq!(r.get("ok").and_then(Json::as_bool), Some(true), "{r:?}");
        let todo = std::fs::read_to_string(proj.join("TODO.md")).unwrap();
        assert!(
            todo.contains("`alpha` temiz") && todo.contains("`alpha` ucuncu"),
            "{todo}"
        );
        assert!(!todo.contains("hunter2"), "gizli deger yazildi: {todo}");
        assert!(!todo.contains("burada"), "gizli gövde yazildi: {todo}");
        let f: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("steward/stewards/rev/findings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(f["F1"]["state"], "exported");
        assert_eq!(f["F1"]["exported_by"], "auto");
        assert_eq!(
            f["F2"]["state"], "approved",
            "gizli degerli bulgu atlanmali"
        );
        // ikinci çağrı: yalnız F2 kaldı ve o hâlâ atlanır
        let r2 = h
            .export_local("loc", "TODO.md", 1_800_000_001.0, "auto", &["approved"])
            .unwrap();
        assert_eq!(r2.get("ok").and_then(Json::as_bool), Some(false), "{r2:?}");
    }
}
