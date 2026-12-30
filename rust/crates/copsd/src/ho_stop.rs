//! B15 rota satırı: `POST /api/stop` `ho:true` ("devir + kapat" arka plan işi) ve `GET /api/stop/status`. VARSAYILAN KAPALI: YALNIZ
//! durum dizininde [`ACTIVATION_FILE`] varsa, tek kullanıcı kipinde ve gömen ikili [`crate::Hooks::ho_stop`] verdiyse kaydedilir
//! (çekirdek `copsd` tek başına bir şey kaydetmez: gerçek gövde `cops-ho-stop-hook`, motoru (`cops-steward-engine` ->
//! `cops-steward-core` -> serde_json `preserve_order`) taşır, `copsd`e BAĞLANAMAZ, docs/rs-b0 R1; kalıp [`crate::review`]).
//!
//! KAYIT SIRASI (`POST /api/stop`): rota tablosunda aynı yöntem + yol İKİ KEZ kaydedilemez (`RouteTable::post` yinelenende açılışta
//! PANİKLER; `post_also` yok) ve aday kanca [`RouteHook::route`]'u `Some` derse istek ONA gider, sıradaki adaya düşmez. Bu yüzden
//! `session_hook`un `force`/`exact` kolu (`front_session_close`) ile bu kanca TEK kayıtta birleşir: [`HoStopPostHook`] `/api/stop`u
//! sahiplenir, gövdeyi bir kez okur ve
//! 1. `ho:true` + yerel + vekilsiz + tek kullanıcı ise [`HoStopFront::post_stop`]a verir (`None` = Python; `session_hook` zaten
//!    `ho:true`da `None` verir, bu yüzden ikisi çakışmaz),
//! 2. aksi halde (`ho` yok/`false`, `force`/`exact` kolu, uzak `host`, `x-cops-fwd`) isteği AYNEN `session_hook`a bırakır
//!    (`front_session_close` kapalıysa `None` = Python).
//!
//! Yan etkiler: `ho` yanıtında `/ws` uyandırması YOK (Python `_json`, `_json_notify` değil; iş durumu `notify_status_changed`ı işin
//! kendisi çağırır) ve K5 olayı YOK (`closed` olayını iş `HoRuntime::emit_event` ile gerçek kapanışta yollar): [`HoStopPostHook::event_for`]
//! `ho` yanıtlarını süzer, `session_hook` yanıtlarını olduğu gibi geçirir.
//!
//! Geri dönüş: dosyayı sil + restart (yalnız hiç `ho` işi `pending` değilken: iş parçacığı süreçle ölür, kapatma HİÇ yapılmaz) ya da
//! `front_force_proxy`ye `/api/stop` + `/api/stop/status` + SIGHUP (tüm istek Python'a; Python'da iş tablosu boştur).
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteEvent, RouteHook, RouteRequest, RouteResponse};
use cops_state::Json;
use std::sync::Arc;
use std::time::Duration;

use crate::routes::RouteCtx;
use crate::session_hook::{json_reply, local_host, MAX_JSON_BODY_BYTES};

/// `front_*` kalıbı: dosya VARSA uçlar açılır (açılışta bir kez bakılır).
pub const ACTIVATION_FILE: &str = "front_ho_stop_local";
pub const STOP_PATH: &str = cops_session_svc::STOP_PATH;
pub const STATUS_PATH: &str = "/api/stop/status";

/// `cops_ho_stop_hook::HoStopHook` için `copsd` tarafı ince kapı (`copsd` o crate'e bağlanamaz). Bağlayıcı (copsd-ent):
/// `HoStopHook::post_stop(..).map(|r| (r.status, r.body))` ve `get_status(q)` -> `(r.status, r.body)`.
pub trait HoStopFront: Send + Sync + std::fmt::Debug {
    /// `POST /api/stop`, ayrıştırılmış JSON NESNE gövdesi (`ho` `true`, `host` yerel). `principal`: istek yapanın kimliği (tek
    /// kullanıcıda `None`). `None` = bu kanca cevaplamaz, HİÇBİR yan etki yapılmadı: istek Python'a gider.
    fn post_stop(&self, body: &Json, principal: Option<&str>) -> Option<(u16, Json)>;
    /// `GET /api/stop/status` (`query` = `?` sonrası ham sorgu dizesi). `state: "none"` = bu tabloda o anahtar için iş YOK
    /// ([`HoStopGetHook`] isteği Python'a bırakır).
    fn get_status(&self, query: &str) -> (u16, Json);
}

/// Fabrikaya verilen süreç içi nesneler: `session_hook` ile PAYLAŞILAN oturum çekirdeği (tek `SessionSvc`: aynı ad kilidi,
/// spawn çalışma zamanı, K14 fabrikası) ve `/ws` uyandırması (`web_ws.notify_status_changed`; iş durumu değişince panel hemen görür).
pub struct HoStopEnv {
    pub svc: Arc<cops_session_svc::SessionSvc>,
    pub wake: Arc<dyn cops_proxy::gate::WakeSink>,
}

/// [`crate::Hooks::ho_stop_factory`]: `None` = kurulamadı (neden fabrika içinde stderr'e); açılışta bir kez çağrılır.
#[derive(Clone)]
pub struct HoStopFactory(pub Arc<dyn Fn(HoStopEnv) -> Option<Arc<dyn HoStopFront>> + Send + Sync>);

impl std::fmt::Debug for HoStopFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HoStopFactory")
    }
}

/// Kayıt koşulu: dosya + tek kullanıcı + gömen ikili front verdi. Neden kapalıysa stderr'e (dosya yoksa sessiz).
pub fn active(ctx: &RouteCtx) -> Option<Arc<dyn HoStopFront>> {
    if !ctx.state_dir.join(ACTIVATION_FILE).is_file() {
        return None;
    }
    if ctx.multi_user {
        eprintln!("copsd: /api/stop ho:true Python'da: yerel uç yetki kancası takılı");
        return None;
    }
    let mut f = ctx.ho_stop.clone();
    if f.is_none() {
        if let Some(fac) = &ctx.ho_stop_factory {
            f = match ctx.shared_session_svc() {
                Ok(svc) => (fac.0)(HoStopEnv {
                    svc,
                    wake: ctx.wake.clone(),
                }),
                Err(why) => {
                    eprintln!(
                        "copsd: /api/stop ho:true Python'da: oturum çekirdeği kurulamadı: {why}"
                    );
                    return None;
                }
            };
        }
    }
    if f.is_none() {
        eprintln!("copsd: /api/stop ho:true Python'da: gömen ikili Hooks::ho_stop vermedi");
    }
    f
}

/// Yerel, vekilsiz, tek kullanıcı isteği mi (`x-cops-fwd*` başlığı başka panelden iletilmiş istektir).
fn ours(view: &RequestView, multi_user: bool) -> bool {
    !multi_user
        && !view
            .headers
            .iter()
            .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd"))
}

/// Gövdeyi `do_POST` gibi okur ama hata KARARI vermez: boş = `{}`, nesne değil / geçersiz = `None` (karar session_hook'ta ya da Python'da).
fn peek_object(req: &RouteRequest) -> Option<Json> {
    let bytes = req.body.as_ref().ok()?;
    let text = std::str::from_utf8(bytes).ok()?;
    let text = if text.trim().is_empty() { "{}" } else { text };
    match Json::parse(text) {
        Ok(v @ Json::Object(_)) => Some(v),
        _ => None,
    }
}

/// `ho` yanıtı mı (K5 olayı süzgeci): `begin`in yanıtları `pending` taşır ya da `name required` hatasıdır; `session_hook`un
/// `/api/stop` yanıtlarında `pending` YOKTUR.
fn is_ho_reply(resp: &RouteResponse) -> bool {
    let Ok(text) = std::str::from_utf8(&resp.body) else {
        return false;
    };
    let Ok(Json::Object(m)) = Json::parse(text) else {
        return false;
    };
    m.contains_key("pending") || m.get("error").and_then(Json::as_str) == Some("name required")
}

/// `POST /api/stop`: `ho:true` kolu + (varsa) `session_hook`un `force`/`exact` kolu TEK kayıtta.
pub struct HoStopPostHook {
    front: Arc<dyn HoStopFront>,
    /// `front_session_close` açıksa `SessionHook` (yoksa `None`: `ho` olmayan her istek Python'a).
    session: Option<Arc<dyn RouteHook>>,
    multi_user: bool,
}

impl HoStopPostHook {
    pub fn new(
        front: Arc<dyn HoStopFront>,
        session: Option<Arc<dyn RouteHook>>,
        multi_user: bool,
    ) -> HoStopPostHook {
        HoStopPostHook {
            front,
            session,
            multi_user,
        }
    }
}

impl RouteHook for HoStopPostHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        if view.method != "POST" || view.path != STOP_PATH {
            return None;
        }
        // Oturum kancasının sınırı/kararı önce (uzak `host` gövdede: `route` gövdeyi göremez); yoksa kendi kuralımız.
        self.session
            .as_ref()
            .and_then(|s| s.route(view))
            .or_else(|| ours(view, self.multi_user).then_some(MAX_JSON_BODY_BYTES))
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        // `may_pass_body` açık: vekil `handle_or_pass_body` çağırır; buraya gelinmez.
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn body_timeout(&self) -> Duration {
        self.session
            .as_ref()
            .map_or(cops_proxy::gate::ROUTE_BODY_TIMEOUT, |s| s.body_timeout())
    }

    fn timeout(&self) -> Duration {
        self.session
            .as_ref()
            .map_or(cops_proxy::gate::ROUTE_TIMEOUT, |s| s.timeout())
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async move {
            let ho = ours(&req.view, self.multi_user)
                .then(|| peek_object(&req))
                .flatten()
                .filter(|b| matches!(b.get("ho"), Some(Json::Bool(true))) && local_host(b));
            if let Some(body) = ho {
                let front = self.front.clone();
                let out = tokio::task::spawn_blocking(move || front.post_stop(&body, None))
                    .await
                    .unwrap_or_else(|e| {
                        eprintln!("copsd: ho-stop POST: görev düştü: {e}");
                        None
                    });
                // `None` = Python (session_hook da `ho:true`da Python'a bırakırdı: ikinci kez sormak gereksiz).
                return out.map(|(status, body)| json_reply(status, &body));
            }
            match &self.session {
                Some(s) => s.handle_or_pass_body(req).await,
                None => None,
            }
        })
    }

    fn event_for(&self, view: &RequestView, resp: &RouteResponse) -> Option<RouteEvent> {
        if is_ho_reply(resp) {
            return None;
        }
        self.session.as_ref()?.event_for(view, resp)
    }
}

/// `GET /api/stop/status`: yerel-only (host-routed DEĞİL; sorgudaki `host`/`name` iş anahtarıdır). Rust tablosunda iş varsa Rust
/// cevaplar; yoksa (`state: "none"`) istek Python'a gider: Python'un yürüttüğü iş (uzak host, ucli üst/alt adı, anahtar açılmadan
/// başlamış iş) Python'un tablosundadır. İkisinde de yoksa Python da `none` der.
pub struct HoStopGetHook {
    front: Arc<dyn HoStopFront>,
    multi_user: bool,
}

impl HoStopGetHook {
    pub fn new(front: Arc<dyn HoStopFront>, multi_user: bool) -> HoStopGetHook {
        HoStopGetHook { front, multi_user }
    }
}

impl RouteHook for HoStopGetHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.method == "GET" && view.path == STATUS_PATH && ours(view, self.multi_user))
            .then_some(MAX_JSON_BODY_BYTES)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        // `may_pass` açık: vekil `handle_or_pass` çağırır; buraya gelinmez.
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let front = self.front.clone();
        Box::pin(async move {
            let q = view.raw_query;
            match tokio::task::spawn_blocking(move || front.get_status(&q)).await {
                Ok((status, body)) => (body.get("state").and_then(Json::as_str) != Some("none"))
                    .then(|| json_reply(status, &body)),
                Err(e) => {
                    eprintln!("copsd: ho-stop GET: görev düştü: {e}");
                    Some(RouteResponse::error(500, "internal error"))
                }
            }
        })
    }
}
