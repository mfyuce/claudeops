//! Çok kullanıcı kapısı (fail-closed). HENÜZ HİÇBİR UCA BAĞLI DEĞİL: kapı kurulmadıkça yerel uçlar bugünkü
//! `cops_auth::Token` yolunu kullanır. Kimlik ve yetki sağlayıcısı birlikte verilir (yarım kurulum yok).
//!
//! [`LocalAuth`]: yerel uçların (Rust'ın kendi cevapladığı uçlar) kararını dışarıdan takılan bir sağlayıcıya veren en küçük
//! kanca. Takılmamışsa ya da [`LocalVerdict::Default`] dönerse bugünkü `web.token` yolu AYNEN çalışır.
//!
//! [`ForwardFilter`]: Python'a aktarılan isteklerdeki kimlik bilgisini aktarmadan önce süzen kanca ([`CredStrip`]: silinecek
//! `Authorization` ve çerez adları; silme işini çekirdek [`crate::strip_credentials`] yapar). Takılmamışsa istek bayt bayt aynı.

use cops_auth::authz::{
    AuditSink, Authenticator, Authorizer, BoxFut, Principal, RequestView, Resource,
};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::{timeout_at, Instant};

/// Tek istek için karar süresi (kimlik + tüm kaynakların yetkisi). Aşan karar REDDİR.
pub const DECISION_TIMEOUT: Duration = Duration::from_secs(2);
/// 403 gövdesi (Python `_gate` ile aynı alanlar).
pub const FORBIDDEN_BODY: &str = r#"{"ok": false, "error": "forbidden"}"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow(Principal),
    /// 401: kimlik yok ya da doğrulanamadı.
    Unauthorized,
    /// 403: kimlik var, yetki yok ya da karar verilemedi.
    Forbidden,
}

#[derive(Clone)]
pub struct Gate {
    authenticator: Arc<dyn Authenticator>,
    authorizer: Arc<dyn Authorizer>,
    sinks: Vec<Arc<dyn AuditSink>>,
    timeout: Duration,
}

fn diag(event: &str, detail: &str) {
    let detail: String = detail.chars().take(200).collect();
    eprintln!("copsd: {event}: {detail}");
}

/// Görevi süre sınırıyla bekler; panik ya da zaman aşımı = `None` (görev iptal edilir).
async fn bounded<T>(mut task: JoinHandle<T>, deadline: Instant, event: &str) -> Option<T> {
    match timeout_at(deadline, &mut task).await {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => {
            diag(event, &e.to_string());
            None
        }
        Err(_) => {
            task.abort();
            diag(event, "timeout");
            None
        }
    }
}

/// Yerel uç kararı.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalVerdict {
    /// Sağlayıcı bu isteğe karar vermiyor: bugünkü `web.token` yolu.
    Default,
    Allow,
    /// 401.
    Unauthorized,
    /// 403.
    Forbidden,
}

/// Yerel uç kimlik/yetki kancası. Çağrı [`local_decide`] ile süre sınırlı ve panik korumalıdır.
pub trait LocalAuth: Send + Sync {
    fn decide<'a>(&'a self, view: &'a RequestView) -> BoxFut<'a, LocalVerdict>;
    /// C0: gövdeli (POST) panel kayıtlarında gövde ayrıştıktan SONRA ikinci kapı (Python `_gate` sırası: kimlik -> gövde ->
    /// yetki; kaynaklar gövdede olabilir). `Default` = ek itirazı yok (varsayılan); `Unauthorized`/`Forbidden` isteği keser.
    /// [`decide`](LocalAuth::decide) bu isteğe `Allow` demiş olmalıdır; burası yalnız daraltabilir, genişletemez.
    fn decide_body<'a>(
        &'a self,
        _view: &'a RequestView,
        _body: &'a [u8],
    ) -> BoxFut<'a, LocalVerdict> {
        Box::pin(async { LocalVerdict::Default })
    }
}

/// [`LocalAuth::decide_body`]'yi [`local_decide`] ile aynı korumalarla çağırır (panik/süre aşımı = 401).
pub async fn local_decide_body(
    hook: Arc<dyn LocalAuth>,
    view: RequestView,
    body: bytes::Bytes,
) -> LocalVerdict {
    let task = tokio::spawn(async move { hook.decide_body(&view, &body).await });
    bounded(
        task,
        Instant::now() + DECISION_TIMEOUT,
        "authz_local_body_hook_failed",
    )
    .await
    .unwrap_or(LocalVerdict::Unauthorized)
}

/// K5 olayı (enterprise `EVENT_PATHS`: register, new-chat, close, stop, retire, adopt, edit, reactivate). Yanıt göndermeden
/// ÖNCE [`EventSink`]e verilir (Python sırası).
#[derive(Debug, Clone, PartialEq)]
pub struct RouteEvent {
    pub name: String,
    pub payload: serde_json::Value,
}

/// Olay alıcısı (copsd-ent uygular; çekirdekte takılı değil). Engellemez; panik yutulur ve günlüğe yazılır.
pub trait EventSink: Send + Sync {
    fn emit(&self, ev: &RouteEvent);
}

/// Kancayı ayrı görevde, [`DECISION_TIMEOUT`] sınırıyla çağırır: panik ya da süre aşımı = 401 (fail-closed).
pub async fn local_decide(hook: Arc<dyn LocalAuth>, view: RequestView) -> LocalVerdict {
    let task = tokio::spawn(async move { hook.decide(&view).await });
    bounded(
        task,
        Instant::now() + DECISION_TIMEOUT,
        "authz_local_hook_failed",
    )
    .await
    .unwrap_or(LocalVerdict::Unauthorized)
}

/// Vekillenen (Python'a aktarılan) isteğin kimlik bilgisi süzme kararı. Varsayılan: hiçbir şey silinmez.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CredStrip {
    /// `true`: TÜM `Authorization` satırları silinir.
    pub authorization: bool,
    /// Adı (Python `strip()` boşluk kümesiyle kırpılmış, ASCII büyük/küçük harf duyarsız) bu listede olan TÜM çerez parçaları
    /// TÜM `Cookie` satırlarından silinir; boşalan satır kalkar. Dokunulmayan satır bayt bayt aynı kalır.
    pub cookies: Vec<String>,
}

impl CredStrip {
    pub fn is_noop(&self) -> bool {
        !self.authorization && self.cookies.is_empty()
    }
}

/// Vekillenen istekler için kimlik bilgisi ön süzgeci (enterprise; plan §7.3). Takılmamışsa istek bugünkü gibi aktarılır.
/// Süzgeç 401 DÖNMEZ: geçersiz bulduğunu siler, yanıt biçimi Python'da kalır.
pub trait ForwardFilter: Send + Sync {
    fn check<'a>(&'a self, view: &'a RequestView) -> BoxFut<'a, CredStrip>;
    /// [`check`](ForwardFilter::check) panikler ya da [`DECISION_TIMEOUT`]'u aşarsa uygulanan süzme (fail-closed). Her istekte
    /// `check`'ten ÖNCE hesaplanır: engellemez, G/Ç ve yan etki yok.
    fn on_failure(&self, view: &RequestView) -> CredStrip;
}

/// Süzgeci ayrı görevde, [`DECISION_TIMEOUT`] sınırıyla çağırır; panik ya da süre aşımı = `on_failure`.
pub async fn forward_check(f: Arc<dyn ForwardFilter>, view: RequestView) -> CredStrip {
    let fail = f.on_failure(&view);
    let task = tokio::spawn(async move { f.check(&view).await });
    bounded(
        task,
        Instant::now() + DECISION_TIMEOUT,
        "authz_forward_filter_failed",
    )
    .await
    .unwrap_or(fail)
}

/// [`RouteHook::handle`] için varsayılan süre (giriş uçları kasıtlı bekletebilir: hesap gecikmesi en çok 30 sn + yuva 5 sn).
pub const ROUTE_TIMEOUT: Duration = Duration::from_secs(60);

/// [`RouteHook::body_timeout`] varsayılanı: gövde bu sürede tamamlanmazsa 408.
pub const ROUTE_BODY_TIMEOUT: Duration = Duration::from_secs(10);

/// Kancaya verilen gövde okunamadı.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyError {
    /// Gövde [`RouteHook::route`]'un verdiği sınırı aşıyor (fazlası okunmadı).
    TooLarge,
    /// Bağlantı/akış hatası.
    Read,
}

/// Kancanın cevapladığı istek: görünüm (başlıklar her satır, Latin-1), sınırlı gövde, istemcinin https olup olmadığı
/// ([`crate::client_https`]: yalnız loopback eşin `X-Forwarded-Proto`'su).
#[derive(Debug, Clone)]
pub struct RouteRequest {
    pub view: RequestView,
    pub body: Result<bytes::Bytes, BodyError>,
    pub https: bool,
}

/// Kancanın yanıtı. Başlıklar sırayla eklenir (aynı ad birden çok kez olabilir); geçersiz ad/değer atlanır.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RouteResponse {
    /// `{"ok": false, "error": <e>}` JSON (Python `json.dumps` ayırıcıları), `Cache-Control: no-store`.
    pub fn error(status: u16, e: &str) -> RouteResponse {
        RouteResponse {
            status,
            headers: vec![
                (
                    "Content-Type".into(),
                    "application/json; charset=utf-8".into(),
                ),
                ("Cache-Control".into(), "no-store".into()),
            ],
            body: format!(
                "{{\"ok\": false, \"error\": {}}}",
                serde_json::Value::from(e)
            )
            .into_bytes(),
        }
    }
}

/// Python'a gitmeden Rust'ın KENDİSİNİN cevapladığı uçlar (enterprise; ör. `/api/auth/*`, A6b-2). Takılmamışsa ya da
/// [`route`](RouteHook::route) `None` dönerse istek bugünkü gibi işlenir (yerel uç ya da Python'a aktarım).
pub trait RouteHook: Send + Sync {
    /// Her istekte çağrılır: G/Ç YOK, engellemez, yan etkisiz. `Some(sınır)` = bu istek kancanındır, gövde en çok `sınır`
    /// bayt okunur (aşarsa [`BodyError::TooLarge`]).
    fn route(&self, view: &RequestView) -> Option<usize>;
    fn handle(&self, req: RouteRequest) -> BoxFut<'_, RouteResponse>;
    /// Gövdenin tamamını okuma süre sınırı; aşılırsa kanca çağrılmadan 408 ve bağlantı kapanır (yavaş gövde saldırısı).
    fn body_timeout(&self) -> Duration {
        ROUTE_BODY_TIMEOUT
    }
    /// [`route_call`] süre sınırı.
    fn timeout(&self) -> Duration {
        ROUTE_TIMEOUT
    }
    /// `true`: kanca isteği üstlendikten SONRA (G/Ç yaparak) "Python cevaplasın" diyebilir; vekil [`handle`] yerine
    /// [`handle_or_pass`] çağırır. Panel kimlikli (`RouteTable::get`) kayıtlarda ve `own_auth("GET", ..)` kayıtlarında (C6b) geçerlidir: gövde okunmaz, istek
    /// Python'a bayt bayt dokunulmadan gider. Kanca bu yolda hiçbir şey YAZMAMALI (Python aynı isteği baştan işler).
    ///
    /// [`handle`]: RouteHook::handle
    /// [`handle_or_pass`]: RouteHook::handle_or_pass
    fn may_pass(&self) -> bool {
        false
    }
    /// `true`: panel kimlikli (`RouteTable::get`) kayıtta kimlik denetimi BAŞARISIZ olursa vekil JSON 401 üretmez, isteği
    /// Python'a aktarır (Python'un 401 sayfası/302'si aynen kalır; örn. kök `/`). Varsayılan `false`.
    fn pass_unauthorized(&self) -> bool {
        false
    }
    /// `None` = istek Python'a. Yalnız [`may_pass`](RouteHook::may_pass) `true` ise çağrılır.
    fn handle_or_pass(&self, _view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async { None })
    }
    /// C0: gövdeli (POST) panel ve `own_auth` kayıtları için [`may_pass`](RouteHook::may_pass)'in karşılığı (`own_auth`ta
    /// kimliği kanca denetler; kimliksiz istek de gövdesiyle kancaya gelir). `true` ise vekil gövdeyi
    /// ([`route`](RouteHook::route) sınırıyla) TAMPONLAR, kimlik + gövde sonrası kapıyı geçirir, [`handle_or_pass_body`]'yi
    /// çağırır; `None` dönerse aynı gövde Python'a yeniden iletilir (bayt bayt). Kanca `None` yolunda hiçbir şey YAZMAMALI.
    /// Sınır aşımı ya da gövde hatası kancaya `Err` olarak gider (kanca `Some(hata)` ya da `None` seçer).
    ///
    /// [`handle_or_pass_body`]: RouteHook::handle_or_pass_body
    fn may_pass_body(&self) -> bool {
        false
    }
    fn handle_or_pass_body(&self, _req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        Box::pin(async { None })
    }
    /// C0: bu istek/yanıt çifti için K5 olayı (varsa). Yalnız `status < 400` yanıtlarda ve vekilde [`EventSink`] takılıysa
    /// çağrılır; G/Ç yok, engellemez.
    fn event_for(&self, _view: &RequestView, _resp: &RouteResponse) -> Option<RouteEvent> {
        None
    }
}

/// B2b (R6): yükseltilmiş bağlantının G/Ç'si (WS çerçevelemesi kancanın işi).
pub type WsIo = hyper_util::rt::TokioIo<hyper::upgrade::Upgraded>;

/// Kabul edilmiş WS bağlantısının ömrü; vekil 101'i yazdıktan sonra ayrı görevde çağırır. Bağlantı kapanınca döner.
pub trait WsSession: Send {
    fn run(self: Box<Self>, io: WsIo) -> BoxFut<'static, ()>;
}

/// [`UpgradeHook::prepare`] kararı.
pub enum Upgrade {
    /// Yükseltme yok: düz HTTP yanıtı (401, 400 ...).
    Respond(RouteResponse),
    /// 101 Switching Protocols + `headers` (`Upgrade`, `Connection`, `Sec-WebSocket-Accept` kancanın), sonra `session`.
    Accept {
        headers: Vec<(String, String)>,
        session: Box<dyn WsSession>,
    },
}

/// [`UpgradeHook::prepare`] süre sınırı (kimlik + bilet tüketimi; Python iç ucuna en çok bir çağrı).
pub const UPGRADE_PREPARE_TIMEOUT: Duration = Duration::from_secs(10);

/// B2b (R6): yükseltme alabilen yerel uç (`RouteTable::ws`). [`RouteResponse`] tamponlu olduğundan WS rota tablosunun
/// [`RouteHook`]'u ile cevaplanamaz. Kimlik ve yetki tamamen kancanın işi (bilet ya da token; `LocalAuth` SORULMAZ): kanca
/// yalnız `LocalAuth` takılı DEĞİLKEN kaydedilmeli (copsd `routes::register`).
pub trait UpgradeHook: Send + Sync {
    /// Her istekte: G/Ç YOK, yan etkisiz. `true` = bu istek kancanındır (geçerli bir WS el sıkışması olmalı; değilse
    /// Python cevaplar).
    fn route(&self, view: &RequestView) -> bool;
    /// Kimlik, doğrulama, el sıkışma; G/Ç yapabilir. Üstlenilen istek Python'a DÖNMEZ (bilet tüketilmiş olabilir).
    fn prepare(&self, view: RequestView) -> BoxFut<'_, Upgrade>;
    fn timeout(&self) -> Duration {
        UPGRADE_PREPARE_TIMEOUT
    }
}

/// [`UpgradeHook::prepare`]i ayrı görevde, süre sınırıyla çağırır: panik = 500, süre aşımı = 503 (Python'a düşülmez).
pub async fn upgrade_call(hook: Arc<dyn UpgradeHook>, view: RequestView) -> Upgrade {
    let limit = hook.timeout();
    let mut task = tokio::spawn(async move { hook.prepare(view).await });
    match timeout_at(Instant::now() + limit, &mut task).await {
        Ok(Ok(u)) => u,
        Ok(Err(e)) => {
            diag("upgrade_hook_failed", &e.to_string());
            Upgrade::Respond(RouteResponse::error(500, "internal error"))
        }
        Err(_) => {
            task.abort();
            diag("upgrade_hook_failed", "timeout");
            Upgrade::Respond(RouteResponse::error(503, "timeout"))
        }
    }
}

/// [`RouteHook::handle_or_pass`]i ayrı görevde, kancanın süre sınırıyla çağırır: panik ya da süre aşımı = `None` (salt okuma
/// yolu: Python'a düşmek güvenli).
pub async fn pass_call(hook: Arc<dyn RouteHook>, view: RequestView) -> Option<RouteResponse> {
    let limit = hook.timeout();
    let task = tokio::spawn(async move { hook.handle_or_pass(view).await });
    bounded(task, Instant::now() + limit, "route_hook_failed")
        .await
        .flatten()
}

/// [`RouteHook::handle_or_pass_body`]'yi çağırır. Yazan uç olduğu için [`pass_call`]'dan FARKLI: panik = 500, süre aşımı = 503
/// (Python'a DÜŞÜLMEZ; kanca yan etkiyi yarıda bırakmış olabilir, aynı isteği Python'un yeniden işlemesi çift yazım olurdu).
pub async fn pass_body_call(hook: Arc<dyn RouteHook>, req: RouteRequest) -> Option<RouteResponse> {
    let limit = hook.timeout();
    let mut task = tokio::spawn(async move { hook.handle_or_pass_body(req).await });
    match timeout_at(Instant::now() + limit, &mut task).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            diag("route_hook_failed", &e.to_string());
            Some(RouteResponse::error(500, "internal error"))
        }
        Err(_) => {
            task.abort();
            diag("route_hook_failed", "timeout");
            Some(RouteResponse::error(503, "timeout"))
        }
    }
}

/// Olayı alıcıya verir; alıcı panikleyebilir, istek yanıtı etkilenmez.
pub fn emit_event(sink: &dyn EventSink, ev: &RouteEvent) {
    if catch_unwind(AssertUnwindSafe(|| sink.emit(ev))).is_err() {
        diag("route_event_sink_failed", &ev.name);
    }
}

/// Kancayı ayrı görevde, kancanın süre sınırıyla çağırır: panik = 500, süre aşımı = 503 (Python'a DÜŞÜLMEZ: kanca üstlendiği
/// uçta tek yazardır).
pub async fn route_call(hook: Arc<dyn RouteHook>, req: RouteRequest) -> RouteResponse {
    let limit = hook.timeout();
    let mut task = tokio::spawn(async move { hook.handle(req).await });
    match timeout_at(Instant::now() + limit, &mut task).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            diag("route_hook_failed", &e.to_string());
            RouteResponse::error(500, "internal error")
        }
        Err(_) => {
            task.abort();
            diag("route_hook_failed", "timeout");
            RouteResponse::error(503, "timeout")
        }
    }
}

impl Gate {
    pub fn new(authenticator: Arc<dyn Authenticator>, authorizer: Arc<dyn Authorizer>) -> Gate {
        Gate {
            authenticator,
            authorizer,
            sinks: Vec::new(),
            timeout: DECISION_TIMEOUT,
        }
    }

    pub fn with_sink(mut self, sink: Arc<dyn AuditSink>) -> Gate {
        self.sinks.push(sink);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Gate {
        self.timeout = timeout;
        self
    }

    fn audit(&self, p: &Principal, action: &str, res: &Resource, status: u16) {
        for s in &self.sinks {
            if catch_unwind(AssertUnwindSafe(|| s.record(p, action, res, status))).is_err() {
                diag("authz_audit_failed", action);
            }
        }
    }

    /// `resources` boşsa RED. Her yetki kararı (200/403) denetime düşer; ilk redde durulur. 401 denetlenmez (kimlik yok).
    pub async fn decide(&self, view: RequestView, resources: &[Resource]) -> Decision {
        let deadline = Instant::now() + self.timeout;
        let action = cops_auth::authz::action_for(&view.method, &view.path);
        let authn = self.authenticator.clone();
        let task = tokio::spawn(async move { authn.authenticate(&view).await });
        let p = match bounded(task, deadline, "authz_authenticator_failed").await {
            Some(Ok(Some(p))) => p,
            Some(Ok(None)) | None => return Decision::Unauthorized,
            Some(Err(e)) => {
                diag("authz_authenticator_failed", &format!("{e:?}"));
                return Decision::Unauthorized;
            }
        };
        if resources.is_empty() {
            return Decision::Forbidden;
        }
        for res in resources {
            let (authz, who, what) = (self.authorizer.clone(), p.clone(), res.clone());
            let task = tokio::spawn(async move { authz.authorize(&who, action, &what).await });
            let ok = match bounded(task, deadline, "authz_authorizer_failed").await {
                Some(Ok(ok)) => ok,
                Some(Err(e)) => {
                    diag("authz_authorizer_failed", &format!("{e:?}"));
                    false
                }
                None => false,
            };
            self.audit(&p, action, res, if ok { 200 } else { 403 });
            if !ok {
                return Decision::Forbidden;
            }
        }
        Decision::Allow(p)
    }
}

/// C3 (dalga 3): Python'a aktarılan mutasyon POST'u başarılı olunca `/ws` yayınını uyandırır (Python `notify_status_changed`in
/// dışarıdan karşılığı). Uyandırma yalnız ipucudur: fazladan çağrı yalnız bir yeniden hesap demektir.
pub trait WakeSink: Send + Sync {
    fn wake(&self);
}

/// B3b-2: `Proxy::with_internal_get` ucunun gövdesi. Engelleyebilir (çağıran `spawn_blocking` kullanır); `None` = veri yok (503).
pub trait InternalGet: Send + Sync {
    fn get(&self) -> Option<Vec<u8>>;
}

/// Birleşen (en çok bir bekleyen) uyandırma; tüketici [`Wake::notified`] ile bekler.
#[derive(Default, Debug)]
pub struct Wake(tokio::sync::Notify);

impl Wake {
    pub async fn notified(&self) {
        self.0.notified().await;
    }
}

impl WakeSink for Wake {
    fn wake(&self) {
        self.0.notify_one();
    }
}

/// Python'un `_json_notify` çağırmadığı, yüksek frekanslı ya da mutasyon olmayan POST önekleri/yolları: bunlarda gövde
/// okunmaz, uyandırma yok.
const NO_WAKE: [&str; 13] = [
    "/api/term/input",
    "/api/term/key",
    "/api/term/raw",
    "/api/term/resize",
    "/api/term/set-mode",
    "/api/ws-ticket",
    "/api/files/",
    "/api/metrics/",
    "/api/layout",
    // C3: pane enjeksiyonu / canlı model ve effort / kullanım: durum yazmaz (rs-ep-registry "/api/context" sınıflaması).
    "/api/context",
    "/api/live-model",
    "/api/live-effort",
    "/api/usage",
];

/// Yanıt gövdesi bu sınırı aşarsa (ya da uzunluğu bilinmiyorsa) hiç okunmaz.
pub const WAKE_BODY_LIMIT: usize = 64 * 1024;

/// Bu POST yolunun yanıtına bakılır mı.
pub fn wake_path(path: &str) -> bool {
    path.starts_with("/api/") && !NO_WAKE.iter().any(|p| path.starts_with(p))
}

/// Gövde üst düzey nesne ve `"ok": true mı (Python `result.get("ok")` doğruluk değeri: yalnız `true` sayılır; sayı/metin
/// doğruları Python'da da `ok` olurdu ama bu uçlar `bool` yazar).
pub fn body_is_ok(body: &[u8]) -> bool {
    matches!(
        serde_json::from_slice::<serde_json::Value>(body),
        Ok(serde_json::Value::Object(m)) if m.get("ok") == Some(&serde_json::Value::Bool(true))
    )
}

/// C6d-sonrası (TBD#483 s.2): AKIŞLI gövde kancası (büyük yükleme). Gövde TAMPONLANMAZ: parça parça [`BodySink`]e verilir.
/// Karar gövdeden ÖNCE verilir ([`StreamHook::start`]): `Pass` ise istek Python'a bayt bayt, gövde okunmamış gider.
pub trait StreamHook: Send + Sync {
    /// Her istekte: G/Ç YOK, yan etkisiz. `true` = bu istek kancanındır.
    fn route(&self, view: &RequestView) -> bool;
    /// Gövdeden önce karar (G/Ç yapabilir; yalnız okur, kalıcı iz bırakmaz).
    fn start(&self, view: RequestView) -> BoxFut<'_, StreamStart>;
    /// İki gövde parçası arasında beklenen en uzun sessizlik (Python `BODY_READ_TIMEOUT`).
    fn idle_timeout(&self) -> Duration {
        Duration::from_secs(60)
    }
}

pub enum StreamStart {
    /// Python cevaplasın (gövde okunmadan, aynen iletilir).
    Pass,
    /// Gövde okunmadan bu yanıt (bağlantı kapanır).
    Respond(RouteResponse),
    /// Gövdeyi bu alıcıya akıt.
    Sink(Box<dyn BodySink>),
}

pub trait BodySink: Send {
    /// Sıradaki parça. `Err` = yazma durdu, yanıt bu (kalan gövde okunmaz, [`finish`](BodySink::finish) `false` ile çağrılır).
    fn write(&mut self, chunk: bytes::Bytes) -> BoxFut<'_, Result<(), RouteResponse>>;
    /// Gövde bitti (`complete`) ya da kesildi/zaman aşımı/yazma hatası (`false`): temizlik + son yanıt.
    fn finish(self: Box<Self>, complete: bool) -> BoxFut<'static, RouteResponse>;
}

/// [`StreamHook::start`]i ayrı görevde, 10 sn sınırıyla çağırır: panik ya da süre aşımı = `Pass` (gövde henüz okunmadı, Python güvenli).
pub async fn stream_start_call(hook: Arc<dyn StreamHook>, view: RequestView) -> StreamStart {
    let mut task = tokio::spawn(async move { hook.start(view).await });
    match timeout_at(Instant::now() + Duration::from_secs(10), &mut task).await {
        Ok(Ok(s)) => s,
        _ => {
            task.abort();
            diag("stream_hook_failed", "start");
            StreamStart::Pass
        }
    }
}

/// C6d (ses akışı): AKIŞLI GET YANITI kancası. Karar yanıttan önce verilir; `Stream` ise gövde kanaldan parça parça gider
/// (tamponlanmaz). İstemci kopunca gövde düşer, [`http_body_util::channel::Sender::send_data`] hata verir: kancanın görevi
/// kendi kaynaklarını (alt süreç vb.) bırakır.
pub trait StreamGetHook: Send + Sync {
    /// Her istekte: G/Ç YOK, yan etkisiz.
    fn route(&self, view: &RequestView) -> bool;
    fn open(&self, view: RequestView) -> BoxFut<'_, StreamGetStart>;
}

pub enum StreamGetStart {
    /// Python cevaplasın.
    Pass,
    /// Tamponlu yanıt (hata yolları).
    Respond(RouteResponse),
    /// Akışlı yanıt: durum + başlıklar şimdi, gövde `body`den. `Connection: close` vekilce eklenir.
    Stream(StreamResponse),
}

pub struct StreamResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: http_body_util::channel::Channel<bytes::Bytes>,
}

/// [`StreamGetHook::open`]ı ayrı görevde, 10 sn sınırıyla çağırır: panik/süre aşımı = `Pass`.
pub async fn stream_get_open_call(
    hook: Arc<dyn StreamGetHook>,
    view: RequestView,
) -> StreamGetStart {
    let mut task = tokio::spawn(async move { hook.open(view).await });
    match timeout_at(Instant::now() + Duration::from_secs(10), &mut task).await {
        Ok(Ok(s)) => s,
        _ => {
            task.abort();
            diag("stream_get_hook_failed", "open");
            StreamGetStart::Pass
        }
    }
}

#[cfg(test)]
mod wake_path_tests {
    use super::wake_path;

    #[test]
    fn durum_yazmayan_uclar_uyandirmaz() {
        for p in [
            "/api/context",
            "/api/live-model",
            "/api/live-effort",
            "/api/usage",
            "/api/term/input",
        ] {
            assert!(!wake_path(p), "{p}");
        }
        assert!(wake_path("/api/new-chat"));
        assert!(!wake_path("/ws"));
    }
}
