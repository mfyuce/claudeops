//! C8d G8b: `brain_cli=ucli` beyninin başlatma seçenekleri (`web_steward._brain_ucli_opts`). Hizmet `brain_service` (varsayılan
//! `claude` = Anthropic API), tur başına USD tavanı `brain_max_cost_usd`; ikisi de ucli başlat penceresinin doğrulayıcısından
//! (`validate_cli_opts`) geçer. `brain_model` boşsa ve hizmet Evren değilse model hizmetin ilk modelidir. Talimat dosyası
//! (CLAUDE.md) ucli'nin 40 KiB sınırını aşarsa yalnız uyarı kaydı düşülür (beyin personasız açılır).
//!
//! Dış dünya [`BrainOptsPorts`] arkasında: doğrulayıcı, hizmet kataloğu, talimat denetimi, varsayılan model, olay günlüğü. Gerçek
//! bağ [`ProvidersBrainOpts`] (`cops-providers` `Providers`: `validate_cli_opts`, `Settings::ucli_services`, `default_model_for`;
//! sahibi rs/prov, burada YALNIZ kullanılır). Talimat denetimi (`ucli.rs` `instructions_check`) `cops-ep-ucli`dedir ve bu crate ona
//! bağlı DEĞİL: bağlayan (copsd, B14) kapanış olarak verir. Anahtar KAPALI: bu işlevi çağıran canlı yol yok (G8d `brain_start`
//! bağlar). Python kehanetli parite: `parity/brainopts_golden.py` + `tests/brainopts_parity.rs`.
//!
//! Bilinçli farklar: (1) Python `ucli_services()`/`default_model_for()` çağrısı istisna fırlatırsa istisna YAYILIR (try dışında);
//! Rust'ta bu portlar hata döndürmez (gerçek bağ ayarı hatasız okur). (2) Sonsuz `brain_max_cost_usd` Python'da `float('inf')`
//! olarak doğrulayıcıya gider; JSON'da sonsuz sayı olmadığından gerçek bağ onu `"inf"` dizgesiyle verir (doğrulayıcı sayı
//! aralığı hatasıyla reddeder, ileti aynıdır).
use cops_steward_core::pyc;
use serde_json::{Map, Value};

/// `_brain_ucli_opts`un baktığı `Config` alanları.
#[derive(Debug, Clone)]
pub struct BrainOptsCfg {
    pub sid: String,
    pub brain_name: String,
    /// `cfg.brain_service` (boşsa `claude`).
    pub brain_service: String,
    /// `cfg.brain_max_cost_usd` (`> 0` ise doğrulayıcıya gider).
    pub brain_max_cost_usd: f64,
}

/// Doğrulayıcıya giden ham seçenekler (`raw = {"service": ..[, "max_cost_usd": ..]}`).
#[derive(Debug, Clone, PartialEq)]
pub struct BrainRaw {
    pub service: String,
    pub max_cost_usd: Option<f64>,
}

impl BrainRaw {
    /// Python sözlüğünün JSON karşılığı (anahtar sırası: `service`, `max_cost_usd`). Sonsuz tavan `"inf"` dizgesi (bkz. modül notu).
    pub fn to_value(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("service".into(), Value::String(self.service.clone()));
        if let Some(usd) = self.max_cost_usd {
            m.insert(
                "max_cost_usd".into(),
                serde_json::Number::from_f64(usd)
                    .map_or_else(|| Value::String("inf".into()), Value::Number),
            );
        }
        m
    }
}

/// `ucli_services()` satırı: `d["id"]` ve `d.get("models") or []`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UcliService {
    pub id: String,
    pub models: Vec<String>,
}

/// Dış dünya.
pub trait BrainOptsPorts {
    /// `provider.validate_cli_opts(raw)` -> `(temiz seçenekler, hata)`; hata boş değilse seçenekler yok sayılır.
    fn validate_cli_opts(&self, raw: &BrainRaw) -> (Map<String, Value>, String);
    /// `ucli_services()` (`settings`): sıralı hizmet kataloğu.
    fn ucli_services(&self) -> Vec<UcliService>;
    /// `instructions_check(workspace).get("files", [])` için her dosyanın `over` doğruluğu; `None` = Python'da istisna
    /// (try içinde yutulur).
    fn instructions_check(&self, workspace: &str) -> Option<Vec<bool>>;
    /// `default_model_for(provider)`.
    fn default_model_for(&self) -> String;
    /// `sw.log_event(event, paths=sid, name=.., workspace=..)`.
    fn log_event(&self, event: &str, sid: &str, name: &str, workspace: &str);
}

/// `_brain_ucli_opts(cfg, provider, model, workspace)` -> `(opts, model, err)`. `err` boş değilse başlatma reddedilir
/// (`opts` boş, `model` girdiyle aynı).
pub fn brain_ucli_opts(
    cfg: &BrainOptsCfg,
    ports: &dyn BrainOptsPorts,
    model: &str,
    workspace: &str,
) -> (Map<String, Value>, String, String) {
    let svc = if cfg.brain_service.is_empty() {
        "claude"
    } else {
        cfg.brain_service.as_str()
    };
    let raw = BrainRaw {
        service: pyc::strip(svc).to_lowercase(),
        max_cost_usd: (cfg.brain_max_cost_usd > 0.0).then_some(cfg.brain_max_cost_usd),
    };
    let (opts, err) = ports.validate_cli_opts(&raw);
    if !err.is_empty() {
        return (
            Map::new(),
            model.to_string(),
            format!("beyin ucli seçenekleri geçersiz: {err}"),
        );
    }
    let service = opts
        .get("service")
        .filter(|v| pyc::truthy(v))
        .map(pyc::str_of)
        .unwrap_or_default();
    let mut model = model.to_string();
    if model.is_empty() && !service.is_empty() && service != "evren" {
        let first = ports.ucli_services().into_iter().find(|d| d.id == service);
        match first.and_then(|d| d.models.into_iter().next()) {
            Some(m) => model = m,
            None => {
                return (
                    Map::new(),
                    model,
                    format!("beyin: {service} hizmetinde model yok; brain_model ayarla"),
                )
            }
        }
    } else if model.is_empty() {
        model = ports.default_model_for();
    }
    if ports
        .instructions_check(workspace)
        .is_some_and(|files| files.into_iter().any(|over| over))
    {
        ports.log_event(
            "brain_instructions_too_big",
            &cfg.sid,
            &cfg.brain_name,
            workspace,
        );
    }
    (opts, model, String::new())
}

/// Gerçek bağ: `cops-providers` `Providers` + CLI (`ucli`). `instructions` ve `log` kapanışlarını bağlayan verir
/// (`cops-ep-ucli` talimat denetimi; olay günlüğü).
pub struct ProvidersBrainOpts<'p, 'a> {
    pub providers: &'p cops_providers::provider::Providers<'a>,
    pub cli: cops_providers::Cli,
    pub instructions: &'p dyn Fn(&str) -> Option<Vec<bool>>,
    pub log: &'p dyn Fn(&str, &str, &str, &str),
}

impl BrainOptsPorts for ProvidersBrainOpts<'_, '_> {
    fn validate_cli_opts(&self, raw: &BrainRaw) -> (Map<String, Value>, String) {
        match self
            .providers
            .validate_cli_opts(self.cli, &Value::Object(raw.to_value()))
        {
            Ok(opts) => (opts, String::new()),
            Err(e) => (Map::new(), e),
        }
    }
    fn ucli_services(&self) -> Vec<UcliService> {
        self.providers
            .settings
            .ucli_services()
            .into_iter()
            .map(|s| UcliService {
                id: s.id,
                models: s.models,
            })
            .collect()
    }
    fn instructions_check(&self, workspace: &str) -> Option<Vec<bool>> {
        (self.instructions)(workspace)
    }
    fn default_model_for(&self) -> String {
        self.providers.default_model_for(self.cli)
    }
    fn log_event(&self, event: &str, sid: &str, name: &str, workspace: &str) {
        (self.log)(event, sid, name, workspace);
    }
}
