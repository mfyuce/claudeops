//! Açılış kurtarması (`web_orch.recover_at_boot`): önceki süreçte yarım kalan koşular (iş parçacığı restart'la öldü) `failed`
//! olur; aksi halde sonsuza `working` görünürler.
//!
//! `front_orch` açıkken bile koşu Python'da olabilir (`force_proxy`, imzalı iletim, vekile bırakılan gövde). Bu yüzden Rust'ın
//! başlattığı koşu dizinine [`OWNER_FILE`] konur ve copsd yalnız onları kapatır; Python kendi koşularını kendi açılışında kapatır.

use crate::dispatch::write_private;
use crate::guards::OPEN_RUN_STATUSES;
use crate::runner::{outcome_none, set_fields};
use crate::OrchState;
use cops_orch_store::OrchStore;
use cops_state::Json;

/// Koşu dizininde (`runs/<id>/`) "bu koşunun iş parçacığı copsd'de" işareti (boş dosya, 0600).
pub const OWNER_FILE: &str = "copsd.owner";
/// Python `list_runs(100)`.
const SCAN_LIMIT: usize = 100;

/// Koşuyu Rust'ın başlattığını işaretler (iş parçacığı açılmadan ÖNCE çağrılır).
pub fn mark_owned(store: &OrchStore<'_>, run_id: &str) -> Result<(), String> {
    let d = store.run_dir(run_id)?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    write_private(&d.join(OWNER_FILE), "").map_err(|e| e.to_string())
}

/// Koşuyu Rust mı başlattı.
pub fn is_owned(store: &OrchStore<'_>, run_id: &str) -> bool {
    store
        .run_dir(run_id)
        .is_ok_and(|d| d.join(OWNER_FILE).is_file())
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
        let open = matches!(run.get("status"), Some(Json::Str(s)) if OPEN_RUN_STATUSES.contains(&s.as_str()));
        let Some(id) = run.get("id").and_then(Json::as_str).map(String::from) else {
            continue;
        };
        if !open || active.as_deref() == Some(id.as_str()) || !owned(&id) {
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
