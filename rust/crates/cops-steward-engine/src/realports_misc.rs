//! B3 (docs/rs-stew.md): küçük dış dünya kaynakları.
//!
//! - [`usage_provider`]/[`bind_usage_provider`]: `audit::set_usage_provider` için `model_usage.summary()` bağlayıcısı. `cops-ep-status::ModelUsage`
//!   motor crate'ine BAĞLANMAZ (ep-status `cops-auth`/`cops-ep-term`/`tokio-tungstenite` çeker ve R1 notu "ep crate'leri `cops-steward-core`la
//!   aynı ikilide olmasın" der; döngü YOK ama bağımlılık ağırlığı ve `preserve_order` sızıntısı bedeli ödenmez): bağlayıcı `ModelUsage::summary`yi
//!   BİR kapanışla alır (`bind_usage_provider(move |now| usage.summary(now))`), `cops_state::Json` -> `serde_json::Value` çevirisi burada
//!   (bayt sırası korunur). `Json::Null` (ModelUsage'ın "ilk çağrı null"u) = `None` = sessiz geç (py: boş önbellek).
//! - [`orphan_summary_full`]: py `periodic.orphan_summary()` TAM çıktı (`servers`, `procs`, `hogs`, `detail`, `last_end`, `last_ok`); `ticktail::orphan_summary`
//!   yalnız `servers/procs` verir. Kaynak `periodic_state.json`: orphan_watch Rust'a devredilince Rust yürütücüsü durumu DB'ye VE bu dosyaya
//!   (yalnız kendi anahtarı, Python `_save_job_state` kilidiyle) yazmaya DEVAM eder (`cops-periodic/src/exec.rs` başlığı), yani dosya bayat DEĞİL;
//!   dosya yazımı bırakılırsa bu işlev `periodic.db` okuyucusuna (cops-periodic `State::get("orphan_watch")`) çevrilmeli.
use crate::audit::{set_usage_provider, UsageProvider};
use serde_json::{json, Map, Value};
use std::path::Path;

/// `summary(now)` kapanışından `audit::UsageProvider` üretir.
pub fn usage_provider<F>(summary: F) -> UsageProvider
where
    F: Fn(f64) -> cops_state::Json + Send + Sync + 'static,
{
    Box::new(move |now| match summary(now) {
        cops_state::Json::Null => None,
        j => crate::convert::to_value(&j).ok(),
    })
}

/// Süreç başına BİR kez: `audit::set_usage_provider(usage_provider(summary))`. `false` = zaten bağlıydı.
pub fn bind_usage_provider<F>(summary: F) -> bool
where
    F: Fn(f64) -> cops_state::Json + Send + Sync + 'static,
{
    set_usage_provider(usage_provider(summary))
}

fn dict_of(v: Option<&Value>) -> Map<String, Value> {
    v.and_then(Value::as_object).cloned().unwrap_or_default()
}

fn list_len(v: Option<&Value>) -> usize {
    v.and_then(Value::as_array).map_or(0, Vec::len)
}

/// py `periodic.orphan_summary()`: `periodic_state.json` (yok/okunamaz/ayrıştırılamaz/sözlük değil = `{}`), yanlış tipli alanlar boşa düşer.
pub fn orphan_summary_full(state_dir: &Path) -> Value {
    let st: Map<String, Value> = std::fs::read(state_dir.join("periodic_state.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        })
        .map(|root| dict_of(root.get("orphan_watch")))
        .unwrap_or_default();
    let d = dict_of(st.get("detail"));
    json!({
        "servers": list_len(dict_of(d.get("sockets")).get("orphans")),
        "procs": list_len(d.get("procs")),
        "hogs": list_len(d.get("hogs")),
        "detail": Value::Object(d),
        "last_end": st.get("last_end").cloned().unwrap_or(Value::Null),
        "last_ok": st.get("last_ok").cloned().unwrap_or(Value::Null),
    })
}
