//! C5b/C5c oturum yaşam döngüsü: KARAR çekirdeği (planlayıcı). Gerçek `spawn_session`, `kill_session_and_parent`, trust diyaloğu,
//! guard kilidi ve bekleme döngüleri BURADA YOK: planlayıcı, uygulayıcının sırayla yapacağı çağrıları (`Call`) ve yanıtı üretir;
//! uygulayıcı (cops-providers + copsd) ayrı iş. İSKELET (6 Ara rs-prov): her işlev `Plan::unimplemented()` döner.
//! Sözleşme: docs/rs-ep-session.md.
use cops_state::{Json, StateDocs};

/// Taramadan canlı süreç (`find_sessions(measure_cpu=False)` alanlarının kullanılanı).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub name: String,
    pub base: String,
    pub pid: u32,
    pub cwd: String,
    pub cli: String,
}

/// Uygulayıcının SIRAYLA yapacağı yan etki (Y6 çağrı günlüğü: iki dilde aynı sıra).
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    /// `spawn_session(**kw)`: alanlar Python anahtar adlarıyla, değerler `str()` biçiminde (`None`, `False`).
    Spawn(Vec<(String, String)>),
    /// `kill_session_and_parent(pid, grace=KILL_GRACE_SECONDS, name=...)` (YALNIZ tam çözülmüş hedef; `pkill`/süreç ağacı YOK).
    Kill { pid: u32, name: String },
    /// `web_agents.parent_closed(ad)` (ucli çocuk ajanları).
    ParentClosed(String),
}

pub struct Ctx<'a> {
    pub docs: &'a StateDocs,
    pub lang: &'a str,
    pub running: &'a [Proc],
    /// Sağlayıcı bilgisi (çağıranda): varsayılan model ve effort.
    pub default_model: &'a dyn Fn(&str) -> String,
    pub default_effort: &'a dyn Fn(&str) -> String,
}

/// Planlayıcı çıktısı: sırayla yapılacak çağrılar + (başarı varsayımıyla) yanıt. Dosya yazımları (TSV `#`) planlayıcıda YAPILIR
/// (C5a ile aynı kilit), süreç yan etkileri yalnız `calls`ta.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub calls: Vec<Call>,
    pub reply: Json,
    pub implemented: bool,
}

impl Plan {
    pub fn unimplemented() -> Plan {
        Plan {
            calls: vec![],
            reply: Json::Null,
            implemented: false,
        }
    }
}

/// `POST /api/start` (`_start`; ucli maliyet payı, güven diyaloğu, bekleme ve `mark_started` uygulayıcıda).
pub fn plan_start(_c: &Ctx, _body: &Json) -> Plan {
    Plan::unimplemented()
}

/// `POST /api/stop` düz kol (`_stop`; `ho:true`/`force` ayrımı ve `human_stop_with_ho` çağıranda).
pub fn plan_stop(_c: &Ctx, _body: &Json) -> Plan {
    Plan::unimplemented()
}

/// `POST /api/close` (`_close_project`: hafif kapat = `models.tsv` yorumu, roster AKTİF kalır).
pub fn plan_close(_c: &Ctx, _body: &Json) -> Plan {
    Plan::unimplemented()
}

/// `POST /api/retire` süreç kolu (`_retire`: öldür + iki TSV yorumu). C5a `retire_idle` yalnız süreçsiz hali.
pub fn plan_retire(_c: &Ctx, _body: &Json) -> Plan {
    Plan::unimplemented()
}
