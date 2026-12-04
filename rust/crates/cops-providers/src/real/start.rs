//! Bağlayan uç: `web._start`ın KİLİTLİ çekirdeği (copsd `_start` taşıması bunu çağırır). Python'da:
//!
//! ```text
//! with guard_lock(timeout=GUARD_LOCK_ACQUIRE_TIMEOUT):
//!     kind = spawn_session(...)
//!     t_spawn = monotonic(); trust = trust_dialog.handle(...)        # claude
//!     opened = _wait_stable(name, timeout=HANDOVER_PROC_WAIT_SECONDS)
//!     if opened: died = _died_within(name, EARLY_DEATH_SECONDS - (monotonic() - t_spawn)); opened = not died
//! except TimeoutError: {"ok": False, "error": str(e)}
//! except ValueError: diag start_refused; ucli_cost.release(name); ucli_cost.refusal(e)
//! ...; if not opened: ucli_cost.release(name)
//! ```
//!
//! Kilit `spawn_session` + bekleme boyunca TUTULUR: `ids_held_by_others` taraması ile yeni sürecin `/proc`ta belirmesi
//! arasındaki pencerede ikinci bir spawn (Python ya da Rust, aynı süreç ya da başka) aynı konuşmayı "boşta" göremez.
//! [`start_locked`] tutulan kilidin kanıtını (`&GuardLock`) ister; [`start`] kilidi kendisi alır ve dönmeden bırakır.
//! [`crate::spawn_exec::spawn_session`] kilit ALMAZ (kilidi tutan çağıranlar `rc`/guard kendini kilitlerdi).
//!
//! Başlatma payı ([`crate::real::probe::CostGate::release`]) her başarısız ya da kuru başlatmada TAM BİR KEZ geri verilir:
//! ret/hata ve kuru koşuda `spawn_session`, açılmayan ya da erken ölen oturumda burada. Açılan oturumun payı kalır.
//!
//! Burada OLMAYAN (`_start`ın kalanı, copsd'nin): filo/instance çözümü, `already_running`, model/effort seçimi,
//! `cli_opts` doğrulaması, ucli taze arşivi, `start_begin`/`start_end`/`start_failed` günlükleri, güven diyaloğu
//! (`after_spawn` kancası olarak verilir), `mark_started`, i18n hata metinleri (`start_no_proc`, `start_died_early`;
//! [`Outcome::code`]) ve `_with_ucli_error`. Bekçi ([`Started::watchdog`]) kısa ömürlü çağıranda `join` edilmeli.
//! Eşzamanlı API: async çağıran `spawn_blocking` ile çağırır (bekleme saniyeler sürer).

use crate::probe::Diag;
use crate::real::guard::{GuardLock, GuardLockError};
use crate::spawn_exec::{
    spawn_session, Clock, SessionScan, SpawnDeps, SpawnFailure, StartRequest, Started, Watchdog,
};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

/// `web.HANDOVER_PROC_WAIT_SECONDS`.
pub const HANDOVER_PROC_WAIT_SECONDS: f64 = 25.0;
/// `web.STABLE_SECONDS`.
pub const STABLE_SECONDS: f64 = 5.0;
/// `web.EARLY_DEATH_SECONDS`.
pub const EARLY_DEATH_SECONDS: f64 = 10.0;
/// `_wait_stable` / `_died_within` yoklama aralığı (`time.sleep(1.0)`).
pub const PROC_POLL_SECONDS: f64 = 1.0;

/// Bekleme süreleri (Python sabitleri [`StartTiming::default`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartTiming {
    /// `_wait_stable` `timeout`.
    pub wait: f64,
    /// `_wait_stable` `stable_for`.
    pub stable_for: f64,
    /// `EARLY_DEATH_SECONDS` (spawn'dan itibaren).
    pub early_death: f64,
}

impl Default for StartTiming {
    fn default() -> StartTiming {
        StartTiming {
            wait: HANDOVER_PROC_WAIT_SECONDS,
            stable_for: STABLE_SECONDS,
            early_death: EARLY_DEATH_SECONDS,
        }
    }
}

/// Oturum (tam ad) taramada var mı. Tarama düştüyse (None) yok sayılır.
fn present(scan: &dyn SessionScan, name: &str) -> bool {
    scan.live_sessions(false)
        .is_some_and(|rows| rows.iter().any(|(n, _)| n == name))
}

/// `web._wait_stable`: `name` `timeout` içinde belirip en az `stable_for` KESİNTİSİZ görünürse true; kaybolma sayacı
/// sıfırlar. Her tur bir tarama + `clock.sleep(1.0)`; süre `clock`un monoton saatiyle sınırlı.
pub fn wait_stable(
    scan: &dyn SessionScan,
    clock: &dyn Clock,
    name: &str,
    timeout: f64,
    stable_for: f64,
) -> bool {
    let deadline = clock.monotonic() + timeout;
    let mut first_seen: Option<f64> = None;
    loop {
        let now = clock.monotonic();
        if present(scan, name) {
            match first_seen {
                None => first_seen = Some(now),
                Some(t) if now - t >= stable_for => return true,
                Some(_) => {}
            }
        } else {
            first_seen = None;
        }
        if now >= deadline {
            return false;
        }
        clock.sleep(PROC_POLL_SECONDS);
    }
}

/// `web._died_within`: oturum `seconds` içinde kaybolursa true (son bir bakış dahil).
pub fn died_within(scan: &dyn SessionScan, clock: &dyn Clock, name: &str, seconds: f64) -> bool {
    let deadline = clock.monotonic() + seconds.max(0.0);
    while clock.monotonic() < deadline {
        if !present(scan, name) {
            return true;
        }
        clock.sleep(PROC_POLL_SECONDS);
    }
    !present(scan, name)
}

/// Başlatmanın sonucu (spawn hatası dışında).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Belirdi ve sabitlendi, erken ölmedi. Pay kalır.
    Opened,
    /// Kuru çalıştırma: yalnız komut satırı (`kind`); bekleme yok, pay `spawn_session`da geri verildi.
    DryRun,
    /// Süre içinde belirmedi / sabitlenmedi (`start_no_proc`). Pay geri verildi.
    NoProc,
    /// Belirdi ama `EARLY_DEATH_SECONDS` içinde kayboldu (`start_died_early`). Pay geri verildi.
    DiedEarly,
}

impl Outcome {
    /// `web._err` anahtarı; açılan ve kuru başlatmada None.
    pub fn code(self) -> Option<&'static str> {
        match self {
            Outcome::NoProc => Some("start_no_proc"),
            Outcome::DiedEarly => Some("start_died_early"),
            Outcome::Opened | Outcome::DryRun => None,
        }
    }
}

/// Başarılı `spawn_session` + bekleme.
#[must_use = "bekçi kısa ömürlü süreçte join edilmeli; sonuç web yanıtına çevrilmeli"]
pub struct StartReport<T> {
    /// `new`, `resume:<id[:8]>`, kuru koşuda `[dry-run] ...`.
    pub kind: String,
    pub outcome: Outcome,
    /// `after_spawn` kancasının dönüşü (güven diyaloğu sonucu); kuru koşuda çağrılmaz.
    pub after: Option<T>,
    pub watchdog: Option<Watchdog>,
}

impl<T> StartReport<T> {
    /// Açılan oturumda `web._start` yanıtı `{"ok": true, "kind": ...}`; kuru koşuda aynısı (Python `_start`ta kuru kip
    /// yok, `rc --dry-run` satırı `kind`). Açılmayanlarda None: çağıran [`Outcome::code`] ile i18n yanıtını kurar.
    pub fn web_answer(&self) -> Option<Value> {
        match self.outcome {
            Outcome::Opened | Outcome::DryRun => Some(json!({"ok": true, "kind": self.kind})),
            Outcome::NoProc | Outcome::DiedEarly => None,
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for StartReport<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartReport")
            .field("kind", &self.kind)
            .field("outcome", &self.outcome)
            .field("after", &self.after)
            .field("watchdog", &self.watchdog.is_some())
            .finish()
    }
}

/// [`start`] hatası.
#[derive(Debug)]
pub enum StartError {
    /// `guard.lock` alınamadı; spawn denenmedi, pay alınmadı.
    Lock(GuardLockError),
    /// `spawn_session` hatası; pay geri verildi.
    Spawn(SpawnFailure),
}

impl StartError {
    /// `web._start` yanıtı: kilit zaman aşımı `{"ok": false, "error": <metin>}`, spawn reddi `ucli_cost.refusal(e)`
    /// ([`crate::cost::refusal`]: tavan reddinde `code`, `today_usd`, `cap_usd`). Python'un yakalamadığı istisnalar
    /// (kilit `PermissionError`/`OSError`, spawn `OSError`/`RuntimeError`) için None: çağıranın genel hata yolu.
    pub fn web_answer(&self) -> Option<Value> {
        match self {
            StartError::Lock(e @ GuardLockError::Timeout(_)) => {
                Some(json!({"ok": false, "error": e.to_string()}))
            }
            StartError::Lock(_) => None,
            StartError::Spawn(f) => f.web_refusal(),
        }
    }
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Lock(e) => write!(f, "{e}"),
            StartError::Spawn(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for StartError {}

/// Kilit TUTULURKEN spawn + bekleme. `_guard` yalnız kanıttır: kilitsiz çağrı derlenmez. `after_spawn(kind)` spawn'dan
/// hemen sonra, beklemeden önce (güven diyaloğu) çağrılır.
pub fn start_locked<T>(
    _guard: &GuardLock,
    deps: &SpawnDeps<'_>,
    launcher: &crate::spawn_exec::Launcher,
    req: &StartRequest,
    timing: StartTiming,
    after_spawn: impl FnOnce(&str) -> T,
) -> Result<StartReport<T>, SpawnFailure> {
    let Started { kind, watchdog } = match spawn_session(deps, launcher, req) {
        Ok(s) => s,
        Err(f) => {
            if let SpawnFailure::Refused { error, .. } = &f {
                launcher.diag.log(&Diag {
                    event: "start_refused",
                    fields: vec![
                        ("name", json!(req.name)),
                        ("cli", json!(req.cli)),
                        (
                            "reason",
                            json!(error.0.chars().take(200).collect::<String>()),
                        ),
                    ],
                });
            }
            return Err(f);
        }
    };
    if req.dry_run {
        return Ok(StartReport {
            kind,
            outcome: Outcome::DryRun,
            after: None,
            watchdog,
        });
    }
    let clock = launcher.clock.as_ref();
    let t_spawn = clock.monotonic();
    let after = after_spawn(&kind);
    let mut outcome = if wait_stable(deps.scan, clock, &req.name, timing.wait, timing.stable_for) {
        Outcome::Opened
    } else {
        Outcome::NoProc
    };
    if outcome == Outcome::Opened {
        let left = timing.early_death - (clock.monotonic() - t_spawn);
        if died_within(deps.scan, clock, &req.name, left) {
            outcome = Outcome::DiedEarly;
        }
    }
    if outcome != Outcome::Opened {
        deps.cost.release(&req.name);
    }
    Ok(StartReport {
        kind,
        outcome,
        after: Some(after),
        watchdog,
    })
}

/// `guard.lock`u (`lock`: None = canlı yol `cops_state::paths::guard_lock`) `lock_timeout` içinde alır, [`start_locked`]
/// yapar ve kilidi DÖNMEDEN bırakır (Python `with` bloğu). Kilit alınamazsa spawn denenmez.
pub fn start<T>(
    lock: Option<&Path>,
    lock_timeout: Duration,
    deps: &SpawnDeps<'_>,
    launcher: &crate::spawn_exec::Launcher,
    req: &StartRequest,
    timing: StartTiming,
    after_spawn: impl FnOnce(&str) -> T,
) -> Result<StartReport<T>, StartError> {
    let guard = match lock {
        Some(p) => GuardLock::acquire_at(p, lock_timeout),
        None => GuardLock::acquire(lock_timeout),
    }
    .map_err(StartError::Lock)?;
    let out = start_locked(&guard, deps, launcher, req, timing, after_spawn);
    drop(guard);
    out.map_err(StartError::Spawn)
}
