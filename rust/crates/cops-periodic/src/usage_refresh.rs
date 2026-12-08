//! C7 dilim 7 orkestratörü: Python `web._usage_all` + `_usage_without_auth_backoff` + `usage_refresh(source="periodic")` ve
//! `periodic.run_usage_refresh`. Sağlayıcı okuyucuları dışarıdan ([`Source`]; gerçek bağ `copsd/src/periodic_usage.rs`): bu crate
//! `cops-providers`/`cops-ep-session`a bağlanmaz. Yalnız devredilmiş iş koşar (`exec::run_job_hooks`).
//!
//! Python'dan bilinçli farklar: (1) yalıtık durum dizininde (`CLAUDEOPS_DIR` varsayılan değil) HİÇBİR okuma yapılmaz, hiçbir şey yazılmaz
//! (Python yalnız TUI yolunu kapatır). (2) Bir okuyucunun panik'i yalnız o sağlayıcıyı `read_failed` yapar (Python'da yakalanmayan
//! istisna bütün işi düşürür). (3) TUI TTL önbelleği copsd'nin; panel düğmesinin (Python) önbelleğinden ayrı.
use crate::exec::JobResult;
use crate::usage_state;
use crate::usage_tui::{is_isolated, Cache};
use cops_state::json::{Json, Map};
use cops_state::{StateDir, StateDocs};
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

pub const NAME: &str = "usage_refresh";
/// `api_thread.join(timeout=60)`.
pub const API_WAIT: Duration = Duration::from_secs(60);

/// Bir sağlayıcının okuma yolları.
#[derive(Debug, Clone, PartialEq)]
pub struct Provider {
    pub name: String,
    /// `usage_command()` var mı.
    pub has_usage: bool,
    pub fresh_argv: Option<Vec<String>>,
    pub tui_argv: Option<Vec<String>>,
}

/// Sağlayıcıya özgü dış dünya.
pub trait Source: Send + Sync {
    /// `PROVIDERS` sırasıyla; her koşuda taze (ayar değişmiş olabilir).
    fn providers(&self) -> Vec<Provider>;
    /// `_usage_fresh`.
    fn fresh(&self, p: &Provider) -> Option<Json>;
    /// `_usage_fresh_tui_run` (TTL önbelleği burada, [`UsageHooks`]ta).
    fn tui(&self, p: &Provider) -> Option<Json>;
    /// `shutil.which`.
    fn installed(&self, program: &str) -> bool;
    /// `api_balance.collect(byok.ucli, ucli_cost.state())`.
    fn api(&self) -> Result<Map, String>;
}

pub struct UsageHooks {
    pub source: Arc<dyn Source>,
    /// Canlı durum dizini (`~/.claude/claudeops`); işin dizini başka yerse okuma YAPILMAZ.
    pub live_dir: PathBuf,
    pub clock: Box<dyn Fn() -> f64 + Send + Sync>,
    pub api_wait: Duration,
    pub tui_cache: Mutex<Cache>,
}

impl UsageHooks {
    pub fn new(source: Arc<dyn Source>, live_dir: PathBuf) -> UsageHooks {
        UsageHooks {
            source,
            live_dir,
            clock: Box::new(cops_state::now),
            api_wait: API_WAIT,
            tui_cache: Mutex::default(),
        }
    }
}

/// `_NO_USAGE_NOTES` (durum dosyasına TR yazılır; EN çevirisi okuma anında panelde).
const NO_USAGE_NOTES: [(&str, &str); 2] = [
    (
        "codex",
        "codex 0.166: `codex exec` içinde /status ya da kota komutu yok (yalnız TUI); rollout `token_count.rate_limits` bu hesapta null; \
         kullanım sınırı mesajı (yenilenme zamanı) yalnız bir koşu reddedilince çıkar: reviewer engelinde görünür.",
    ),
    (
        "ucli",
        "ucli bir model hizmeti değil istemcidir: kota hizmete bağlıdır. Evren için `api:Evren` satırı (GET /v1/quota), Claude hizmeti için \
         `api:Anthropic API` satırı (yerel --usage-log sayacı).",
    ),
];

fn obj(pairs: Vec<(&str, Json)>) -> Map {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// `_no_usage_row`.
fn no_usage_row(name: &str) -> Json {
    Json::Object(match NO_USAGE_NOTES.iter().find(|(n, _)| *n == name) {
        None => obj(vec![("supported", Json::Bool(false))]),
        Some((_, note)) => obj(vec![
            ("supported", Json::Bool(true)),
            ("available", Json::Bool(false)),
            ("reason", Json::Str("no_account_usage".into())),
            ("note", Json::Str((*note).into())),
        ]),
    })
}

fn failed_row(reason: &str) -> Json {
    Json::Object(obj(vec![
        ("supported", Json::Bool(true)),
        ("available", Json::Bool(false)),
        ("reason", Json::Str(reason.into())),
    ]))
}

/// `_usage_all`un tek sağlayıcılık gövdesi: oturumsuz süreç, yoksa TTL'li TUI. Canlı oturuma HİÇ dokunulmaz.
fn read_one(h: &UsageHooks, p: &Provider) -> Json {
    if !p.has_usage {
        return no_usage_row(&p.name);
    }
    let fresh = p.fresh_argv.as_ref().and_then(|_| h.source.fresh(p));
    let fresh = fresh.or_else(|| {
        let mut cache = h.tui_cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.read(&p.name, (h.clock)(), || h.source.tui(p))
    });
    if let Some(Json::Object(row)) = fresh {
        let mut out = obj(vec![("supported", Json::Bool(true))]);
        out.extend(row);
        return Json::Object(out);
    }
    let program = p.fresh_argv.as_ref().or(p.tui_argv.as_ref());
    let missing = program
        .and_then(|a| a.first())
        .is_some_and(|a| !h.source.installed(a));
    failed_row(if missing {
        "not_installed"
    } else {
        "read_failed"
    })
}

/// `_usage_all(only)`: sağlayıcılar sırayla, API anahtarlıların ağ okuması aynı anda (`api_wait` süreli).
fn collect(h: &UsageHooks, skipped: &HashSet<String>, docs: &StateDocs) -> Map {
    let api = (!skipped.contains("api")).then(|| {
        let (tx, rx) = channel();
        let source = h.source.clone();
        // Süre aşılırsa iş parçacığı kendi başına biter (Python daemon iş parçacığı gibi).
        let spawned = std::thread::Builder::new()
            .name("usage-api-balance".into())
            .spawn(move || {
                let _ = tx.send(source.api());
            });
        (spawned.is_ok(), rx)
    });
    let mut out = Map::new();
    for p in h.source.providers() {
        if skipped.contains(&p.name) {
            continue;
        }
        let row = catch_unwind(AssertUnwindSafe(|| read_one(h, &p))).unwrap_or_else(|_| {
            docs.diag_log(&format!("usage okuyucu hatası: {}", p.name));
            failed_row("read_failed")
        });
        out.insert(p.name, row);
    }
    if let Some((true, rx)) = api {
        match rx.recv_timeout(h.api_wait) {
            Ok(Ok(rows)) => out.extend(rows),
            // Hata metni günlüğe girmez (anahtar sızmasın).
            _ => docs.diag_log("usage api_balance: hata"),
        }
    }
    out
}

/// `run_usage_refresh` iletisi.
fn summary(providers: &Map, waiting: &[String]) -> String {
    let flag = |v: &Json, k: &str| v.get(k).is_some_and(Json::truthy);
    let ok = providers.values().filter(|v| flag(v, "available")).count();
    let mut bad: Vec<&str> = providers
        .iter()
        .filter(|(_, v)| {
            flag(v, "supported")
                && !flag(v, "available")
                && v.get("reason").and_then(Json::as_str) != Some("no_account_usage")
        })
        .map(|(n, _)| n.as_str())
        .collect();
    bad.sort_unstable();
    let mut msg = format!("{ok} okundu");
    if !bad.is_empty() {
        msg.push_str(&format!(", okunamayan: {}", bad.join(", ")));
    }
    if !waiting.is_empty() {
        msg.push_str(&format!(
            ", giriş yok (saatte bir denenir): {}",
            waiting.join(", ")
        ));
    }
    msg
}

/// `run_usage_refresh` + `usage_refresh(source="periodic")`. Okuma sonucu `usage_state.json`a yazılır; yazma hatası işi düşürmez.
pub fn exec(dir: &StateDir, h: &UsageHooks, apply: bool) -> JobResult {
    let done = |msg: String, applied: bool| JobResult {
        ok: true,
        msg,
        applied,
    };
    if !apply {
        return done(
            "plan: tüm sağlayıcılar okunup usage_state'e yazılır".into(),
            false,
        );
    }
    if is_isolated(dir.root(), &h.live_dir) {
        return done(
            "yalıtık durum dizini: kullanım okunmadı, usage_state yazılmadı".into(),
            false,
        );
    }
    let docs = StateDocs::new(dir.clone());
    // Girişsiz CLI her turda açılmaz (`_usage_without_auth_backoff`).
    let mut waiting = usage_state::auth_backoff(dir, (h.clock)());
    if !waiting.is_empty() {
        let mut names: HashSet<String> = h.source.providers().into_iter().map(|p| p.name).collect();
        names.insert("api".into());
        waiting.retain(|n| names.contains(n));
    }
    let skipped: HashSet<String> = waiting.iter().cloned().collect();
    let providers = collect(h, &skipped, &docs);
    if let Err(e) = usage_state::set_all(dir, &providers, (h.clock)(), "periodic") {
        docs.diag_log(&format!("usage_state yazılamadı: {e}"));
    }
    done(summary(&providers, &waiting), true)
}
