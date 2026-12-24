//! Dalga 2 İz B4 (ilk dilim): `/api/steward/*` salt okuma GET uçları (web_steward.py `http_get`). Yalnız dosya/DB'ye dayanan,
//! `cops-steward-core` gerektirmeyen uçlar; sınıflandırma ve eşleme tablosu `docs/rs-ep-steward.md`.
//!
//! Her uç `Option` döner: `None` = istek Python'a ([`RouteHook::may_pass`]). Emin olunamayan her durum (bilinmeyen değnekçi
//! kimliği, bozuk/okunamayan ayar ya da depo, Python'un yan etki (yedek) üreteceği okuma, paritesi sağlanamayan değer)
//! `None`dır. Yazım YOK: depolar [`StateDocs::into_read_only`] ile okunur.
//!
//! Kimlik: `RouteTable::get` (vekil). Çok kullanıcıda (`multi_user`) hiçbir istek üstlenilmez; uzak `host` ve imzalı kimlik
//! iletimi (`X-Cops-Fwd*`) taşıyan istek de Python'a.
pub mod ctlhook;
pub mod ctlports;
pub mod digests;
pub mod exportio;
pub mod fileview;
pub mod getplus;
pub mod getports;
pub mod lessons;
pub mod lists;
pub mod log;
pub mod logwrite;
pub mod post;
pub mod posthook;
pub mod projdir;
pub mod projview;
pub mod qalog;
pub mod quota;
pub mod reghelp;
pub mod resolver;
pub mod review;
pub mod reviewfiles;
pub mod sethook;
pub mod setports;
pub mod setwrite;
pub mod store;
pub mod svcjobs;

use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, StateDocs};
use std::sync::Arc;

/// GET gövdesi okunmaz (istek Python'a bırakılabildiği için de dokunulmaz).
const BODY_LIMIT: usize = 64 * 1024;

/// Taşınan uçlar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Log,
    Quota,
    Digests,
    DigestFile,
    ReviewFindings,
    ReviewModels,
    Questions,
    Ideas,
    Card,
    ReviewFile,
    ReviewIo,
}

impl Endpoint {
    pub const ALL: [Endpoint; 11] = [
        Endpoint::Log,
        Endpoint::Quota,
        Endpoint::Digests,
        Endpoint::DigestFile,
        Endpoint::ReviewFindings,
        Endpoint::ReviewModels,
        Endpoint::Questions,
        Endpoint::Ideas,
        Endpoint::Card,
        Endpoint::ReviewFile,
        Endpoint::ReviewIo,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Endpoint::Log => "/api/steward/log",
            Endpoint::Quota => "/api/steward/quota",
            Endpoint::Digests => "/api/steward/digests",
            Endpoint::DigestFile => "/api/steward/digest/file",
            Endpoint::ReviewFindings => "/api/steward/review/findings",
            Endpoint::ReviewModels => "/api/steward/review/models",
            Endpoint::Questions => "/api/steward/questions",
            Endpoint::Ideas => "/api/steward/ideas",
            Endpoint::Card => "/api/steward/card",
            Endpoint::ReviewFile => "/api/steward/review/file",
            Endpoint::ReviewIo => "/api/steward/review/io",
        }
    }

    /// Yanıt gövdesi (hep 200) ya da `None` (Python'a). Engelleyen G/Ç yapar.
    pub fn answer(self, docs: &StateDocs, raw_query: &str) -> Option<Json> {
        match self {
            Endpoint::Log => log::answer(docs, raw_query),
            Endpoint::Quota => quota::answer(docs),
            Endpoint::Digests => digests::list(docs, raw_query),
            Endpoint::DigestFile => digests::file(docs, raw_query),
            Endpoint::ReviewFindings => review::findings(docs, raw_query),
            Endpoint::ReviewModels => review::models(docs, raw_query),
            Endpoint::Questions => lists::questions(docs, raw_query),
            Endpoint::Ideas => lists::ideas(docs, raw_query),
            Endpoint::Card => lists::card(docs, raw_query),
            Endpoint::ReviewFile => reviewfiles::file(docs, raw_query),
            Endpoint::ReviewIo => reviewfiles::io(docs, raw_query),
        }
    }
}

pub struct StewardHook {
    endpoint: Endpoint,
    docs: Arc<StateDocs>,
    multi_user: bool,
}

impl StewardHook {
    /// `docs` SALT OKUMA kipinde olmalı (değilse panik: R2 ihlali açılışta görünür).
    pub fn new(endpoint: Endpoint, docs: Arc<StateDocs>, multi_user: bool) -> StewardHook {
        assert!(
            docs.is_read_only(),
            "cops-ep-steward: StateDocs salt okuma kipinde değil"
        );
        StewardHook {
            endpoint,
            docs,
            multi_user,
        }
    }
}

impl RouteHook for StewardHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (!self.multi_user
            && view.method == "GET"
            && view.path == self.endpoint.path()
            && cops_ep_state::local_host(&view.raw_query)
            && !view
                .headers
                .iter()
                .any(|(k, _)| k.to_ascii_lowercase().starts_with("x-cops-fwd")))
        .then_some(BODY_LIMIT)
    }

    /// Vekil panel kimlikli kayıtta [`RouteHook::handle_or_pass`]i çağırır; buraya yalnız yanlış kayıtla (`own_auth`) gelinir.
    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let (docs, endpoint) = (self.docs.clone(), self.endpoint);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || endpoint.answer(&docs, &view.raw_query))
                .await
                .unwrap_or_else(|e| {
                    eprintln!("copsd: {}: görev düştü: {e}", endpoint.path());
                    None
                })
                .map(|v| cops_ep_state::json_response(&v))
        })
    }
}
