//! `HttpHost` + `ReviewFront` gerçek uygulamaları (docs/rs-c9.md bağlama listesi 1-2, dilim 3b).
//!
//! [`WireHttpHost`]: kimlik başına bir `Reviewer` (`ReviewStore` + `Runner` + `RunnerOps` + `Tick` + `Side` + `RemoteOps` +
//! `WireSettings`) KURAR ve önbelleğe alır (bellek durumu, yuvalar ve işler süreç boyunca aynı nesnede kalır); `HttpCfg`/`TickCfg`
//! her çağrıda `steward_config(sid)`ten yeniden okunur (panelden değişen ayar bir sonraki çağrıda geçerli, Python ile aynı).
//! [`WireFront`]: `Http` + `RemoteOps::export_findings` (yalnız UZAK proje; yerel proje `Local`, ep-steward kolu işler).
//!
//! TEK SÜREÇ şartı (docs/rs-c9.md D8 notu 5): koşucu uçları ile reviewer tick'i aynı süreçte olmalı; bu nesne tick'i de verir
//! (`WireHttpHost::reviewer`).
use crate::{StewardOwnership, StewardQuestions, WireCore, WireSettings, WireTickHost};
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
use cops_review_run::tick::{RunnerOps, Tick, TickCfg, TickHost};
use cops_review_run::verify::VerifyCfg;
use cops_state::json::{Json, Map};
use cops_state::StateDocs;
use cops_steward_core::types::Config;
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
}

impl SideHost for WireSideHost {
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>) {
        crate::log_event_at(&self.dir, root, event, fields);
    }

    // TODO(copsdev): `web_steward.notify_phone` (ntfy) bu crate'te yok: reviewer'ın otomatik bildirimi şimdilik gönderilmez
    // (`Ok(false)` = gönderilmedi; çağıranlar bunu zaten tolere eder). Canlıdan önce engine ntfy kancasına bağla.
    fn notify_phone(&self, _text: &str, _title: Option<&str>) -> Result<bool, String> {
        Ok(false)
    }

    // TODO(copsdev): oturum kipinde doğrulama (`review_verify_mode=session`) hâlâ Python/C8'de; okuyucu yok = `process_verdicts`
    // hiçbir şey yapmaz (Python `set_verdict_reader` kurulmamışken aynı).
    fn verdict_reader(&self) -> Option<&dyn VerdictReader> {
        None
    }

    fn remote_projects(&self) -> Result<HashSet<String>, String> {
        let r = Reader::new(&self.dir);
        let s = r.settings()?;
        Ok(r.ownership_index(&s)?.hosts.into_keys().collect())
    }

    // TODO(copsdev): yerel `export_findings` `cops-ep-steward`ta (wire ona bağımlı değil). `review_auto_export` açıkken tick her
    // seferinde bu hatayı günlüğe yazar ve dışa aktarmaz; elle `review/export` (ep-steward yerel kolu) çalışır.
    fn export_local(
        &self,
        _project: &str,
        _fname: &str,
        _now: f64,
        _by: &str,
        _states: &[&str],
    ) -> Result<Json, String> {
        Err("local export not wired in cops-review-wire (use review/export)".into())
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
            ext: Json::Null,
            parts: Mutex::new(HashMap::new()),
        }
    }

    /// Uzak host seçim sorusunun bildirimi (ntfy vb.).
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
        let runner = Runner::new(Arc::new(env), store.clone(), sid);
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
            }),
        ));
        let host: Arc<dyn TickHost> =
            Arc::new(WireTickHost::new(self.core.clone(), ops.clone(), sid));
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
