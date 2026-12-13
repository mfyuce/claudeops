//! Oturum başlatma kapıları (C8a): `py/claudeops/commands/web_steward.py`nin `_launch_kwargs`, `_model_endpoint_mismatch`,
//! `_api_blocked` ve başarısız-başlatma geri çekilmesi (`_START_FAILS`, `_START_BACKOFF_STEPS`, `_start_backoff_remaining`,
//! `_start_backoff_note`) işlevlerinin SAF çekirdeği.
//!
//! G/Ç çağıranda kalır: `_last_launch(name)` (instances.json okuması, `rec`), `_project_cli(name)` (fleet/roster, `project_cli`),
//! `settings_mod.load_settings()` (`anthropic_api_block_until` ham değeri), `time.strftime`/`time.time` (`today`, `now`).
//! `rec` Python'da her zaman `dict` ya da `None` döner (`_last_launch`); burada `Option<&Doc>`.

use crate::pyc;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

type Doc = Map<String, Value>;

/// `providers.DEFAULT_CLI`.
///
/// py: providers.DEFAULT_CLI
pub const DEFAULT_CLI: &str = "claude";

/// `_START_BACKOFF_STEPS`: art arda 1, 2, 3+ başarısızlıktan sonra bekleme (10 dk / 1 sa / 6 sa).
///
/// py: web_steward._START_BACKOFF_STEPS
pub const START_BACKOFF_STEPS: [f64; 3] = [600.0, 3600.0, 21600.0];

/// `cli_opts` içinde hizmet/uç nokta aranan anahtarlar (`_model_endpoint_mismatch`, `_api_blocked`).
const ENDPOINT_KEYS: [&str; 4] = ["service", "endpoint", "base_url", "url"];

/// `cli_opts` dict ise o, değilse `None` (`rec.get("cli_opts") if isinstance(.., dict) else None`).
fn opts_of(rec: &Doc) -> Option<&Doc> {
    rec.get("cli_opts").and_then(Value::as_object)
}

/// `str(x or "")`.
fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(x) if pyc::truthy(x) => pyc::str_of(x),
        _ => String::new(),
    }
}

/// `" ".join(str(opts.get(k) or "") for k in (service, endpoint, base_url, url)).lower()`.
fn endpoint_blob(opts: Option<&Doc>) -> String {
    let parts: Vec<String> = ENDPOINT_KEYS.iter().map(|k| str_or_empty(opts.and_then(|o| o.get(*k)))).collect();
    pyc::lower(&parts.join(" "))
}

/// Hizmet/uç nokta metni Anthropic'i gösteriyor mu (`"claude" in blob or "anthropic" in blob`).
fn anthropic_blob(blob: &str) -> bool {
    blob.contains("claude") || blob.contains("anthropic")
}

/// `rec`in başlatma cli'si `ucli`/`claude` mi (agy/codex/copilot kaydı roster'ı geçemez).
fn launch_cli(rec: Option<&Doc>) -> Option<(&Doc, &str)> {
    let rec = rec?;
    match rec.get("cli").and_then(Value::as_str) {
        Some(c) if c == "ucli" || c == DEFAULT_CLI => Some((rec, c)),
        _ => None,
    }
}

/// `launch_kwargs`in `_project_cli(name)` değerine İHTİYACI var mı (claude kaydı, boş `cli_opts`). Python değeri yalnız bu
/// durumda hesaplar (kısa devre); `_project_cli` yan etkisizdir (fleet/roster okuması), bu yüzden değeri HAZIR almak sonucu
/// değiştirmez, yalnız gereksiz okumayı önlemek isteyen çağıran bu işlevle kısa devre yapabilir.
///
/// py: web_steward._launch_kwargs
pub fn launch_needs_project_cli(rec: Option<&Doc>) -> bool {
    launch_cli(rec).is_some_and(|(r, cli)| cli == DEFAULT_CLI && opts_of(r).is_none_or(|o| o.is_empty()))
}

/// Devir/yeniden açma/başlatmada oturumu BAŞLADIĞI cli + `cli_opts` ile açmak için `start` ek argümanları (TBD#156).
/// `rec` = `_last_launch(name)`, `project_cli` = `_project_cli(name)`. Kayıt yoksa ya da kayıtlı cli `claude` ve proje cli'si
/// de `claude` (+ boş `cli_opts`) ise `{}`. Kayıtlı cli `claude` DEĞİLSE (`ucli`) `model`/`effort` da kayıttan gelir.
/// Python imzasındaki `model`/`effort` parametreleri gövdede KULLANILMAZ (yalnız imza), bu yüzden burada yoktur.
/// `str(rec[..])` dönüşümü `pyc::str_of` (JSON'dan gelen str/int/float/bool/liste/dict için Python `str` biçimi).
///
/// py: web_steward._launch_kwargs
pub fn launch_kwargs(rec: Option<&Doc>, project_cli: &str) -> Doc {
    let mut out = Doc::new();
    let Some((rec, cli)) = launch_cli(rec) else { return out };
    let opts = opts_of(rec).filter(|o| !o.is_empty());
    if cli == DEFAULT_CLI && opts.is_none() && cli == project_cli {
        return out;
    }
    out.insert("cli".into(), json!(cli));
    if let Some(o) = opts {
        out.insert("cli_opts".into(), Value::Object(o.clone()));
    }
    let take = |out: &mut Doc, key: &str| {
        if let Some(v) = rec.get(key).filter(|v| pyc::truthy(v)) {
            out.insert(key.into(), json!(pyc::str_of(v)));
        }
    };
    take(&mut out, "permission_mode");
    if cli != DEFAULT_CLI {
        take(&mut out, "model");
        take(&mut out, "effort");
    }
    out
}

/// Tarihten BAĞIMSIZ yapılandırma denetimi: kayıt ucli + `claude-*` modeli ama hizmet claude/anthropic DEĞİL ise açılış
/// reddedilir. Kayıt yok/boş, claude CLI ya da başka model = `None`. Python'daki `except Exception: return None` yalnız dict
/// olmayan `rec`te tetiklenir (`_last_launch` hep dict/`None` döner), burada `rec` zaten `Doc`.
///
/// py: web_steward._model_endpoint_mismatch
pub fn model_endpoint_mismatch(name: &str, rec: Option<&Doc>) -> Option<Doc> {
    let rec = rec.filter(|r| !r.is_empty())?;
    if rec.get("cli").and_then(Value::as_str) != Some("ucli")
        || !pyc::lower(&str_or_empty(rec.get("model"))).starts_with("claude")
    {
        return None;
    }
    if anthropic_blob(&endpoint_blob(opts_of(rec))) {
        return None;
    }
    let model = rec.get("model").map(pyc::str_of).unwrap_or_default();
    let mut out = Doc::new();
    out.insert("ok".into(), json!(false));
    out.insert("code".into(), json!("model_endpoint_mismatch"));
    out.insert(
        "error".into(),
        json!(format!(
            "{name}: kayıt ucli + {model} ama hizmet/uç nokta Anthropic değil (Evren claude modelini tanımaz, 404 döngüsü). \
             Kaydı claude CLI'ye çevir ya da cli_opts.service=claude ver; açılmadı."
        )),
    );
    Some(out)
}

/// API yasağı kapısı (sahip, 2026-11-05): `until_raw` = `settings.anthropic_api_block_until` ham değeri (yok = `Null`),
/// `today` = `YYYY-MM-DD` (çağıran `time.strftime` ile çözer; Python `today=""`ı da yok sayıp saate düşer, burada
/// çağıran çözümlenmiş değeri verir). Tarih boş ya da geçmiş (`today >= until`, dizge karşılaştırması), kayıt yok/claude CLI
/// = `None`; ucli + Anthropic hizmeti = reddet.
///
/// py: web_steward._api_blocked
pub fn api_blocked(name: &str, until_raw: &Value, today: &str, rec: Option<&Doc>) -> Option<Doc> {
    let until = pyc::strip(&str_or_empty(Some(until_raw))).to_string();
    if until.is_empty() || today >= until.as_str() {
        return None;
    }
    let rec = rec.filter(|r| !r.is_empty())?;
    if rec.get("cli").and_then(Value::as_str) != Some("ucli") || !anthropic_blob(&endpoint_blob(opts_of(rec))) {
        return None;
    }
    let mut out = Doc::new();
    out.insert("ok".into(), json!(false));
    out.insert("code".into(), json!("anthropic_api_blocked"));
    out.insert(
        "error".into(),
        json!(format!(
            "{name}: Anthropic API yasağı {until} tarihine kadar; kayıt ucli+Anthropic, açılmadı \
             (instances.json kaydını claude CLI'ye çevir ya da yasağı kaldır)"
        )),
    );
    Some(out)
}

/// `_START_FAILS`: oturum/proje adı -> (art arda başarısız sayısı, son başarısızlık zamanı). Bellek içi; `now` açık.
///
/// py: web_steward._START_FAILS
#[derive(Debug, Default, Clone)]
pub struct StartFails {
    fails: HashMap<String, (i64, f64)>,
}

impl StartFails {
    pub fn new() -> Self {
        Self::default()
    }

    /// Son başarısız başlatmadan sonra beklenecek kalan saniye (0 = denenebilir).
    ///
    /// py: web_steward._start_backoff_remaining
    pub fn remaining(&self, name: &str, now: f64) -> f64 {
        let (n, at) = self.fails.get(name).copied().unwrap_or((0, 0.0));
        if n <= 0 {
            return 0.0;
        }
        let idx = (n as usize).min(START_BACKOFF_STEPS.len()) - 1;
        let left = at + START_BACKOFF_STEPS[idx] - now;
        // Python `max(0.0, x)`: x > 0.0 değilse (NaN, -0.0 dahil) 0.0
        if left > 0.0 {
            left
        } else {
            0.0
        }
    }

    /// Doğrudan durum yazımı (Python `_START_FAILS[ad] = (n, at)`; durumu geri yükleme ve `n <= 0` dalının testi).
    pub fn seed(&mut self, name: &str, n: i64, at: f64) {
        self.fails.insert(name.to_string(), (n, at));
    }

    /// Başlatma sonucu: başarıda kayıt silinir, başarısızlıkta sayaç artar ve zaman `now` olur.
    ///
    /// py: web_steward._start_backoff_note
    pub fn note(&mut self, name: &str, ok: bool, now: f64) {
        if ok {
            self.fails.remove(name);
            return;
        }
        let n = self.fails.get(name).map_or(0, |f| f.0);
        self.fails.insert(name.to_string(), (n + 1, now));
    }
}
