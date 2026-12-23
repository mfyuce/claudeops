//! Açılış kurtarması (`web_orch.recover_at_boot`): önceki süreçte yarım kalan koşular (iş parçacığı restart'la öldü) `failed`
//! olur; aksi halde sonsuza `working` görünürler.
//!
//! `front_orch` açıkken bile koşu Python'da olabilir (`force_proxy`, imzalı iletim, vekile bırakılan gövde). Bu yüzden Rust'ın
//! başlattığı koşu dizinine [`OWNER_FILE`] konur ve copsd yalnız onları kapatır; Python kendi koşularını kendi açılışında kapatır
//! (başlatan copsd süreci yaşamıyorsa işaretliyi de: ön kapı tümden kapatılınca copsd bir daha açılmaz).
//!
//! Uçlar koşu sürerken taraf değiştirebilir: `force_proxy` sonrası Python'a gelen iptal [`CANCEL_FILE`] ile buraya ulaşır
//! ([`with_cancel_watch`]), Rust'a gelen ama Python'da süren koşunun isteği Python'a bırakılır ([`runs_in_python`]).

use crate::dispatch::write_private;
use crate::guards::is_open;
use crate::runner::{outcome_none, set_fields};
use crate::OrchState;
use cops_orch_store::OrchStore;
use cops_state::Json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

/// Koşu dizininde (`runs/<id>/`) "bu koşunun iş parçacığı copsd'de" işareti (0600; içerik `<pid> <starttime>`).
pub const OWNER_FILE: &str = "copsd.owner";
/// Koşu dizininde Python'un bıraktığı iptal isteği (`web_orch.cancel_run`).
pub const CANCEL_FILE: &str = "copsd.cancel";
/// [`CANCEL_FILE`] yoklama aralığı (üretim).
pub const CANCEL_POLL: Duration = Duration::from_secs(1);
/// Python `list_runs(100)`.
pub(crate) const SCAN_LIMIT: usize = 100;

/// Bu sürecin kimliği: `<pid> <starttime>` (Python yaşayıp yaşamadığına bakar). Okunamazsa boş (Python canlı sayar).
fn owner_tag() -> String {
    std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|raw| cops_procscan::procfs::parse_stat(&raw))
        .map(|st| format!("{} {}", std::process::id(), st.starttime))
        .unwrap_or_default()
}

/// Koşuyu Rust'ın başlattığını işaretler (iş parçacığı açılmadan ÖNCE çağrılır).
pub fn mark_owned(store: &OrchStore<'_>, run_id: &str) -> Result<(), String> {
    let d = store.run_dir(run_id)?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    write_private(&d.join(OWNER_FILE), &owner_tag()).map_err(|e| e.to_string())
}

/// Koşuyu Rust mı başlattı.
pub fn is_owned(store: &OrchStore<'_>, run_id: &str) -> bool {
    store
        .run_dir(run_id)
        .is_ok_and(|d| d.join(OWNER_FILE).is_file())
}

/// Koşu açık ama iş parçacığı bu süreçte değil, Python'da: iptal ve itilen sonuç orada karşılık bulur.
pub fn runs_in_python(store: &OrchStore<'_>, state: &OrchState, run_id: &str) -> bool {
    state.cancel_flag(run_id).is_none()
        && !is_owned(store, run_id)
        && store.load_run(run_id).is_some_and(|run| is_open(&run))
}

/// `body` sürerken [`CANCEL_FILE`]ı `every` aralığıyla yoklar, görünce `cancel`ı kurar. İzleyici `body` bitince (panikte de)
/// durur; açılamazsa koşu yine çalışır (yalnız Python üzerinden iptal edilemez).
pub fn with_cancel_watch<R>(
    store: &OrchStore<'_>,
    run_id: &str,
    cancel: &AtomicBool,
    every: Duration,
    body: impl FnOnce() -> R,
) -> R {
    let Ok(dir) = store.run_dir(run_id) else {
        return body();
    };
    let file = dir.join(CANCEL_FILE);
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    std::thread::scope(|sc| {
        let watcher = std::thread::Builder::new().name("orch-cancel".into());
        let _ = watcher.spawn_scoped(sc, move || loop {
            if file.is_file() {
                cancel.store(true, Ordering::SeqCst);
                return;
            }
            // gönderen düşünce (`Disconnected`) koşu bitmiştir
            if stop_rx.recv_timeout(every) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        });
        let _stop = stop_tx;
        body()
    })
}

/// İşaretli koşu var mı (belge okumadan): hiç Rust koşusu olmamış kurulumda kurtarma depoyu açmaz.
pub fn any_owned(store: &OrchStore<'_>) -> bool {
    std::fs::read_dir(store.runs_dir())
        .is_ok_and(|rd| rd.flatten().any(|e| e.path().join(OWNER_FILE).is_file()))
}

/// Açık durumda kalmış, `owned` olan ve bu süreçte etkin OLMAYAN koşuları `failed` yazar; her biri için `on_interrupted`.
/// Yazım hatası taramayı keser (Python'da istisna `run`a çıkar).
pub fn recover_at_boot(
    store: &OrchStore<'_>,
    state: &OrchState,
    now: f64,
    owned: &dyn Fn(&str) -> bool,
    on_interrupted: &dyn Fn(&str),
) -> Result<(), String> {
    let active = state.active_run();
    for mut run in store.list_runs(SCAN_LIMIT) {
        let Some(id) = run.get("id").and_then(Json::as_str).map(String::from) else {
            continue;
        };
        if !is_open(&run) || active.as_deref() == Some(id.as_str()) || !owned(&id) {
            continue;
        }
        set_fields(
            &mut run,
            vec![
                ("status", Json::from("failed")),
                ("outcome", outcome_none("interrupted by restart").to_json()),
                ("updated_at", Json::Float(now)),
            ],
        );
        store.save_run(&run)?;
        on_interrupted(&id);
    }
    Ok(())
}
