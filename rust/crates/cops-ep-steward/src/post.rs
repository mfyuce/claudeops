//! C4 (dalga 3) HAZIRLIK: `/api/steward/*` POST uçlarından BELGE sınıfı (D) için Rust işleyici arayüzü. HENÜZ UYGULANMADI:
//! [`handle`] her yolda `None` döner (= istek Python'a). Kırmızı testler `tests/post_d.rs` (`#[ignore]`, `--ignored` ile koşar);
//! uygulama ve `copsd`e bağlama C0 (`RouteTable::post`) + C3 sonrası. Sınıflama: `docs/rs-ep-steward.md` bölüm 12-13.
//! Çalışma zamanı ilkeleri (Y1-Y6, `docs/rust-wave3-plan.md`): Python `steward_lock` ile AYNI `flock` dosyası, yazım
//! `StateDocs` (files|dual|db) üzerinden, `log_event` satırı Python biçiminde.
use cops_state::{Json, StateDocs};

/// Belge sınıfı POST yolları (bölüm 12 D sınıfı; `service/add` D+ olarak ayrıldı: sahiplik indeksi ister).
pub const D_PATHS: [&str; 8] = [
    "/api/steward/loop-reset",
    "/api/steward/idea",
    "/api/steward/job/ack",
    "/api/steward/service/rm",
    "/api/steward/review/finding",
    "/api/steward/review/bulk",
    "/api/steward/review/lesson",
    "/api/steward/panic",
];

/// Belirlenimli saat/kimlik kaynağı: Python tarafında `time.time`, `time.strftime`, `steward._new_id` aynı değerlere sabitlenir.
#[derive(Debug, Clone)]
pub struct Clock {
    /// `time.time()`.
    pub now: f64,
    /// `time.strftime("%Y-%m-%dT%H:%M:%S")` (günlük satırı `ts`, PANIC dosyası).
    pub stamp: String,
    /// `_new_id(prefix)` = `prefix + id_suffix`.
    pub id_suffix: String,
}

/// `Some(yanıt)` = Rust cevapladı ve yazdı; `None` = Python'a bırak (hiçbir şey yazılmadan).
pub fn handle(
    _docs: &StateDocs,
    _path: &str,
    _raw_query: &str,
    _body: &Json,
    _clock: &Clock,
) -> Option<Json> {
    None
}
