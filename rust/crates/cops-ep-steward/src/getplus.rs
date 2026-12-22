//! G7 dilim 45 (+48 `review/lessons`): dış dünya kapılı (`GetPorts`) `GET /api/steward/*` uçları ve `StewardHook` desenindeki rota kancası
//! (`StewardPlusHook`). KAYITLI DEĞİL: copsd'ye bağlama rs-stew.md B11 (gerçek `GetPorts` + anahtar). `Endpoint` (salt dosya
//! uçları) ve bu küme AYNI yol kümesine bakmaz; çakışma yoktur.
use crate::getports::GetPorts;
use crate::{fileview, lessons, projview, svcjobs};
use cops_auth::authz::{BoxFut, RequestView};
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::{Json, StateDocs};
use std::sync::Arc;

/// Durum dizininde bu adlı dosya = [`PlusEndpoint::DOCS_ONLY`] uçları Rust'ta (açılışta bakılır; VARSAYILAN KAPALI).
pub const ACTIVATION_FILE: &str = "front_steward_get_local";

const BODY_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlusEndpoint {
    State,
    List,
    Projects,
    Summary,
    Jobs,
    Services,
    File,
    Context,
    Cards,
    /// `review/lessons` (dilim 48).
    Lessons,
}

impl PlusEndpoint {
    pub const ALL: [PlusEndpoint; 10] = [
        PlusEndpoint::State,
        PlusEndpoint::List,
        PlusEndpoint::Projects,
        PlusEndpoint::Summary,
        PlusEndpoint::Jobs,
        PlusEndpoint::Services,
        PlusEndpoint::File,
        PlusEndpoint::Context,
        PlusEndpoint::Cards,
        PlusEndpoint::Lessons,
    ];

    /// Salt `docs` ile cevaplanan uçlar (kapı çağırmaz): `copsd` bağı yalnız bunları kaydeder, gerisi süreç belleği ister
    /// (`GetPorts::runtime/live/...`) ve motor bağlanana dek Python'da kalır. `review/lessons` `cops-review-run` HTTP yüzüne aittir.
    pub const DOCS_ONLY: [PlusEndpoint; 3] = [
        PlusEndpoint::Projects,
        PlusEndpoint::Jobs,
        PlusEndpoint::Services,
    ];

    pub fn path(self) -> &'static str {
        match self {
            PlusEndpoint::State => "/api/steward/state",
            PlusEndpoint::List => "/api/steward/list",
            PlusEndpoint::Projects => "/api/steward/projects",
            PlusEndpoint::Summary => "/api/steward/summary",
            PlusEndpoint::Jobs => "/api/steward/jobs",
            PlusEndpoint::Services => "/api/steward/services",
            PlusEndpoint::File => "/api/steward/file",
            PlusEndpoint::Context => "/api/steward/context",
            PlusEndpoint::Cards => "/api/steward/cards",
            PlusEndpoint::Lessons => "/api/steward/review/lessons",
        }
    }

    /// Yanıt gövdesi (hep 200) ya da `None` (Python'a). Engelleyen G/Ç yapar.
    pub fn answer(self, docs: &StateDocs, ports: &dyn GetPorts, raw_query: &str) -> Option<Json> {
        match self {
            PlusEndpoint::State => projview::state(docs, ports, raw_query),
            PlusEndpoint::List => projview::list(docs, ports),
            PlusEndpoint::Projects => projview::projects(docs, raw_query),
            PlusEndpoint::Summary => fileview::summary(docs, ports, raw_query),
            PlusEndpoint::Jobs => svcjobs::jobs(docs, raw_query),
            PlusEndpoint::Services => svcjobs::services(docs),
            PlusEndpoint::File => fileview::file(docs, ports, raw_query),
            PlusEndpoint::Context => fileview::context(docs, ports, raw_query),
            PlusEndpoint::Cards => projview::cards(docs, ports, raw_query),
            PlusEndpoint::Lessons => lessons::review_lessons(docs, ports, raw_query),
        }
    }
}

pub struct StewardPlusHook {
    endpoint: PlusEndpoint,
    docs: Arc<StateDocs>,
    ports: Arc<dyn GetPorts>,
    multi_user: bool,
}

impl StewardPlusHook {
    /// `docs` SALT OKUMA kipinde olmalı (değilse panik: R2 ihlali açılışta görünür).
    pub fn new(
        endpoint: PlusEndpoint,
        docs: Arc<StateDocs>,
        ports: Arc<dyn GetPorts>,
        multi_user: bool,
    ) -> StewardPlusHook {
        assert!(
            docs.is_read_only(),
            "cops-ep-steward: StateDocs salt okuma kipinde değil"
        );
        StewardPlusHook {
            endpoint,
            docs,
            ports,
            multi_user,
        }
    }
}

impl RouteHook for StewardPlusHook {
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

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "internal error") })
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let (docs, ports, endpoint) = (self.docs.clone(), self.ports.clone(), self.endpoint);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                endpoint.answer(&docs, ports.as_ref(), &view.raw_query)
            })
            .await
            .unwrap_or_else(|e| {
                eprintln!("copsd: {}: görev düştü: {e}", endpoint.path());
                None
            })
            .map(|v| cops_ep_state::json_response(&v))
        })
    }
}
