//! Reviewer HTTP yüzünün dışa tek kapısı: `copsd` (steward çekirdeğine bağlanamaz, docs/rs-b0 R1) yalnız bu trait'i bilir; gerçek
//! uygulama `cops-review-wire`da (`Http` + `RemoteOps` + kimlik başına `Reviewer`). Gömen ikili (copsd-ent) `copsd::Hooks::review`
//! ile verir. `None` / [`ExportOutcome::Python`] = istek Python'a, hiçbir şey yazılmadı.
use cops_state::json::Json;

/// `review/export` sonucu (`RemoteOps::export_findings` -> [`crate::remote::ExportFlow`] ile aynı üç kol).
#[derive(Debug, Clone, PartialEq)]
pub enum ExportOutcome {
    /// Yanıt hazır (başarı ya da hata).
    Done(Json),
    /// Yerel proje: yerel kol (`cops-ep-steward`) işler.
    Local,
    /// Rust sürdüremez: Python.
    Python,
}

pub trait ReviewFront: Send + Sync + std::fmt::Debug {
    /// GET `review/state|live|chat|runs` (`qs` = `parse_qs`, boş değerler atılmış).
    fn get(&self, path: &str, qs: &[(String, String)]) -> Option<Json>;
    /// POST `review/run|cancel|verify|pool`(`disable|remove|only`). Yazan yanıttan sonra çağıran `/ws` uyandırır.
    fn post(&self, path: &str, body: &Json, qs: &[(String, String)]) -> Option<Json>;
    /// POST `review/export`: UZAK projede önce bu çağrılır.
    fn export(&self, body: &Json, qs: &[(String, String)]) -> ExportOutcome;
    /// Açık koşu (`guards::open_runs`) var mı: geri dönüş (`force_proxy`) YALNIZ `false` iken güvenlidir.
    fn open_runs(&self) -> bool;
}
