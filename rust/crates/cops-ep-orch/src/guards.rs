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

/// Açık koşuların kimlikleri (dosya adına göre azalan sıra; yalnız nesne olan, `id` metin olan kayıtlar).
/// `limit` taraması sınırsızdır: `runs/` boyutu kullanıcı verisidir ama bekçi hiçbir açık koşuyu atlamamalı.
pub fn open_runs(store: &OrchStore<'_>) -> Vec<String> {
    store
        .list_runs(usize::MAX)
        .iter()
        .filter(|r| {
            matches!(r.get("status"), Some(Json::Str(s)) if OPEN_RUN_STATUSES.contains(&s.as_str()))
        })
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
