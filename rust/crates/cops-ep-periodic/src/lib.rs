//! Dalga 3 C7 (`docs/rs-periodic.md`): `/api/periodic`. Mantık `cops-periodic::api`'de (saf + dosya); bu crate yalnız vekil kancası.
//! Kimlik + `authz` (`admin.config`) vekilde. Kanca `Pass` derse istek Python'a bayt bayt gider ve o yolda HİÇBİR ŞEY yazılmaz.
use cops_auth::authz::{BoxFut, RequestView};
use cops_periodic::api::{disk_used_pct, overview, post, Ctx, Reply};
use cops_periodic::schedule::Env;
use cops_periodic::state::State;
use cops_proxy::gate::{RouteHook, RouteRequest, RouteResponse};
use cops_state::StateDir;

pub const PERIODIC_PATH: &str = "/api/periodic";
/// Durum dizinindeki etkinleştirme dosyası: yoksa copsd rotaları KAYDETMEZ (canlı davranış değişmez).
pub const ACTIVATION_FILE: &str = "front_periodic_local";
/// Python `MAX_JSON_BODY_BYTES`.
pub const BODY_LIMIT: usize = 2 * 1024 * 1024;

pub struct PeriodicHook {
    dir: StateDir,
}

impl PeriodicHook {
    pub fn new(dir: StateDir) -> PeriodicHook {
        PeriodicHook { dir }
    }
}

fn run(dir: &StateDir, f: impl FnOnce(&Ctx) -> Reply) -> Option<RouteResponse> {
    let st = State::open(&dir.join("periodic.db")).ok()?;
    let c = Ctx {
        dir,
        state: &st,
        now: cops_state::now(),
        env: Env {
            disk_used_pct: disk_used_pct(),
        },
    };
    match f(&c) {
        Reply::Pass => None,
        Reply::Json { status, body } => Some(RouteResponse {
            status,
            headers: vec![(
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            )],
            body: body.into_bytes(),
        }),
    }
}

impl RouteHook for PeriodicHook {
    fn route(&self, view: &RequestView) -> Option<usize> {
        (view.path == PERIODIC_PATH && (view.method == "POST" || view.method == "GET"))
            .then_some(BODY_LIMIT)
    }

    fn handle(&self, _req: RouteRequest) -> BoxFut<'_, RouteResponse> {
        Box::pin(async { RouteResponse::error(500, "periodic: handle yolu kullanılmaz") })
    }

    fn may_pass(&self) -> bool {
        true
    }

    fn handle_or_pass(&self, _view: RequestView) -> BoxFut<'_, Option<RouteResponse>> {
        let dir = self.dir.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || run(&dir, overview))
                .await
                .ok()
                .flatten()
        })
    }

    fn may_pass_body(&self) -> bool {
        true
    }

    fn handle_or_pass_body(&self, req: RouteRequest) -> BoxFut<'_, Option<RouteResponse>> {
        let dir = self.dir.clone();
        Box::pin(async move {
            let body = req.body.ok()?;
            tokio::task::spawn_blocking(move || run(&dir, |c| post(c, &body)))
                .await
                .ok()
                .flatten()
        })
    }
}
