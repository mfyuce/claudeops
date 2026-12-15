//! `ReviewSettings` (+ `QuotaFetch`, `AgyEffort`) gerçek uygulamaları (docs/rs-c9.md bağlama listesi 2). Python karşılıkları:
//! `settings.resolved_binary`, `ucli_client.resolve_binary/binary_supports_flag`, `ucli_provider.reasoning_effort_for/endpoint`,
//! `AgyProvider.model_choices/model_effort_levels/resolve_effort`, `shutil.which("bwrap")`, `settings.byok_env_for("ucli")`,
//! `rv.build_review_prompt`, `copilot_quota_info`, `evren_scale.fetch_quota`, `web_review.remote_driver`.
//!
//! Her şey `cops-providers` kompozisyon köküne ([`SpawnRuntime`]: model kaynakları, `--help` önbelleği, `RealProbe`) ve durum
//! dizinine (`settings.json`, `usage_state.json`) bağlıdır; yeni bir ayar/ağ yolu yoktur. Ayar HER çağrıda dosyadan okunur
//! (Python `load_settings()` ile aynı: panelden değişen ayar bir sonraki çağrıda geçerli).
//!
//! Döngü: `RealReviewEnv` -> [`WireSettings`] -> `RemoteOps` -> `Runner` -> `RealReviewEnv`. Kırmak için uzak kol sonradan
//! [`WireSettings::bind_remote`] ile (ZAYIF bağla) bağlanır; bağlanmadıkça `is_remote` yanlış, `remote_driver` yok.
use crate::tickhost::{copilot_reset_at, log_event_at};
use cops_providers::model_sources::{HttpRequest, SecretValue, HTTP_MAX_BYTES};
use cops_providers::real::http::HttpClient;
use cops_providers::real::runtime::SpawnRuntime;
use cops_providers::settings::Settings;
use cops_providers::ucli;
use cops_providers::{Cli, ModelCatalog, Probe, Providers};
use cops_review_core::prompts::LensRegistry;
use cops_review_run::argv::AgyEffort;
use cops_review_run::env::ReviewSettings;
use cops_review_run::evren_scale::{Quota, QuotaFetch};
use cops_review_run::remote::ops::RemoteOps;
use cops_review_run::remote::RemoteReviewDriver;
use cops_state::json::Json;
use std::path::Path;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

/// `evren_scale.fetch_quota` zaman aşımı.
pub const QUOTA_TIMEOUT: Duration = Duration::from_secs(15);

/// Üç uygulayıcının (ayar, kota, agy effort) ve [`crate::WireTickHost`]un ortak bağlamı.
pub struct WireCore {
    rt: Arc<SpawnRuntime>,
    base_env: Vec<(String, String)>,
    lenses: LensRegistry,
}

impl WireCore {
    /// Durum dizini = `rt.paths().claudeops_dir` (`CLAUDEOPS_DIR`); `os.environ` = süreç ortamı.
    pub fn new(rt: Arc<SpawnRuntime>) -> WireCore {
        WireCore {
            rt,
            base_env: std::env::vars().collect(),
            lenses: LensRegistry::default(),
        }
    }

    /// `os.environ` yerine verilen ortam (çocuk ortamı `clean_env` ile bundan süzülür; testler).
    pub fn with_base_env(mut self, env: Vec<(String, String)>) -> WireCore {
        self.base_env = env;
        self
    }

    /// Eklentilerin kaydettiği mercekler (`register_lens`); varsayılan yalnız yerleşik mercek.
    pub fn with_lenses(mut self, lenses: LensRegistry) -> WireCore {
        self.lenses = lenses;
        self
    }

    /// Kayıtlı mercekler (`rv.lenses()`).
    pub fn lenses(&self) -> &LensRegistry {
        &self.lenses
    }

    pub fn runtime(&self) -> &Arc<SpawnRuntime> {
        &self.rt
    }

    /// `CLAUDEOPS_DIR`.
    pub fn dir(&self) -> &Path {
        Path::new(&self.rt.paths().claudeops_dir)
    }

    /// `settings.load_settings()`: dosya yok/bozuk = varsayılanlar.
    pub fn settings(&self) -> Settings {
        Settings::from_json(
            &std::fs::read_to_string(self.rt.paths().settings_json()).unwrap_or_default(),
        )
    }

    /// Geçici [`Providers`] bağlamı (ucuz: paylaşılan durum `SpawnRuntime`da).
    pub(crate) fn with_providers<R>(
        &self,
        catalog: &ModelCatalog,
        f: impl FnOnce(&Providers<'_>) -> R,
    ) -> R {
        let settings = self.settings();
        let probe = self.rt.probe();
        let p = Providers {
            settings: &settings,
            catalog,
            paths: self.rt.paths(),
            probe: &probe,
        };
        f(&p)
    }

    /// `Live` (transkript okuyucu): ayar + yollar + gerçek yoklayıcı + şimdiki zaman (yerel dilim).
    pub(crate) fn with_live<R>(&self, f: impl FnOnce(&cops_providers::Live<'_>) -> R) -> R {
        let settings = self.settings();
        let probe = self.rt.probe();
        let live = cops_providers::Live {
            settings: &settings,
            paths: self.rt.paths(),
            probe: &probe,
            clock: cops_providers::bg_work::Clock {
                now: crate::tickhost::wall_now(),
                zone: cops_providers::bg_work::Zone::Local,
            },
        };
        f(&live)
    }

    /// `HOME` (`Paths.home`).
    pub fn home(&self) -> &str {
        &self.rt.paths().home
    }

    /// `AgyProvider().model_choices()`: TTL'li, çekim arka planda (soğukta boş); hata = boş.
    pub fn agy_models(&self) -> Vec<String> {
        let empty = ModelCatalog::default();
        self.with_providers(&empty, |p| {
            self.rt.models.agy_models(|| p.resolved_binary("agy"))
        })
    }

    /// `ucli_provider._live_models()` (canlı + sabit yedek; asla boş değil).
    pub fn evren_models(&self) -> Vec<String> {
        self.rt.models.ucli_live(&self.settings()).choices()
    }

    /// `rv.claude_catalog()`: `claude_models.json` -> model -> enabled|disabled; yok/bozuk = boş.
    pub fn claude_catalog(&self) -> cops_state::json::Map {
        let settings = self.settings();
        let probe = self.rt.probe();
        let cat = self
            .rt
            .models
            .catalog(Cli::Claude, &settings, self.rt.paths(), &probe);
        let doc = cat
            .claude_state
            .and_then(|v| Json::parse(&v.to_string()).ok());
        cops_review_core::targets::claude_catalog_from(doc.as_ref())
    }
}

/// `evren_scale.snapshot`in ağ kancası: `GET <DEFAULT_ENDPOINT>/quota` (`X-API-Key`). Python `fetch_quota(_evren_key())`
/// uç noktayı HEP varsayılan Evren adresinde bırakır (`up.endpoint()` DEĞİL): burada da öyle ([`WireQuota::with_endpoint`] yalnız test).
/// Anahtar yok, ağ/JSON hatası, nesne olmayan gövde = `None` (ölçekleyici devre dışı, elle ayar geçer).
pub struct WireQuota {
    core: Arc<WireCore>,
    endpoint: String,
}

impl WireQuota {
    pub fn new(core: Arc<WireCore>) -> WireQuota {
        WireQuota {
            core,
            endpoint: ucli::DEFAULT_ENDPOINT.to_string(),
        }
    }

    pub fn with_endpoint(mut self, endpoint: &str) -> WireQuota {
        self.endpoint = endpoint.to_string();
        self
    }
}

/// Python `isinstance(x, (int, float))` (bool dahil: `True` = 1); başka tür = yok.
fn num_field(v: &serde_json::Value, key: &str) -> Option<f64> {
    match v.get(key)? {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

impl QuotaFetch for WireQuota {
    fn fetch(&self) -> Option<Quota> {
        // `_evren_key`: yalnız Ayarlar `byok.ucli.UCLI_API_KEY` (anahtar dosyasına DÜŞMEZ)
        let key = self.core.settings().byok_value("ucli", "UCLI_API_KEY");
        if key.is_empty() {
            return None;
        }
        let req = HttpRequest {
            url: format!("{}/quota", self.endpoint.trim_end_matches('/')),
            headers: vec![("X-API-Key", SecretValue::new(&key)?)],
            timeout: QUOTA_TIMEOUT,
            max_body: HTTP_MAX_BYTES,
        };
        let body = HttpClient::new(self.core.runtime().env().clone())
            .get(&req)
            .ok()?;
        let v: serde_json::Value = serde_json::from_slice(&body).ok()?;
        v.is_object().then(|| Quota {
            concurrency_limit: num_field(&v, "concurrency_limit"),
            concurrent_requests: num_field(&v, "concurrent_requests"),
            daily_remaining_tokens: num_field(&v, "daily_remaining_tokens"),
            daily_limit_tokens: num_field(&v, "daily_limit_tokens"),
        })
    }
}

/// `AgyProvider.model_effort_levels/resolve_effort`: effort model kimliğine gömülü; kardeş kademeler canlı `agy models`ten.
pub struct WireAgyEffort {
    core: Arc<WireCore>,
}

impl WireAgyEffort {
    pub fn new(core: Arc<WireCore>) -> WireAgyEffort {
        WireAgyEffort { core }
    }

    fn catalog(&self) -> ModelCatalog {
        ModelCatalog {
            agy_models: self.core.agy_models(),
            ..ModelCatalog::default()
        }
    }
}

impl AgyEffort for WireAgyEffort {
    /// Python `None` (bilgi yok) = boş liste.
    fn model_effort_levels(&self, model: &str) -> Vec<String> {
        let cat = self.catalog();
        self.core
            .with_providers(&cat, |p| p.model_effort_levels(Cli::Agy, model))
            .unwrap_or_default()
    }

    fn resolve_effort(&self, model: &str, requested: &str) -> String {
        let cat = self.catalog();
        self.core
            .with_providers(&cat, |p| p.resolve_effort(Cli::Agy, model, requested))
    }
}

/// `ReviewSettings` gerçek uygulaması.
pub struct WireSettings {
    core: Arc<WireCore>,
    quota: WireQuota,
    agy: WireAgyEffort,
    remote: OnceLock<Weak<RemoteOps>>,
}

impl WireSettings {
    pub fn new(core: Arc<WireCore>) -> WireSettings {
        WireSettings {
            quota: WireQuota::new(core.clone()),
            agy: WireAgyEffort::new(core.clone()),
            core,
            remote: OnceLock::new(),
        }
    }

    /// Kota kancasını değiştirir (testler uç noktayı yerel sahte sunucuya çevirir).
    pub fn with_quota(mut self, quota: WireQuota) -> WireSettings {
        self.quota = quota;
        self
    }

    pub fn core(&self) -> &Arc<WireCore> {
        &self.core
    }

    /// Uzak kolu bağlar (`RemoteOps` zaten bu ayarlardan türeyen `Runner`a bağlıdır: döngü, bkz. modül belgesi). Zayıf bağ:
    /// `RemoteOps`ın sahibi [`crate::WireTickHost`]tur. İkinci çağrı etkisizdir (`false`).
    pub fn bind_remote(&self, ops: &Arc<RemoteOps>) -> bool {
        self.remote.set(Arc::downgrade(ops)).is_ok()
    }

    fn ops(&self) -> Option<Arc<RemoteOps>> {
        self.remote.get().and_then(Weak::upgrade)
    }

    fn with_p<R>(&self, f: impl FnOnce(&Providers<'_>) -> R) -> R {
        self.core.with_providers(&ModelCatalog::default(), f)
    }
}

impl ReviewSettings for WireSettings {
    fn resolved_binary(&self, cli: &str) -> String {
        self.with_p(|p| p.resolved_binary(cli))
    }

    /// `ucli_client.resolve_binary(None)`. Python bulunamazsa istisna fırlatır (koşu `review_failed`); Rust trait'i `Result`
    /// vermez: bulunamazsa çıplak `ucli` adı döner, süreç başlatma "bulunamadı" ile aynı `review_failed` yoluna düşer.
    // TODO(copsdev): `ReviewSettings::ucli_binary` `Result` dönmediği için Python `SpawnError` metni (kurulum ipucu) kaybolur.
    fn ucli_binary(&self) -> String {
        self.with_p(|p| ucli::resolve_binary(p).unwrap_or_else(|_| p.resolved_binary("ucli")))
    }

    /// `binary_supports_flag(binary, flag)`: `<binary> chat --help` (önbellekli) içinde TAM bayrak.
    fn supports_flag(&self, binary: &str, flag: &str) -> bool {
        let probe = self.core.runtime().probe();
        ucli::supports_flag(&probe.ucli_chat_help(binary), flag)
    }

    /// `up.reasoning_effort_for(model, level)` (canlı `/models` yetenekleri; anahtarsız/ağsız = `None`).
    fn reasoning_effort(&self, model: &str, level: &str) -> Option<String> {
        let live = self.core.runtime().models.ucli_live(&self.core.settings());
        ucli::reasoning_effort_for(&live, model, level)
    }

    /// `up.endpoint()` = Ayarlar `ucli_endpoint` (geçerliyse) yoksa Evren varsayılanı.
    fn ucli_endpoint(&self) -> String {
        let e = self.core.settings().ucli_endpoint();
        if e.is_empty() {
            ucli::DEFAULT_ENDPOINT.to_string()
        } else {
            e
        }
    }

    fn agy_models(&self) -> Vec<String> {
        self.core.agy_models()
    }

    fn agy_effort(&self) -> &dyn AgyEffort {
        &self.agy
    }

    /// `shutil.which("bwrap")` (süreç `PATH`i).
    fn bwrap(&self) -> Option<String> {
        self.core.runtime().probe().which("bwrap")
    }

    /// `settings.byok_env_for("ucli")[name]` (yok = "").
    fn byok_ucli(&self, name: &str) -> String {
        self.core.settings().byok_value("ucli", name)
    }

    fn build_prompt(
        &self,
        project: &str,
        cwd: &str,
        lang: &str,
        lens: &str,
    ) -> Result<String, String> {
        self.core
            .lenses
            .build_review_prompt(project, cwd, lang, lens)
            .map_err(|e| e.to_string())
    }

    /// `copilot_quota_info(now)[1]` (`usage_state` taze kayıt yoksa `None`; okuma hatası da `None`).
    // TODO(copsdev): Python `usage_state` okuma istisnası koşuya yayılır; trait `Option` verdiği için burada `None`.
    fn copilot_reset(&self, now: f64) -> Option<f64> {
        copilot_reset_at(self.core.dir(), now)
    }

    fn is_remote(&self, project: &str) -> bool {
        self.ops().is_some_and(|o| o.is_remote(project))
    }

    fn remote_driver(&self, project: &str) -> Option<Arc<RemoteReviewDriver>> {
        self.ops()?.remote_driver(project)
    }

    fn quota(&self) -> &dyn QuotaFetch {
        &self.quota
    }

    fn base_env(&self) -> Vec<(String, String)> {
        self.core.base_env.clone()
    }

    /// `sw.log_event(event, paths=<kimlik>, ..)`: engine `Reader::append_log` (kilitli, tekilleştirmeli, db aynalı).
    fn log_event(&self, root: &str, event: &str, fields: Vec<(String, Json)>) {
        log_event_at(self.core.dir(), root, event, fields);
    }
}
