//! Dilim 75 (R1-04): `cops-stewardd`nin `/api/steward/*` POST yüzü ([`handle_engine`]). `copsd` kancalarıyla AYNI işleyiciler, tek fark
//! K1: burada yalnız bayrağı `rust` olan kimlik işlenir (`Side::Engine`), ön kapıda yalnız olmayan. Python `rust` kimliği zaten
//! `engine_rust` ile reddeder; bir yazım iki motorda birden uygulanamaz.
//!
//! Üç sonuç var ([`EngineOut`]). Python'a bırakma (`Pass`) YALNIZ hiçbir şey yazılmadıysa söylenir: yazdıktan sonra vazgeçen işleyici
//! `Partial`dır, istek yinelenmez.
//!
//! Python'a bırakılanlar ([`engine_serves`], [`engine_passes`]) ve nedenleri:
//! - `tick`, `tour`: motorun ana döngüsündeki kaynaklar (kilit, olgular) istek iş parçacığında yok;
//! - `shutdown` başlatma, kapatmayı ilerleten adım bağlı değilse ([`EnginePorts::shutdown`]) ya da kapsamda uzak host'lu proje varsa
//!   (uzak devir/durdurma Rust'ta yok): başlatılan kapatma hiç bitmez ve `engine::tick_gate` motoru durdururdu. Durum sorusu hep sunulur;
//! - `config ask_gate` (`off` dışı): `tick_gate` motoru durdururdu (Rust'ta `steward_ask` kancası yok);
//! - `identity/remove`, hedef Rust motorundaysa: motor hedefin kilidini tutuyor;
//! - `brain`, `up`: beyin kapısı bağlı değilse;
//! - `review/*`: reviewer işleri Python sürecinin belleğinde; `panic`: makine geneli, K1 istisnası.
use super::*;
use crate::ctlports::CtlPorts;
use crate::setports::SetPorts;

/// `cops-stewardd`nin gerçek kapıları (istek başına).
pub struct EnginePorts<'a> {
    /// `_resolved_local_name(ad, sid)`; yalnız `skip` çağırır (canlı tarama tembel).
    pub resolve: &'a dyn Fn(&str, &str) -> Option<String>,
    pub scan: Option<&'a cops_procscan::Config>,
    pub set: &'a dyn SetPorts,
    pub ctl: &'a dyn CtlPorts,
    /// Beyin başlat/durdur kapısı bağlı mı.
    pub brain: bool,
    /// Motor döngüsü başlatılan kapatmayı ilerletebiliyor mu (`sidebind::shutdown_round`: oturum kapıları bağlı).
    pub shutdown: bool,
}

#[derive(Debug, PartialEq)]
pub enum EngineOut {
    /// İşlendi (ret yanıtları dahil).
    Reply(Json),
    /// Bu istek bizim değil ya da Python eşliği yok; HİÇBİR ŞEY yazılmadı.
    Pass,
    /// İşleyici yazdıktan sonra vazgeçti: hata dön, Python'a YİNELEME.
    Partial,
}

const NOT_SERVED: [&str; 3] = [
    "/api/steward/panic",
    "/api/steward/tick",
    "/api/steward/tour",
];

/// Yol `cops-stewardd`de sunuluyor mu (gövdeye bağlı istisnalar: [`engine_passes`]).
pub fn engine_serves(path: &str) -> bool {
    !NOT_SERVED.contains(&path)
        && !path.starts_with("/api/steward/review/")
        && (D_PATHS.contains(&path)
            || D_PLUS_PATHS.contains(&path)
            || SET_PATHS.contains(&path)
            || CTL_PATHS.contains(&path))
}

/// İstenen kapatmanın kapsamı (`only`, yoksa kimliğin bütün projeleri) yalnız yerel mi. Okunamayan kayıt = hayır.
fn shutdown_is_local(docs: &StateDocs, data: &Map, raw_query: &str) -> bool {
    let local = || {
        let only = control::only_list(data.get("only"))?;
        let sid = resolve_sid(docs, data, raw_query)?;
        let projects = store::load(docs, &store::root(docs, &sid).join("projects.json"))?;
        let empty = Map::new();
        let projects = projects
            .as_ref()
            .and_then(Json::as_object)
            .unwrap_or(&empty);
        Some(
            projects
                .iter()
                .filter(|(n, _)| only.is_empty() || only.contains(n))
                .all(|(_, p)| {
                    let host = pycompat::str_or_empty(p.as_object().and_then(|p| p.get("host")));
                    matches!(pycompat::strip(&host), "" | "local")
                }),
        )
    };
    local() == Some(true)
}

/// Gövdeye göre Python'a bırakılan istekler (yazmadan önce). Beynin isteği burada elenmez: işleyici onu yazmadan reddeder.
fn engine_passes(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    data: &Map,
    ports: &EnginePorts<'_>,
) -> bool {
    let brain_wired = ports.brain;
    let by_brain = data.get("actor").and_then(Json::as_str) == Some("brain");
    match path {
        "/api/steward/shutdown" => {
            !by_brain
                && !data.get("status").is_some_and(Json::truthy)
                && !(ports.shutdown && shutdown_is_local(docs, data, raw_query))
        }
        "/api/steward/config" => {
            !by_brain
                && text(data, "key") == "ask_gate"
                && pycompat::lower(pycompat::strip(&text(data, "value"))) != "off"
        }
        "/api/steward/identity/remove" => {
            let target = pycompat::strip(&text(data, "target")).to_string();
            !by_brain && engine_is_rust(docs, &target) != Some(false)
        }
        "/api/steward/brain" => !brain_wired,
        "/api/steward/up" => {
            !by_brain && !brain_wired && !data.get("no_brain").is_some_and(Json::truthy)
        }
        _ => false,
    }
}

/// `engine=rust` kimliğin POST'u. Çağıran kimliğin motor kilidini (bu süreç) ayrıca denetler.
pub fn handle_engine(
    docs: &StateDocs,
    path: &str,
    raw_query: &str,
    body: &Json,
    clock: &Clock,
    ports: &EnginePorts<'_>,
) -> EngineOut {
    let empty = Map::new();
    let data = body.as_object().unwrap_or(&empty);
    if !engine_serves(path) || engine_passes(docs, path, raw_query, data, ports) {
        return EngineOut::Pass;
    }
    APPLIED.with(|a| a.set(false));
    let side = Side::Engine;
    let out = if D_PATHS.contains(&path) {
        handle_as(docs, path, raw_query, body, clock, side)
    } else if D_PLUS_PATHS.contains(&path) {
        handle_plus_as(
            docs,
            path,
            raw_query,
            body,
            clock,
            ports.resolve,
            ports.scan,
            side,
        )
    } else if SET_PATHS.contains(&path) {
        handle_set_as(docs, path, raw_query, body, clock, ports.set, side)
    } else {
        handle_ctl_as(docs, path, raw_query, body, clock, ports.ctl, side)
    };
    match out {
        Some(v) => EngineOut::Reply(v),
        None if APPLIED.with(std::cell::Cell::get) => EngineOut::Partial,
        None => EngineOut::Pass,
    }
}

/// İsteğin kimliği (`_ctx_for`), yalnız bayrağı `rust` ise.
pub fn engine_sid(docs: &StateDocs, raw_query: &str, body: &Json) -> Option<String> {
    let empty = Map::new();
    let sid = resolve_sid(docs, body.as_object().unwrap_or(&empty), raw_query)?;
    engine_is_rust(docs, &sid)?.then_some(sid)
}
