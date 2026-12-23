//! Açılış/geri dönüş bekçileri (C6c dilim 6): copsdev'in `front_orch`/`front_ucli_approvals` etkinleştirme ve geri dönüş
//! betiği ÖNCE bunları sorar. Saf okuma; hiçbir şey yazmaz, hiçbir süreç başlatmaz.
//!
//! - [`open_runs`]: diskte `briefing|working|deciding` koşular (rota Python'dan Rust'a ya da geri geçerken bellek durumu
//!   bölünür: açık koşu varken geçiş koşuyu yetim bırakır).
//! - [`open_resumes`]: onay defterinde `resuming` kayıtlar (sürdürme süreci/iş parçacığı bir tarafta yaşıyor; geçiş onu keser).

use cops_orch_store::OrchStore;
use cops_providers::pyjson::Py;
use cops_providers::real::approval::ApprovalStore;
use cops_state::Json;

/// `OrchState::reserve`un "etkin" saydığı durumlar.
pub const OPEN_RUN_STATUSES: [&str; 3] = ["briefing", "working", "deciding"];

/// Kayıt açık durumda mı.
pub fn is_open(run: &Json) -> bool {
    matches!(run.get("status"), Some(Json::Str(s)) if OPEN_RUN_STATUSES.contains(&s.as_str()))
}

/// Canlı koşunun iki kaydı arasındaki en uzun sessizlik: bir işçi süresi + bu pay (sn).
const SILENCE_MARGIN: f64 = 300.0;

/// Diskte CANLI görünen bir koşu (`except` dışında): açık durumda ve son kaydından bu yana bir işçi süresi + pay geçmemiş.
/// Koşucu her turun sonunda kaydı yazar; daha uzun süre sessiz kalan kayıt yarım kalmış artıktır ve yeni koşuyu
/// engellemez (yoksa artık kayıt `start`ı sonsuza kapatırdı).
pub fn live_run(store: &OrchStore<'_>, except: Option<&str>, now: f64) -> Option<String> {
    fn num(r: &Json, k: &str) -> Option<f64> {
        match r.get(k) {
            Some(Json::Float(f)) => Some(*f),
            Some(Json::Int(i)) => Some(*i as f64),
            _ => None,
        }
    }
    let runs = store.list_runs(crate::recover::SCAN_LIMIT);
    runs.iter()
        .filter(|r| is_open(r))
        .filter(|r| {
            let quiet =
                num(r, "worker_timeout").unwrap_or(crate::start::DEFAULT_WORKER_TIMEOUT_SECONDS);
            num(r, "updated_at").is_some_and(|t| now - t <= quiet + SILENCE_MARGIN)
        })
        .filter_map(|r| r.get("id").and_then(Json::as_str))
        .find(|id| Some(*id) != except)
        .map(String::from)
}

/// Açık koşuların kimlikleri (dosya adına göre azalan sıra; yalnız nesne olan, `id` metin olan kayıtlar).
/// `limit` taraması sınırsızdır: `runs/` boyutu kullanıcı verisidir ama bekçi hiçbir açık koşuyu atlamamalı.
pub fn open_runs(store: &OrchStore<'_>) -> Vec<String> {
    store
        .list_runs(usize::MAX)
        .iter()
        .filter(|r| is_open(r))
        .filter_map(|r| match r.get("id") {
            Some(Json::Str(id)) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// `resuming` onay koşularının `run_key`leri (anahtara göre sıralı). Defter okunamaz/yoksa boş (Python `_load_index` gibi).
pub fn open_resumes(approvals: &ApprovalStore) -> Vec<String> {
    approvals
        .list_runs("", true)
        .iter()
        .filter(|row| row.get("state").and_then(Py::as_str) == Some("resuming"))
        .filter_map(|row| row.get("run_key").and_then(Py::as_str).map(String::from))
        .collect()
}
