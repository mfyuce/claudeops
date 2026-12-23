//! Çoklu [`RouteHook`] kaydı: yöntem + yol (tam ya da önek) tablosu. Strangler izleri yerel uçlarını buraya tek satırla ekler
//! (`copsd::routes::register`). Tek yuvalı eski kanca (`Proxy::with_routes`, enterprise `/api/auth/*`) aynen durur ve tablodan
//! SONRA sorulur.
//!
//! Eşleşme: tam yol önekten, uzun önek kısadan önce. Aday kancanın [`RouteHook::route`]'u `None` dönerse sıradaki adaya, o da
//! yoksa eski kancaya / Python'a geçilir. Yol HAM karşılaştırılır (yüzde çözme yok).

use crate::gate::{RouteHook, StreamGetHook, StreamHook, UpgradeHook};
use std::sync::Arc;

/// Kaydın kimlik kuralı.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Auth {
    /// Vekil denetler (yalnız GET): [`crate::gate::LocalAuth`] takılıysa ona sorulur, yoksa `web.token`.
    Panel,
    /// Kimlik ve yetki tamamen kancanın işi.
    Own,
}

/// Kaydın kancası: tamponlu yanıt ya da (B2b, R6) WS yükseltmesi.
#[derive(Clone)]
pub(crate) enum Hook {
    Route(Arc<dyn RouteHook>),
    Upgrade(Arc<dyn UpgradeHook>),
    Stream(Arc<dyn StreamHook>),
    StreamGet(Arc<dyn StreamGetHook>),
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) method: &'static str,
    /// Kayıttaki yazım (`/api/files/*` ya da `/api/files/list`); sayaç anahtarı da budur.
    pub(crate) pattern: &'static str,
    pub(crate) auth: Auth,
    pub(crate) hook: Hook,
}

impl Entry {
    fn matches(&self, method: &str, path: &str) -> bool {
        if self.method != method {
            return false;
        }
        match self.pattern.strip_suffix('*') {
            Some(prefix) => path.starts_with(prefix),
            None => path == self.pattern,
        }
    }

    /// Büyük olan önce sorulur: tam yol > uzun önek > kısa önek.
    fn rank(&self) -> (bool, usize) {
        (!self.pattern.ends_with('*'), self.pattern.len())
    }
}

/// Yöntem + yol -> kanca tablosu. Hatalı kayıt (yinelenen, bozuk desen) programlama hatasıdır ve açılışta PANİKLER.
#[derive(Default, Clone)]
pub struct RouteTable {
    entries: Vec<Entry>,
    /// [`RouteTable::first`] kayıtları: desen sırasından bağımsız, hepsinden ÖNCE sorulur.
    front: Vec<Entry>,
}

const OWN_METHODS: [&str; 6] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];

impl RouteTable {
    pub fn new() -> RouteTable {
        RouteTable::default()
    }

    /// `GET <desen>`: kimliği vekil denetler (`web.token` ya da takılıysa `LocalAuth`), kanca yalnız yetkili isteği görür.
    /// Desen tam yol (`/api/files/list`) ya da önek (`/api/files/*`).
    ///
    /// `LocalAuth` "izin" derse kanca KİMİN sorduğunu bilmez: kullanıcıya göre süzülmesi gereken veri (çok kullanıcı kipi) için
    /// [`RouteTable::own_auth`] kullanılır ya da `LocalAuth` o yolu yalnız yöneticiye açar.
    pub fn get(&mut self, pattern: &'static str, hook: Arc<dyn RouteHook>) -> &mut Self {
        self.add("GET", pattern, Auth::Panel, Hook::Route(hook))
    }

    /// `GET <desen>` İKİNCİ aday: aynı desende kayıt varsa ondan SONRA sorulur (örn. yerel dal + uzak `host` dalı, B3a);
    /// yoksa [`RouteTable::get`] gibi. Kimlik vekilde (aynı desendeki adaylar aynı kimlik kuralında olmalı). Yanlışlıkla iki
    /// kez [`RouteTable::get`] yazmayı yakalayan denetim aynen durur.
    pub fn get_also(&mut self, pattern: &'static str, hook: Arc<dyn RouteHook>) -> &mut Self {
        self.insert("GET", pattern, Auth::Panel, Hook::Route(hook), true)
    }

    /// C0 `POST <desen>`: kimlik vekilde (`web.token` ya da `LocalAuth::decide`), sonra gövde (`RouteHook::route` sınırı, süreli),
    /// sonra `LocalAuth::decide_body` (Python `_gate` sırası), sonra kanca. Kimliksiz istek gövdesi OKUNMADAN 401 alır (ve
    /// bağlantı kapanır). Kanca `may_pass_body` derse isteği gövdesiyle Python'a bırakabilir. Çok kullanıcı kipinde kişiye
    /// bağlı kimlik gerekiyorsa uç [`RouteTable::own_auth`] ile ya da hiç kaydedilmez (plan Y5).
    pub fn post(&mut self, pattern: &'static str, hook: Arc<dyn RouteHook>) -> &mut Self {
        self.add("POST", pattern, Auth::Panel, Hook::Route(hook))
    }

    /// Kimliği kancanın KENDİSİNİN denetlediği kayıt (yazma yöntemleri yalnız buradan: yetki kaynağı gövdede olabilir).
    pub fn own_auth(
        &mut self,
        method: &'static str,
        pattern: &'static str,
        hook: Arc<dyn RouteHook>,
    ) -> &mut Self {
        self.add(method, pattern, Auth::Own, Hook::Route(hook))
    }

    /// B2b (R6): `GET <desen>` WS yükseltmesi ([`UpgradeHook`]); kimlik kancanın (`Auth::Own`). Sayaç, `force_proxy` ve parite
    /// listesi için sıradan bir `GET` kaydıdır.
    pub fn ws(&mut self, pattern: &'static str, hook: Arc<dyn UpgradeHook>) -> &mut Self {
        self.add("GET", pattern, Auth::Own, Hook::Upgrade(hook))
    }

    /// Akışlı gövdeli `POST <desen>` (büyük yükleme): kimlik vekilde (Panel), gövde [`StreamHook`]e parça parça akar
    /// (tamponlanmaz). `LocalAuth::decide_body` ÇAĞRILMAZ (gövde okunmaz): çok kullanıcıda kayıt edilmemeli.
    pub fn stream_post(&mut self, pattern: &'static str, hook: Arc<dyn StreamHook>) -> &mut Self {
        self.add("POST", pattern, Auth::Panel, Hook::Stream(hook))
    }

    /// Akışlı `GET <desen>` yanıtı (ses): kimlik vekilde (yalnız `web.token`; `LocalAuth` sorulmaz: çok kullanıcıda kayıt edilmemeli).
    pub fn stream_get(&mut self, pattern: &'static str, hook: Arc<dyn StreamGetHook>) -> &mut Self {
        self.add("GET", pattern, Auth::Panel, Hook::StreamGet(hook))
    }

    fn add(
        &mut self,
        method: &'static str,
        pattern: &'static str,
        auth: Auth,
        hook: Hook,
    ) -> &mut Self {
        self.insert(method, pattern, auth, hook, false)
    }

    fn insert(
        &mut self,
        method: &'static str,
        pattern: &'static str,
        auth: Auth,
        hook: Hook,
        also: bool,
    ) -> &mut Self {
        assert!(
            OWN_METHODS.contains(&method),
            "rota: bilinmeyen yöntem {method:?} ({pattern})"
        );
        let body = pattern.strip_suffix('*').unwrap_or(pattern);
        // `/` yalnız TAM yol olarak kaydedilir (önek `/*` her şeyi yutardı).
        assert!(
            (body.len() > 1 || pattern == "/")
                && body.starts_with('/')
                && !body.contains(['*', '?', '#'])
                && (body == pattern || body.ends_with('/')),
            "rota: geçersiz desen {pattern:?} (tam yol ya da `/.../*`)"
        );
        let lower = body.trim_start_matches('/').to_ascii_lowercase();
        assert!(
            !lower.starts_with("api/_internal") && !lower.starts_with("api/front/"),
            "rota: ayrılmış yol {pattern:?}"
        );
        assert!(
            also || !self
                .entries
                .iter()
                .any(|e| e.method == method && e.pattern == pattern),
            "rota: yinelenen kayıt {method} {pattern}"
        );
        assert!(
            !also
                || self
                    .entries
                    .iter()
                    .filter(|e| e.method == method && e.pattern == pattern)
                    .all(|e| e.auth == auth),
            "rota: ikinci aday farklı kimlik kuralıyla {method} {pattern}"
        );
        let entry = Entry {
            method,
            pattern,
            auth,
            hook,
        };
        let at = self
            .entries
            .iter()
            .position(|e| e.rank() < entry.rank())
            .unwrap_or(self.entries.len());
        self.entries.insert(at, entry);
        self
    }

    /// Önek kaydı olsa bile tablodaki her adaydan (tam yollar dahil) önce sorulan panel kimlikli kanca (`GET` ya da `POST`).
    /// `route` `None` dönerse istek hiç kayıt yokmuş gibi sıradaki adaylara gider; kimliğe göre başka sürece yönlendiren
    /// kancalar içindir. `GET` `may_pass`, `POST` `may_pass_body` ile `None` = Python diyebilir.
    pub fn first(
        &mut self,
        method: &'static str,
        pattern: &'static str,
        hook: Arc<dyn RouteHook>,
    ) -> &mut Self {
        assert!(
            matches!(method, "GET" | "POST")
                && pattern.starts_with("/api/")
                && pattern.ends_with("/*"),
            "rota: öncelikli kayıt yalnız GET/POST `/api/.../*`: {method} {pattern}"
        );
        self.front.push(Entry {
            method,
            pattern,
            auth: Auth::Panel,
            hook: Hook::Route(hook),
        });
        self
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.front.is_empty()
    }

    /// `(yöntem, desen)` listesi, sorulma sırasıyla.
    pub fn routes(&self) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
        self.front
            .iter()
            .chain(&self.entries)
            .map(|e| (e.method, e.pattern))
    }

    pub(crate) fn candidates<'a>(
        &'a self,
        method: &'a str,
        path: &'a str,
    ) -> impl Iterator<Item = &'a Entry> + 'a {
        self.front
            .iter()
            .chain(&self.entries)
            .filter(move |e| e.matches(method, path))
    }
}
