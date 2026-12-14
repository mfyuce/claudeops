//! `POST /api/snapshot/save` ve `POST /api/snapshot/resume`.
//!
//! Rust yalnız BAŞARI yolunu cevaplar. Python'a bırakılanlar (`None`): gövde nesne değil, imzalı iletim, bozuk/okunamayan
//! `snapshots.json` (Python ham dosyayı yedekler), eski `last_snapshot.json` göçü, Python'da istisna (500) verecek kayıt
//! şekilleri, `saved_at` sayısal değil, bulunamayan kayıt (`snapshot_not_found`) ve boş kayıt (`no_snapshot`).
//! Kayıt geçmişi `cops-state` `StateDocs` üstünden (`snapshots` belgesi, db-hazır), yazım `snapshots.json.lock` altında.
//! Dış dünya (canlı oturum taraması, jsonl'dan canlı model, mirror penceresi listesi, oturum başlatma, roster, instance
//! kaydı, pencere açma, uyku, `/ws` uyandırması) [`SnapshotGate`]; üretim uygulaması copsdev'in işidir (kill/spawn kuralı:
//! başlatma yalnız mevcut `_start` yolundan).
mod hook;
mod resume;
mod save;
mod store;

pub use hook::{ResumeHook, SaveHook};
pub use resume::{snapshot_resume, ResumeReq};
pub use save::snapshot_save;
pub use store::{load_all, same_sessions, save_snapshot, MAX_SNAPSHOTS};

use std::time::Duration;

pub const SAVE_PATH: &str = "/api/snapshot/save";
pub const RESUME_PATH: &str = "/api/snapshot/resume";
/// Durum dizininde bu dosya varsa (açılışta) iki uç Rust'ta kaydedilir; yoksa Python (varsayılan KAPALI).
pub const ACTIVATION_FILE: &str = "front_snapshot_local";
/// `MIRROR_RESTORE_SPACING_SECONDS`.
pub const MIRROR_SPACING: Duration = Duration::from_millis(300);
/// `hosts.LOCAL_HOST_NAME`.
pub const LOCAL_HOST_NAME: &str = "local";

/// `find_sessions()` satırından snapshot'ın ihtiyacı olan alanlar (`Session`; yoksa boş dize).
#[derive(Debug, Clone, Default)]
pub struct LiveSession {
    pub name: String,
    pub cwd: String,
    pub sid: Option<String>,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    pub effort: Option<String>,
    pub cli: String,
}

/// `_open_mirror_window(...)` sonucu.
#[derive(Debug, Clone, PartialEq)]
pub enum MirrorOpen {
    Opened,
    AlreadyOpen,
    Failed(Option<String>),
}

/// Dış dünya. Test sahtesi hiçbir şey başlatmaz/açmaz; üretim uygulaması mevcut Python yollarının eşidir.
pub trait SnapshotGate: Send + Sync {
    /// `find_sessions(measure_cpu=False)`.
    fn sessions(&self) -> Vec<LiveSession>;
    /// claude + sid için `<sid>.jsonl` TAM eşleşirse `(last_assistant_model, last_assistant_effort)`; yoksa/hata `None`
    /// (argv değerine düşülür). Her öğe `None` = jsonl'da yok.
    fn live_model_effort(&self, cwd: &str, sid: &str) -> Option<(Option<String>, Option<String>)>;
    /// `mirrors.running_mirrors()` (`host:ad` belirtimleri); tarama hatası `None` (boş sayılır).
    fn running_mirrors(&self) -> Option<Vec<String>>;
    /// `_fleet_status().get(name)["state"]` (kayıt yoksa `None`).
    fn fleet_state(&self, name: &str) -> Option<String>;
    /// `inst_mod.get_instance(name) is not None`.
    fn instance_exists(&self, name: &str) -> bool;
    /// `inst_mod.infer_blueprint(name, cwd, _blueprint_cwds(fleet))`.
    fn infer_blueprint(&self, name: &str, cwd: &str) -> Option<String>;
    /// `cli if cli in PROVIDERS else DEFAULT_CLI`.
    fn known_cli(&self, cli: &str) -> String;
    /// `inst_mod.record_instance(..., origin="snapshot")`.
    #[allow(clippy::too_many_arguments)]
    fn record_instance(
        &self,
        name: &str,
        blueprint: Option<&str>,
        cwd: &str,
        cli: &str,
        model: &str,
        permission_mode: &str,
        effort: &str,
    );
    /// `_register_project(name, cwd=, model=, cli=, lang=)`; `Err` = hata iletisi (`reg.get("error")`).
    fn register_project(
        &self,
        name: &str,
        cwd: &str,
        model: &str,
        cli: &str,
        en: bool,
    ) -> Result<(), Option<String>>;
    /// Roster kapalı/emekli blueprint'i etkinleştir (`_toggle_comment(MODELS_TSV|ROSTER_TSV, want_active=True)`).
    fn activate(&self, name: &str);
    /// `_start(name, model=, permission_mode=, effort=, cli=, hidden=, lang=)`.
    #[allow(clippy::too_many_arguments)]
    fn start(
        &self,
        name: &str,
        model: &str,
        permission_mode: &str,
        effort: &str,
        cli: &str,
        hidden: bool,
        en: bool,
    ) -> Result<(), Option<String>>;
    /// `_open_mirror_window(name, host, port, lang=, require_running=False, focus=False)`.
    fn open_mirror(&self, name: &str, host: &str, port: u16, en: bool) -> MirrorOpen;
    /// `time.sleep`.
    fn sleep(&self, d: Duration);
    /// `_json_notify` başarı yan etkisi: `authz.emit_event(path, "", "", principal)` + `web_ws.notify_status_changed()`.
    fn after_ok(&self, path: &str);
}
