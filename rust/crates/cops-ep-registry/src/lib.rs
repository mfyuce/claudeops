//! C5a kayıt yazımı: roster.tsv/models.tsv + labels.json yazan uçların saf çekirdeği (HTTP bağı C0 sonrası).
//! İSKELET (6 Ara rs-prov): her işlev `NOT_IMPLEMENTED` döner; `tests/parity_registry.rs` Python kehaneti ile kırmızıdır.
//! Sözleşme ve eşleme tablosu: docs/rs-ep-registry.md.
pub mod err;
use cops_state::{Json, StateDocs};

/// Uç yanıtı: HTTP durumu + gövde + (varsa) K5 olay adı (`authz.EVENT_PATHS`; başarıda yanıttan ÖNCE yayılır).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Json,
    pub event: Option<&'static str>,
}

/// Çağıranın sağladığı dış bilgi (tarama ve sağlayıcı bilgisi bu crate'te YOK).
pub struct Ctx<'a> {
    pub docs: &'a StateDocs,
    /// `Accept-Language`ten çözülen dil ("en" dışı hepsi tr).
    pub lang: &'a str,
    /// Canlı süreçlerin `(ad, taban ad)` listesi (`find_sessions(measure_cpu=False)`).
    pub running: &'a [(String, String)],
    /// `default_model_for(get_provider(cli))`.
    pub default_model: &'a dyn Fn(&str) -> String,
    /// `get_provider(cli).resolve_resume_id(cwd)` dolu mu (eski klasörde konuşma geçmişi var mı).
    pub has_history: &'a dyn Fn(&str, &str) -> bool,
}

pub const NOT_IMPLEMENTED: u16 = 501;

fn todo() -> Reply {
    Reply {
        status: NOT_IMPLEMENTED,
        body: Json::Null,
        event: None,
    }
}

/// `POST /api/register` (`_register_project`).
pub fn register(_c: &Ctx, _body: &Json) -> Reply {
    todo()
}

/// `POST /api/edit` (`_edit_project`).
pub fn edit(_c: &Ctx, _body: &Json) -> Reply {
    todo()
}

/// `POST /api/retire` kütüğü: hedef için canlı süreç YOKSA yazımı yapar. `None` = süreç var ya da belirsiz ad: Python'a
/// bırakılır (öldürme C5c semantiği).
pub fn retire_idle(_c: &Ctx, _name: &str) -> Option<Reply> {
    None
}

/// `POST /api/reactivate`in başlatmadan ÖNCEKİ kısmı: hata yanıtı ya da `None` (iki TSV'de `#` kalktı; `_start` C5b).
pub fn reactivate_toggle(_c: &Ctx, _name: &str) -> Option<Reply> {
    Some(todo())
}

/// `POST /api/labels` (`labels.api_action`; insan-yalnız kapısı çağıranda, `host` alanı yok sayılır).
pub fn labels(_docs: &StateDocs, _body: &Json) -> Reply {
    todo()
}
