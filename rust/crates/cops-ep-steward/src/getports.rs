//! G7 dilim 45: `GET /api/steward/{state,list,projects,summary,jobs,services,file,context,cards}` için DIŞ DÜNYA kapıları.
//! Python'da bu veriler süreç belleğinden (`StewardContext`: son tick, son olaylar, çakışmalar, boşta nedenleri), canlı süreç
//! taramasından (`find_sessions`), uzak host poller önbelleğinden, alt süreçlerden (`git`) ve sağlayıcı kodundan gelir; dosyadan
//! okunamaz. `copsd` bağlarken gerçek uygulamayı verir (engine tarafı: `cops-steward-engine`, rs-stew.md B11); testte sahte.
//!
//! Kural: `None` dönen yöntem "bilinmiyor" demektir ve istek Python'a bırakılır (yöntem açıkça aksini söylemedikçe).
use cops_state::{Json, Map};

/// `find_sessions(measure_cpu=False)` satırı (`session.Session`'ın GET uçlarının baktığı alanları).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSession {
    pub name: String,
    pub cwd: String,
    pub sid: Option<String>,
    pub cli: String,
    pub model: Option<String>,
}

/// `StewardContext` (bir kimliğin süreç içi motor durumu): son tick, son olaylar, sahiplik çakışmaları, "neden ilerlemiyor".
#[derive(Debug, Clone, Default)]
pub struct Runtime {
    /// `ctx.last_tick` (`{at, trigger, actions, dry, error}`).
    pub last_tick: Map,
    /// `ctx.recent` (en yeni önde ya da Python'un tuttuğu sırayla).
    pub recent: Vec<Json>,
    /// `ctx.idle_why` (`{"at", "by": {proje: {code, text, detail}}}`; boş olabilir).
    pub idle_why: Json,
    /// `ctx.conflicts`.
    pub conflicts: Vec<Json>,
}

pub trait GetPorts: Send + Sync {
    /// `_scan()`: canlı YEREL oturumlar, tarama sırasıyla. `None` = taranamadı (Python'a).
    fn live(&self) -> Option<Vec<LiveSession>>;
    /// `_remote_running_listing(world)`: taze host'lardaki çalışan uzak proje oturumları, her biri `{name, cwd, cli, model, host}`
    /// (`sw.select_rows` süzgeci uygulanmış). `None` = Python'a.
    fn remote_running(&self, sid: &str) -> Option<Vec<Json>>;
    /// `_open_tbd_of(projects)(name)`; `None` = hesaplanamadı (Python anahtarı hiç eklemez).
    fn open_tbd(&self, sid: &str, project: &str) -> Option<i64>;
    /// `_open_work_of(projects)(name)`; `None` = hesaplanamadı (anahtar eklenmez).
    fn open_work(&self, sid: &str, project: &str) -> Option<i64>;
    /// `remote_health(hosts)` (`hosts`: boş olmayan, sıralı, tekil host adları). `None` = Python'a.
    fn remote_health(&self, hosts: &[String]) -> Option<Json>;
    /// `_running(brain_name) is not None`.
    fn brain_running(&self, brain: &str) -> Option<bool>;
    /// `_ctx(sid)` süreç içi durumu. `None` = Python'a.
    fn runtime(&self, sid: &str) -> Option<Runtime>;
    /// `_CARD_LOCK.locked()`. `None` = kart işi BAŞKA süreçte koşuyor olabilir, bilinmiyor (Python'a).
    fn cards_busy(&self) -> Option<bool>;
    /// `_git_short(cwd)` (yalnız `cwd` dolu ve `.git` dizini varken çağrılır).
    fn git_short(&self, cwd: &str) -> Option<String>;
    /// `get_provider(cli).last_exchange(cwd, sid) or {}`; `None` = Python'a. İstisna Python'da `{}` olur: o durumda `Some({})` verin.
    fn last_exchange(&self, cli: &str, cwd: &str, sid: Option<&str>) -> Option<Json>;
    /// `sw.summary_text(date, lang, sid)` (mantık `cops-steward-core::report::summary_text`; ep-steward core'a bağlanamaz).
    fn summary_text(&self, sid: &str, date: &str, lang: &str) -> Option<String>;
    /// `time.time()` (döngü koruyucu süresi, duraklatma bitişi).
    fn now(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
    /// `time.strftime("%Y-%m-%d")` (yerel gün); `summary` ucunda tarih verilmezse.
    fn today(&self) -> String;
}

/// Salt dosyadan cevaplanabilen `PlusEndpoint` uçları için kapılar: süreç belleği/tarama gerektiren her yöntem "bilinmiyor"
/// (`None`) der, o uçlar Python'da kalır. Yalnız [`crate::getplus::PlusEndpoint::DOCS_ONLY`] ile kullanılır (orada kapı çağrılmaz).
pub struct DocsOnlyPorts;

impl GetPorts for DocsOnlyPorts {
    fn live(&self) -> Option<Vec<LiveSession>> {
        None
    }
    fn remote_running(&self, _sid: &str) -> Option<Vec<Json>> {
        None
    }
    fn open_tbd(&self, _sid: &str, _project: &str) -> Option<i64> {
        None
    }
    fn open_work(&self, _sid: &str, _project: &str) -> Option<i64> {
        None
    }
    fn remote_health(&self, _hosts: &[String]) -> Option<Json> {
        None
    }
    fn brain_running(&self, _brain: &str) -> Option<bool> {
        None
    }
    fn runtime(&self, _sid: &str) -> Option<Runtime> {
        None
    }
    fn cards_busy(&self) -> Option<bool> {
        None
    }
    fn git_short(&self, _cwd: &str) -> Option<String> {
        None
    }
    fn last_exchange(&self, _cli: &str, _cwd: &str, _sid: Option<&str>) -> Option<Json> {
        None
    }
    fn summary_text(&self, _sid: &str, _date: &str, _lang: &str) -> Option<String> {
        None
    }
    fn today(&self) -> String {
        let now = self.now();
        cops_state::pytime::local_isoformat_seconds(now)
            .map(|s| s.chars().take(10).collect())
            .unwrap_or_default()
    }
}
