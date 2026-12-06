//! C5b/C5c UYGULAYICI (tasarım: docs/rs-ep-session.md §8). İSKELET: davranış yok, işlevler `unimplemented!`; kırmızı testler
//! `tests/executor.rs` (`#[ignore]`, sahte `Host` + sahte saat, gerçek süreç/tmux/canlı dizin YOK).
//! Planlayıcı (`Plan`) kararı verir, bu katman `Call` günlüğünü Python `_start/_stop`un yan etki sırasıyla çalıştırır.
//! Gerçek `Host` copsd bağında yazılır (cops-providers `real::start::start_locked`, `GuardLock`, `ProcScan`); burada yalnız sözleşme.
use crate::{Call, Plan, Proc};
use cops_state::Json;

/// `kill_session_and_parent` sonucu (`KillResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillResult {
    Clean,
    Forced,
    AlreadyDead,
}

/// `spawn_session` hatası.
#[derive(Debug, Clone, PartialEq)]
pub enum SpawnErr {
    /// `ValueError` (anahtar yok, ucli tavanı): açılış reddedilir, pay geri verilir, yanıt `refusal`.
    Refused(Json),
    /// Beklenmeyen (OSError vb.): genel hata yolu.
    Other(String),
}

/// Beklemenin sonucu (`start.rs` `Outcome` ile aynı anlam; kopya yazılmaz, bağda eşlenir).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    Yes,
    NoProc,
    DiedEarly,
}

/// Yan etkilerin TEK kapısı. Gerçek uygulama copsd'de; testte sahte. Her metot Python'daki tek çağrıya karşılık gelir
/// ve `Host::log` günlüğüne SIRAYLA düşer (Y6).
pub trait Host {
    /// `guard_lock(timeout=60)`: `Err(msg)` = `TimeoutError` metni. `Ok` ise `unlock` ZORUNLU (hata yolunda da).
    fn lock(&self, timeout_secs: f64) -> Result<(), String>;
    fn unlock(&self);
    /// `find_sessions(measure_cpu=False)` taze tarama (kilit İÇİNDE `_recheck_targets` için).
    fn scan(&self) -> Vec<Proc>;
    /// `spawn_session(**kw)`; `Ok(kind)`.
    fn spawn(&self, args: &[(String, String)]) -> Result<String, SpawnErr>;
    /// Claude'a özgü güven diyaloğu (`trust_dialog.handle`): "none" | "handled" | "unregistered" ...
    fn trust(&self, name: &str, registered: bool) -> String;
    /// `_wait_stable(name, 25)` + (belirdiyse) `_died_within(name, 10 - geçen)`; sahte saatle koşar.
    fn wait_open(&self, name: &str) -> Opened;
    /// `kill_session_and_parent(pid, grace=10, name=)` (SIGTERM, 10 sn, SIGKILL; `pkill`/süreç ağacı YOK).
    fn kill(&self, pid: u32, name: &str) -> KillResult;
    fn parent_closed(&self, name: &str);
    fn send_keys(&self, name: &str, text: &str);
    /// `ucli_cost.release(name)` (ucli dışı = no-op).
    fn release_quota(&self, name: &str);
    /// `inst_mod.mark_started(name, cli, model, permission_mode, effort)`.
    fn mark_started(&self, name: &str, cli: &str, model: &str, mode: &str, effort: &str);
    /// `forget_instance(name)` (new-chat açılış başarısız).
    fn forget_instance(&self, name: &str);
    /// Adopt kaydı: yalnız açılış BAŞARILI olunca (planlayıcı kaydı önden yazıyor; bağda bölünür).
    fn commit_record(&self, name: &str);
    fn log(&self, event: &str);
}

/// Uygulayıcı yanıtı: planlayıcının başarı yanıtı + uygulama sonucu.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub reply: Json,
}

/// `Call::Spawn` günlüğünü çalıştırır (`web._start` kilitli çekirdek). `plan.reply` başarı varsayımıdır; `kind` spawn'dan gelir.
/// `rec_is_instance`: kayıt instance ise `mark_started` çağrılır. Hata yolları: kilit zaman aşımı, `Refused`, `NoProc`, `DiedEarly`,
/// güven `unregistered`.
pub fn apply_start(_h: &dyn Host, _lang: &str, _plan: &Plan, _rec_is_instance: bool) -> Applied {
    unimplemented!("C5b uygulayıcı: docs/rs-ep-session.md §8")
}

/// `Call::Kill` günlüğü: kilit İÇİNDE `_recheck_targets` (yeniden çözüm; `exact` ve belirsizleşme = HİÇBİR ŞEY öldürülmez),
/// yalnız yeniden çözülen pid'ler, sonra `parent_closed`.
pub fn apply_stop(_h: &dyn Host, _lang: &str, _plan: &Plan, _name: &str, _exact: bool) -> Applied {
    unimplemented!("C5c uygulayıcı: docs/rs-ep-session.md §8")
}

/// new-chat: açılış başarısızsa `forget_instance`; adopt: önce eski oturum kill (+6 sn, recheck), açılış başarılıysa `commit_record`.
pub fn apply_reopen(_h: &dyn Host, _lang: &str, _plan: &Plan, _adopt: bool) -> Applied {
    unimplemented!("C5b new-chat/adopt uygulayıcı: docs/rs-ep-session.md §8")
}

#[allow(dead_code)]
fn _kinds(_: &Call) {}
